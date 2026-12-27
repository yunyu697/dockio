// Dockio 传感器 sidecar。
//
// 两种运行模式：
//   --once [--out <path>]   一次性：打开传感器树，把「读得到什么」吐成 JSON 就退出（批 W 用这条）。
//   --serve                 常驻：打开一次、留在内存里，按行协议应答，退出时把风扇交回 BIOS（批 X）。
//
// 为什么常驻：LHM 读 SuperIO/EC 要内核驱动、要提权；每点一次弹一次 UAC 不能接受。
// 为什么不常驻提权主进程：主进程只负责界面，提权面越小越好——写 PWM 的能力只存在于这个进程里。
//
// 行协议（stdin 一行一条 JSON，stdout 一行一条 JSON，UTF-8 无 BOM）：
//   {"cmd":"read"}                             → 读数快照（同 --once 的 payload）
//   {"cmd":"channels"}                         → 控制通道清单（writable 一律 "unknown"）
//   {"cmd":"channels","probe":true}            → 同上，但逐通道做写探：写入「当前值」再读回、随后立刻 SetDefault
//   {"cmd":"set","id":"<channelId>","percent":40} → 单通道写软件占位；回 readback + applied
//   {"cmd":"release","id":"<channelId>"|"all"}   → 交回自动（SetDefault）
//   {"cmd":"ping"}                             → {"ok":true,"pong":true,"elevated":<bool>}
//   {"cmd":"quit"}                             → 全部交回 BIOS 后退出
// stdin 关掉（EOF）等同于 quit：绝不把风扇留在软件占位状态上。
//
// 铁律：读不到就报原因，不返回 0 值冒充；写失败要说清是没权限、通道不可写，还是写后读不回。

using System.Globalization;
using System.Runtime.Versioning;
using System.Security.Principal;
using System.ServiceProcess;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using LibreHardwareMonitor.Hardware;

namespace Dockio.Sensors;

[SupportedOSPlatform("windows")]
internal static class Program
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = false,
        Encoder = System.Text.Encodings.Web.JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
    };

    private static readonly UTF8Encoding Utf8NoBom = new(false);

    private static Computer _computer;
    private static readonly Dictionary<string, IControl> Channels = new(StringComparer.Ordinal);

    private static int Main(string[] args)
    {
        string outPath = null;
        var serve = false;
        var channelsOnce = false;
        var probe = false;
        var service = false;
        var install = false;
        var uninstall = false;
        var statusOnly = false;
        string guardHb = null;
        var guardTimeout = SensorsService.GuardTimeoutSec;
        for (var i = 0; i < args.Length; i++)
        {
            switch (args[i])
            {
                case "--rollback-guard":
                    statusOnly = false;
                    guardHb = "";
                    break;
                case "--hb" when i + 1 < args.Length:
                    guardHb = args[++i];
                    break;
                case "--timeout" when i + 1 < args.Length && int.TryParse(args[i + 1], out var t):
                    guardTimeout = t;
                    i++;
                    break;
                case "--out" when i + 1 < args.Length:
                    outPath = args[++i];
                    break;
                case "--serve":
                    serve = true;
                    break;
                case "--channels":
                    channelsOnce = true;
                    break;
                case "--probe":
                    probe = true;
                    break;
                case "--service":
                    service = true;
                    break;
                case "--install-service":
                    install = true;
                    break;
                case "--uninstall-service":
                    uninstall = true;
                    break;
                case "--service-status":
                    statusOnly = true;
                    break;
            }
        }

        // 服务相关的四个入口都在参数解析之后分发：这样 `--out` 写在哪一侧都能拿到
        // （App 用 runas 拉起安装时无法捕获 stdout，只能靠 --out 落文件再读）。
        if (guardHb is not null)
        {
            if (guardHb.Length == 0)
            {
                return Emit(Error("guard_missing_hb").ToJsonString(JsonOptions), outPath);
            }

            return RollbackGuard(guardHb, guardTimeout);
        }

        if (install)
        {
            return Emit(SensorsService.InstallJson(), outPath);
        }

        if (uninstall)
        {
            return Emit(SensorsService.UninstallJson(), outPath);
        }

        if (statusOnly)
        {
            return Emit(ServiceStatus(), outPath);
        }

        if (service)
        {
            // SCM 的入口：直接进服务循环，别的参数不参与。
            ServiceBase.Run(new SensorsService());
            return 0;
        }

        if (serve || channelsOnce)
        {
            if (!OpenComputer(out var openError))
            {
                var err = JsonSerializer.Serialize(
                    new { ok = false, reason = openError, elevated = IsElevated() }, JsonOptions);
                if (outPath is null) { Console.Out.Write(err); } else { File.WriteAllText(outPath, err, Utf8NoBom); }
                return 3;
            }

            if (channelsOnce)
            {
                // 诊断用：一次性枚举通道（--probe 时做写探），不常驻、不留占位。
                var json = ChannelList(probe).ToJsonString(JsonOptions);
                if (outPath is null) { Console.Out.Write(json); } else { File.WriteAllText(outPath, json, Utf8NoBom); }
                ReleaseAll();
                try { _computer.Close(); } catch { }
                return 0;
            }

            return Serve();
        }

        return Once(outPath);
    }

    private static int Once(string outPath)
    {
        var payload = Collect();
        var json = JsonSerializer.Serialize(payload, JsonOptions);
        if (outPath is null)
        {
            Console.Out.Write(json);
        }
        else
        {
            File.WriteAllText(outPath, json, Utf8NoBom);
        }

        return payload.Ok ? 0 : 3;
    }

    /// <summary>console 常驻：行进、行出，EOF 收摊。</summary>
    private static int Serve()
    {
        var stdout = new StreamWriter(Console.OpenStandardOutput(), Utf8NoBom) { AutoFlush = true };
        var stdin = new StreamReader(Console.OpenStandardInput(), Utf8NoBom);

        try
        {
            string line;
            while ((line = stdin.ReadLine()) is not null)
            {
                var reply = HandleRequest(line, out var quit);
                if (reply is not null)
                {
                    stdout.WriteLine(reply);
                }

                if (quit)
                {
                    return 0;
                }
            }

            // stdin EOF：同样按 quit 处理，不留软件占位。
            return 0;
        }
        finally
        {
            ReleaseAll();
            try { _computer?.Close(); } catch { }
        }
    }

    /// <summary>
    /// 一条请求 → 一条回执。`quit = true` 表示调用方应当收摊（回执可能为 null）。
    /// 控制台常驻、命名管道服务、将来的任何前端都走这一个入口，行为不会分叉。
    /// </summary>
    internal static string HandleRequest(string line, out bool quit)
    {
        quit = false;
        if (string.IsNullOrWhiteSpace(line))
        {
            return null;
        }

        JsonObject req;
        try
        {
            req = JsonNode.Parse(line) as JsonObject;
        }
        catch (Exception ex)
        {
            return Error("bad_json:" + ex.GetType().Name).ToJsonString(JsonOptions);
        }

        if (req is null)
        {
            return Error("bad_json:not_object").ToJsonString(JsonOptions);
        }

        var cmd = (string)req["cmd"] ?? "";
        switch (cmd)
        {
            case "ping":
                // 界面活着：看门狗据此知道「还有人看着」，不做无主放置。
                SensorsService.Touch();
                return JsonSerializer.Serialize(
                    new { ok = true, pong = true, elevated = IsElevated(), pid = Environment.ProcessId },
                    JsonOptions);
            case "read":
                return JsonSerializer.Serialize(Collect(), JsonOptions);
            case "channels":
                var probe = req["probe"] is JsonValue pv
                    && pv.TryGetValue<bool>(out var flag) && flag;
                return ChannelList(probe).ToJsonString(JsonOptions);
            case "preview":
                // 预演：只算不写。让界面在动手前就知道这一下会变成什么样。
                return Preview((string)req["id"], req["percent"]).ToJsonString(JsonOptions);
            case "set":
                return SetChannel((string)req["id"], req["percent"]).ToJsonString(JsonOptions);
            case "release":
                return Release((string)req["id"]).ToJsonString(JsonOptions);
            case "profile_get":
                return FanProfiles.List().ToJsonString(JsonOptions);
            case "profile_save":
                return FanProfiles.Upsert(req["profile"] as JsonObject ?? new JsonObject()).ToJsonString(JsonOptions);
            case "profile_delete":
                return FanProfiles.Delete((string)req["id"]).ToJsonString(JsonOptions);
            case "profile_toggle":
                var on = req["enabled"] is JsonValue ev && ev.TryGetValue<bool>(out var flagOn) && flagOn;
                return FanProfiles.Toggle((string)req["id"], on).ToJsonString(JsonOptions);
            case "profile_clear":
                return FanProfiles.Clear().ToJsonString(JsonOptions);
            case "alias_set":
                return FanProfiles.SetAlias((string)req["id"], (string)req["alias"]).ToJsonString(JsonOptions);
            case "quit":
                quit = true;
                return new JsonObject { ["ok"] = true, ["bye"] = true }.ToJsonString(JsonOptions);
            default:
                return Error("unknown_cmd:" + cmd).ToJsonString(JsonOptions);
        }
    }

    /// <summary>一条 JSON 回执：要么走 stdout，要么（有 --out 时）落文件。退出码随之定。</summary>
    private static int Emit(string json, string outPath)
    {
        if (outPath is null)
        {
            Console.Out.Write(json);
        }
        else
        {
            File.WriteAllText(outPath, json, Utf8NoBom);
        }

        return json.Contains("\"ok\":false", StringComparison.Ordinal) ? 5 : 0;
    }

    private static JsonObject Error(string reason) =>
        new() { ["ok"] = false, ["reason"] = reason };

    /// <summary>服务态：服务在不在、跑没跑。给界面一个可判的事实，而不是猜。</summary>
    private static string ServiceStatus()
    {
        try
        {
            var ctl = ServiceController.GetServices()
                .FirstOrDefault(s => s.ServiceName == SensorsService.ServiceId);
            if (ctl is null)
            {
                return "{\"installed\":false,\"state\":\"absent\"}";
            }

            return "{\"installed\":true,\"state\":\"" + ctl.Status + "\"}";
        }
        catch (Exception ex)
        {
            return "{\"installed\":false,\"state\":\"unknown\",\"reason\":\"" + ex.GetType().Name + "\"}";
        }
    }

    // 服务宿主用的三个口子：打开、交回、关闭。控制台 --serve 走同一套。
    internal static bool OpenForService(out string error) => OpenComputer(out error);

    internal static void ReleaseAllForService() => ReleaseAll();

    internal static void CloseForService()
    {
        try { _computer?.Close(); } catch { }
    }

    private static bool OpenComputer(out string error)
    {
        error = null;
        _computer = new Computer
        {
            IsCpuEnabled = true,
            IsMotherboardEnabled = true,
            IsControllerEnabled = true,
            IsGpuEnabled = true,
            IsStorageEnabled = true,
            IsMemoryEnabled = true,
            IsPsuEnabled = true,
            IsNetworkEnabled = false,
            IsBatteryEnabled = false,
        };

        try
        {
            _computer.Open();
            return true;
        }
        catch (Exception ex)
        {
            error = "open_failed:" + ex.GetType().Name + ":" + ex.Message;
            return false;
        }
    }

    // ---------- 读 ----------

    private static Payload Collect()
    {
        var payload = new Payload
        {
            CollectedAt = DateTimeOffset.Now.ToString("O", CultureInfo.InvariantCulture),
            Elevated = IsElevated(),
        };

        try
        {
            foreach (var hw in _computer.Hardware)
            {
                Walk(hw, hw.HardwareType.ToString(), hw.Name, payload.Readings);
                payload.HardwareCount++;
            }
        }
        catch (Exception ex)
        {
            payload.Ok = false;
            payload.Reason = "walk_failed:" + ex.GetType().Name + ":" + ex.Message;
            return payload;
        }

        payload.Ok = true;
        return payload;
    }

    private static void Walk(IHardware hw, string kind, string path, List<Reading> sink)
    {
        try { hw.Update(); } catch { }

        foreach (var sub in hw.SubHardware)
        {
            Walk(sub, kind, path + " / " + sub.Name, sink);
        }

        foreach (var s in hw.Sensors)
        {
            if (s.Value is null)
            {
                continue; // 读不到就是读不到，不放 0
            }

            var v = s.Value.Value;
            if (float.IsNaN(v) || float.IsInfinity(v))
            {
                continue;
            }

            sink.Add(new Reading
            {
                Hardware = path,
                Kind = kind,
                Type = s.SensorType.ToString(),
                Name = s.Name,
                Value = Math.Round((double)v, 3),
                Unit = UnitOf(s.SensorType),
            });
        }
    }

    private static string UnitOf(SensorType t) => t switch
    {
        SensorType.Temperature => "°C",
        SensorType.Fan => "RPM",
        SensorType.Control => "%",
        SensorType.Voltage => "V",
        SensorType.Power => "W",
        SensorType.Clock => "MHz",
        SensorType.Load => "%",
        SensorType.Data => "GB",
        SensorType.SmallData => "MB",
        SensorType.Throughput => "B/s",
        _ => "",
    };

    // ---------- 控制通道 ----------

    // 通道 = SuperIO/EC 上带 IControl 的 Control 传感器。数量、名字、可写性全部运行时枚举，
    // 代码里没有「本机有几路、第几路是 CPU 风扇」这类事实。
    private static JsonObject ChannelList(bool probe)
    {
        Channels.Clear();
        var list = new JsonArray();

        foreach (var hw in _computer.Hardware)
        {
            WalkChannels(hw, hw.HardwareType.ToString(), hw.Name, probe, list);
        }

        return new JsonObject
        {
            ["ok"] = true,
            ["elevated"] = IsElevated(),
            ["probed"] = probe,
            ["collectedAt"] = DateTimeOffset.Now.ToString("O", CultureInfo.InvariantCulture),
            ["channels"] = list,
        };
    }

    private static void WalkChannels(IHardware hw, string kind, string path, bool probe, JsonArray sink)
    {
        try { hw.Update(); } catch { }

        foreach (var sub in hw.SubHardware)
        {
            WalkChannels(sub, kind, path + " / " + sub.Name, probe, sink);
        }

        // 同一硬件内的风扇与通道配对，三级：
        //   1) 尾号（SuperIO 上 Fan #n ↔ Fan Control #n）；
        //   2) 名字归一（显卡上控制项与转速项常常同名，如都是「GPU Fan」，但名字里没有尾号）；
        //   3) 整块硬件只有一路控制 + 一路风扇——那时不存在歧义，配上就是。
        // 以前只做了第 1 级，于是所有不带尾号的控制项（GPU Fan 就是）永远读不到转速，
        // 界面上那句「风扇读不出来」其实是配对规则太窄，不是硬件不回报。
        var fans = new Dictionary<int, ISensor>();
        var looseFans = new List<ISensor>();
        foreach (var s in hw.Sensors)
        {
            if (s.SensorType != SensorType.Fan)
            {
                continue;
            }

            looseFans.Add(s);
            if (TrailingIndex(s.Name) is int idx)
            {
                fans[idx] = s;
            }
        }

        var controlCount = hw.Sensors.Count(x => x.SensorType == SensorType.Control && x.Control is not null);
        var fanSensorSink = new JsonArray();
        foreach (var f in looseFans)
        {
            fanSensorSink.Add(new JsonObject
            {
                ["name"] = f.Name,
                ["value"] = f.Value is float fvv && !float.IsNaN(fvv) && !float.IsInfinity(fvv)
                    ? Math.Round((double)fvv, 1)
                    : (double?)null,
            });
        }

        foreach (var s in hw.Sensors)
        {
            if (s.SensorType != SensorType.Control || s.Control is null)
            {
                continue;
            }

            var id = path + "::" + s.Name;
            Channels[id] = s.Control;

            var index = TrailingIndex(s.Name);
            var fan = MatchFan(s.Name, index, fans, looseFans, controlCount);
            var rpm = (double?)null;
            if (fan?.Value is float fv && !float.IsNaN(fv) && !float.IsInfinity(fv))
            {
                rpm = Math.Round((double)fv, 1);
            }

            var writable = "unknown";
            var probeNote = (string)null;
            if (probe)
            {
                (writable, probeNote) = ProbeWrite(s.Control, s, hw);
            }

            sink.Add(new JsonObject
            {
                ["id"] = id,
                ["kind"] = kind,
                ["hardware"] = path,
                ["name"] = s.Name,
                ["index"] = index,
                ["mode"] = s.Control.ControlMode.ToString(),
                ["percent"] = s.Value is float cv && !float.IsNaN(cv) && !float.IsInfinity(cv)
                    ? Math.Round((double)cv, 1)
                    : (double?)null,
                ["fanName"] = fan?.Name,
                ["fanRpm"] = rpm,
                // 这块硬件到底有没有转速传感器，以及它们都叫什么、读成多少——
                // 界面靠这三个字段把「读到 0」「值为空」「根本没这项」分开说，不再一律留白。
                ["fanRpmKnown"] = fan is not null,
                ["fanSensorCount"] = looseFans.Count,
                ["fanSensors"] = fanSensorSink.DeepClone(),
                ["writable"] = writable,
                ["note"] = probeNote,
                // 批 AA：名字与归属都由服务侧给，界面与托盘共用同一份事实。
                ["alias"] = FanProfiles.AliasOf(id),
                ["heldBy"] = FanProfiles.HeldBy(id),
            });
        }
    }

    // 写探：写入「当前值」——不改转速，只看能不能写进去、写后读不回不回。
    // 任何情况下立刻 SetDefault() 交回自动，绝不把通道留在软件占位上。
    private static (string writable, string note) ProbeWrite(IControl control, ISensor sensor, IHardware hw)
    {
        if (!IsElevated())
        {
            return ("no", "needs_elevation");
        }

        if (sensor.Value is not float current || float.IsNaN(current) || float.IsInfinity(current))
        {
            return ("unknown", "no_current_value");
        }

        try
        {
            control.SetSoftware(current);
            try { hw.Update(); } catch { }
            var readback = sensor.Value;
            control.SetDefault();

            if (readback is float rb && !float.IsNaN(rb) && Math.Abs(rb - current) <= 2.0f)
            {
                return ("yes", null);
            }

            return ("readback_mismatch", null);
        }
        catch (Exception ex)
        {
            try { control.SetDefault(); } catch { }
            return ("no", "write_failed:" + ex.GetType().Name);
        }
    }

    private static JsonObject SetChannel(string id, JsonNode percentNode)
    {
        EnsureChannels();
        if (id is null || !Channels.TryGetValue(id, out var control))
        {
            return new JsonObject { ["ok"] = false, ["reason"] = "unknown_channel" };
        }

        if (percentNode is not JsonValue pv || !pv.TryGetValue<double>(out var percent))
        {
            return new JsonObject { ["ok"] = false, ["reason"] = "bad_percent" };
        }

        if (percent < 0 || percent > 100)
        {
            return new JsonObject { ["ok"] = false, ["reason"] = "percent_out_of_range" };
        }

        if (!IsElevated())
        {
            return new JsonObject { ["ok"] = false, ["reason"] = "needs_elevation" };
        }

        try
        {
            control.SetSoftware((float)percent);
            // 一进入软件控制就上保险：服务内看门狗 + 进程外回滚守卫。
            SensorsService.OnSoftwareControl();
            // 写后读回：拿通道自己那条 Control 传感器的实际值，不是把入参原样回显。
            var readback = Readback(id, out var rpm);
            return new JsonObject
            {
                ["ok"] = true,
                ["id"] = id,
                ["requested"] = Math.Round(percent, 1),
                ["readback"] = readback,
                ["fanRpm"] = rpm,
                ["applied"] = readback is double rb && Math.Abs(rb - percent) <= 2.0,
                ["mode"] = "Software",
            };
        }
        catch (Exception ex)
        {
            try { control.SetDefault(); } catch { }
            return new JsonObject
            {
                ["ok"] = false,
                ["reason"] = "write_failed:" + ex.GetType().Name,
            };
        }
    }

    /// <summary>写完立刻读回来：只有这个读数能证明固件真收下了，界面抽样不算。</summary>
    internal static double? Readback(string id, out double? fanRpm)
    {
        fanRpm = null;
        foreach (var hw in _computer.Hardware)
        {
            if (ReadbackIn(hw, hw.HardwareType.ToString(), hw.Name, id, out var rb, out fanRpm))
            {
                return rb;
            }
        }

        return null;
    }

    private static bool ReadbackIn(IHardware hw, string kind, string path, string id,
        out double? readback, out double? fanRpm)
    {
        readback = null;
        fanRpm = null;
        try { hw.Update(); } catch { }

        foreach (var sub in hw.SubHardware)
        {
            if (ReadbackIn(sub, kind, path + " / " + sub.Name, id, out readback, out fanRpm))
            {
                return true;
            }
        }

        var here = path + "::";
        if (!id.StartsWith(here, StringComparison.Ordinal))
        {
            return false;
        }

        var target = id[here.Length..];
        var fans = new Dictionary<int, ISensor>();
        foreach (var s in hw.Sensors)
        {
            if (s.SensorType == SensorType.Fan && TrailingIndex(s.Name) is int idx)
            {
                fans[idx] = s;
            }
        }

        foreach (var s in hw.Sensors)
        {
            if (s.SensorType == SensorType.Control && s.Name == target)
            {
                readback = s.Value is float v && !float.IsNaN(v) && !float.IsInfinity(v)
                    ? Math.Round((double)v, 1)
                    : (double?)null;

                if (TrailingIndex(s.Name) is int i && fans.TryGetValue(i, out var fan)
                    && fan.Value is float fv && !float.IsNaN(fv) && !float.IsInfinity(fv))
                {
                    fanRpm = Math.Round((double)fv, 1);
                }

                return true;
            }
        }

        return false;
    }

    private static JsonObject Release(string id)
    {
        if (id == "all" || id is null)
        {
            var n = ReleaseAll();
            SensorsService.OnReleased();
            return new JsonObject { ["ok"] = true, ["released"] = n };
        }

        if (!Channels.TryGetValue(id, out var control))
        {
            return new JsonObject { ["ok"] = false, ["reason"] = "unknown_channel" };
        }

        try
        {
            control.SetDefault();
            return new JsonObject { ["ok"] = true, ["released"] = 1, ["id"] = id, ["mode"] = "Default" };
        }
        catch (Exception ex)
        {
            return new JsonObject { ["ok"] = false, ["reason"] = "release_failed:" + ex.GetType().Name };
        }
    }

    // 通道是懒枚举的：任何按 id 操作的入口先确保表已建好，
    // 否则「先 set 后 channels」这种调用顺序会得到 unknown_channel 这种假失败。
    private static void EnsureChannels()
    {
        if (Channels.Count == 0 && _computer is not null)
        {
            try { ChannelList(false); } catch { }
        }
    }

    private static int ReleaseAll()
    {
        var n = 0;
        EnsureChannels();

        foreach (var control in Channels.Values)
        {
            try
            {
                control.SetDefault();
                n++;
            }
            catch { }
        }

        return n;
    }

    /// <summary>预演：只算不写。界面动手前先看到「会变成什么样、凭什么能写」。</summary>
    private static JsonObject Preview(string id, JsonNode percentNode)
    {
        EnsureChannels();
        if (id is null || !Channels.TryGetValue(id, out var control))
        {
            return new JsonObject { ["ok"] = false, ["reason"] = "unknown_channel" };
        }

        if (percentNode is not JsonValue pv || !pv.TryGetValue<double>(out var percent))
        {
            return new JsonObject { ["ok"] = false, ["reason"] = "bad_percent" };
        }

        if (percent < 0 || percent > 100)
        {
            return new JsonObject { ["ok"] = false, ["reason"] = "percent_out_of_range" };
        }

        var current = Readback(id, out var rpm);
        var elevated = IsElevated();
        string mode;
        try { mode = control.ControlMode.ToString(); } catch { mode = "Unknown"; }

        return new JsonObject
        {
            ["ok"] = true,
            ["id"] = id,
            ["wrote"] = false,
            ["willWrite"] = elevated,
            ["needsElevation"] = !elevated,
            ["current"] = current,
            ["requested"] = Math.Round(percent, 1),
            ["delta"] = current is double c ? Math.Round(percent - c, 1) : (double?)null,
            ["fanRpm"] = rpm,
            ["mode"] = mode,
            ["guards"] = new JsonObject
            {
                ["heartbeatSec"] = SensorsService.HeartbeatTimeoutSec,
                ["guardSec"] = SensorsService.GuardTimeoutSec,
                ["cpuC"] = SensorsService.CpuLimitC,
                ["gpuC"] = SensorsService.GpuLimitC,
                ["boardC"] = SensorsService.BoardLimitC,
            },
        };
    }

    /// <summary>任一路温度越过自己那一档的上限？给看门狗一个可直接判的事实。</summary>
    internal static bool OverTemp(out string source, out double peak)
    {
        source = null;
        peak = 0;
        if (_computer is null)
        {
            return false;
        }

        var hit = false;
        string foundSource = null;
        double foundPeak = 0;

        void Visit(IHardware hw, string kind)
        {
            try { hw.Update(); } catch { }

            // 只认 CPU / 显卡 / 主板三类：硬盘、内存、电源的读数与风扇策略无关，
            // 尤其固态那条 "Critical Temperature" 是阈值本身（87 °C 是它的报警线，不是温度），
            // 拿它当越温会一进软件控制就把全部风扇推到满转——假警报比不保护更糟。
            var isCpu = kind == "Cpu";
            var isGpu = kind.StartsWith("Gpu", StringComparison.Ordinal);
            var isBoard = kind == "Motherboard";
            if (!isCpu && !isGpu && !isBoard)
            {
                return;
            }

            var limit = isGpu
                ? SensorsService.GpuLimitC
                : isCpu ? SensorsService.CpuLimitC : SensorsService.BoardLimitC;

            foreach (var s in hw.Sensors)
            {
                if (s.SensorType != SensorType.Temperature
                    || s.Value is not float v
                    || float.IsNaN(v)
                    || float.IsInfinity(v))
                {
                    continue;
                }

                var name = s.Name ?? "";
                if (!IsMeasuredTemperature(name))
                {
                    continue;
                }

                if (v >= limit && v > foundPeak)
                {
                    foundPeak = Math.Round((double)v, 1);
                    foundSource = hw.Name + "::" + s.Name;
                    hit = true;
                }
            }

            foreach (var sub in hw.SubHardware)
            {
                Visit(sub, kind);
            }
        }

        foreach (var hw in _computer.Hardware)
        {
            Visit(hw, hw.HardwareType.ToString());
        }

        source = foundSource;
        peak = foundPeak;
        return hit;
    }

    /// <summary>越温保护：不是关掉控制，是把还归我们管的风扇推到满转，再交回。</summary>
    internal static int ForceFull()
    {
        var n = 0;
        if (Channels.Count == 0 && _computer is not null)
        {
            try { ChannelList(false); } catch { }
        }

        foreach (var control in Channels.Values)
        {
            try
            {
                control.SetSoftware(100f);
                n++;
            }
            catch { }
        }

        return n;
    }

    /// <summary>
    /// 进程外回滚守卫：服务被强杀时，没人会去交回风扇，所以另起一个进程盯着心跳文件。
    /// 心跳断了才去开设备动手——平时不占驱动，避免两个进程抢同一颗 SuperIO。
    /// </summary>
    internal static int RollbackGuard(string hbPath, int timeoutSec)
    {
        var started = DateTime.UtcNow;
        SensorsService.Log("guard_started hb=" + hbPath + " timeout=" + timeoutSec);

        while (true)
        {
            if (!File.Exists(hbPath))
            {
                // 心跳文件被删 = 服务已经正常交回，守卫不需要动手。
                SensorsService.Log("guard_disarm");
                return 0;
            }

            var age = (DateTime.UtcNow - File.GetLastWriteTimeUtc(hbPath)).TotalSeconds;
            if (age > timeoutSec)
            {
                if (!OpenComputer(out var error))
                {
                    SensorsService.Log("guard_open_failed " + error);
                    return 5;
                }

                var n = ReleaseAll();
                CloseForService();
                SensorsService.Log("guard_rollback released=" + n + " stale=" + Math.Round(age, 1));
                return 0;
            }

            if ((DateTime.UtcNow - started).TotalSeconds > 6 * 3600)
            {
                SensorsService.Log("guard_expired");
                return 0;
            }

            Thread.Sleep(1000);
        }
    }

    // —— 曲线引擎要用到的四个口子：拿通道、按通道写、按 id 读温度、列温度源 ——

    internal static bool HasChannel(string id)
    {
        EnsureChannels();
        return id is not null && Channels.ContainsKey(id);
    }

    internal static bool ApplyPercent(string id, double percent)
    {
        EnsureChannels();
        if (id is null || !Channels.TryGetValue(id, out var control) || !IsElevated())
        {
            return false;
        }

        try
        {
            control.SetSoftware((float)percent);
            return true;
        }
        catch
        {
            return false;
        }
    }

    /// <summary>把单个通道交回 BIOS：曲线被关掉/删掉时，不能把风扇留在软件占位上。</summary>
    internal static bool ReleaseChannel(string id)
    {
        EnsureChannels();
        if (id is null || !Channels.TryGetValue(id, out var control) || !IsElevated())
        {
            return false;
        }

        try
        {
            control.SetDefault();
            return true;
        }
        catch
        {
            return false;
        }
    }

    internal static double? ReadTemperature(string id)
    {
        if (id is null || _computer is null)
        {
            return null;
        }

        foreach (var hw in _computer.Hardware)
        {
            if (TryFindTemperature(hw, hw.Name, id, out var sensor)
                && IsMeasuredTemperature(sensor.Name)
                && sensor.Value is float v
                && !float.IsNaN(v)
                && !float.IsInfinity(v))
            {
                return Math.Round((double)v, 1);
            }
        }

        return null;
    }

    private static bool TryFindTemperature(IHardware hw, string path, string id, out ISensor found)
    {
        found = null;
        var here = path + "::";
        if (id.StartsWith(here, StringComparison.Ordinal))
        {
            var target = id[here.Length..];
            foreach (var s in hw.Sensors)
            {
                if (s.SensorType == SensorType.Temperature && s.Name == target)
                {
                    found = s;
                    return true;
                }
            }

            return false;
        }

        foreach (var sub in hw.SubHardware)
        {
            if (TryFindTemperature(sub, path + " / " + sub.Name, id, out found))
            {
                return true;
            }
        }

        return false;
    }

    /// <summary>
    /// 名字长得像「温度」但其实是阈值线或距上限的传感器：
    /// 固态的 Critical/Warning Temperature 是它自己的报警线（87 °C 恒定值），
    /// CPU 的 "Distance to TjMax" 是距上限还剩多少度（越小越热）。
    /// 这些既不能当越温判据，也不能当曲线输入——曲线拿它当温度会把风扇顶到满转。
    /// </summary>
    internal static bool IsMeasuredTemperature(string name)
    {
        var n = name ?? "";
        return !(n.Contains("Critical", StringComparison.OrdinalIgnoreCase)
                 || n.Contains("Warning", StringComparison.OrdinalIgnoreCase)
                 || n.Contains("Limit", StringComparison.OrdinalIgnoreCase)
                 || n.Contains("Threshold", StringComparison.OrdinalIgnoreCase)
                 || n.Contains("TjMax", StringComparison.OrdinalIgnoreCase)
                 || n.StartsWith("Max", StringComparison.OrdinalIgnoreCase));
    }

    /// <summary>当前读得到数的温度传感器清单：曲线只能从「真读得到」的源里选。</summary>
    internal static List<(string id, string name, double value)> TemperatureSources()
    {
        var sink = new List<(string, string, double)>();
        if (_computer is null)
        {
            return sink;
        }

        void Visit(IHardware hw, string path)
        {
            try { hw.Update(); } catch { }

            foreach (var s in hw.Sensors)
            {
                if (s.SensorType == SensorType.Temperature
                    && IsMeasuredTemperature(s.Name)
                    && s.Value is float v
                    && !float.IsNaN(v)
                    && !float.IsInfinity(v)
                    && v > -20
                    && v < 150)
                {
                    sink.Add((path + "::" + s.Name, s.Name, Math.Round((double)v, 1)));
                }
            }

            foreach (var sub in hw.SubHardware)
            {
                Visit(sub, path + " / " + sub.Name);
            }
        }

        foreach (var hw in _computer.Hardware)
        {
            Visit(hw, hw.Name);
        }

        return sink;
    }

    internal static int ReleaseAllForCurves() => ReleaseAll();

    // "Fan Control #3" -> 3；没有尾号（例如 GPU 上的 "Control"）返回 null。
    private static int? TrailingIndex(string name)
    {
        if (string.IsNullOrEmpty(name))
        {
            return null;
        }

        var end = name.Length;
        var start = end;
        while (start > 0 && char.IsDigit(name[start - 1]))
        {
            start--;
        }

        if (start == end)
        {
            return null;
        }

        return int.TryParse(name.AsSpan(start, end - start), out var v) ? v : null;
    }

    /// <summary>给一路控制项找它的转速传感器；找不到就是这块硬件不回报转速，不是读成 0。</summary>
    private static ISensor MatchFan(
        string controlName,
        int? index,
        Dictionary<int, ISensor> byIndex,
        List<ISensor> fans,
        int controlCount)
    {
        if (index is int i && byIndex.TryGetValue(i, out var byIdx))
        {
            return byIdx;
        }

        if (fans.Count == 0)
        {
            return null;
        }

        var norm = NormalizeSensorName(controlName);
        foreach (var f in fans)
        {
            if (norm.Length > 0 && NormalizeSensorName(f.Name) == norm)
            {
                return f;
            }
        }

        if (controlCount == 1 && fans.Count == 1)
        {
            return fans[0];
        }

        return null;
    }

    /// <summary>去掉「Control」与一切非字母数字，小写化：`Fan Control #1` 与 `Fan #1` 归一后是同一串。</summary>
    private static string NormalizeSensorName(string name)
    {
        if (string.IsNullOrEmpty(name))
        {
            return string.Empty;
        }

        var stripped = name.Replace("Control", string.Empty, StringComparison.OrdinalIgnoreCase);
        var sb = new StringBuilder(stripped.Length);
        foreach (var ch in stripped)
        {
            if (char.IsLetterOrDigit(ch))
            {
                sb.Append(char.ToLowerInvariant(ch));
            }
        }

        return sb.ToString();
    }

    private static bool IsElevated()
    {
        using var identity = WindowsIdentity.GetCurrent();
        return new WindowsPrincipal(identity).IsInRole(WindowsBuiltInRole.Administrator);
    }

    private sealed class Payload
    {
        public bool Ok { get; set; }
        public string CollectedAt { get; set; }
        public bool Elevated { get; set; }
        public int HardwareCount { get; set; }
        public string Reason { get; set; }
        public List<Reading> Readings { get; set; } = new();
    }

    private sealed class Reading
    {
        public string Hardware { get; set; }
        public string Kind { get; set; }
        public string Type { get; set; }
        public string Name { get; set; }
        public double Value { get; set; }
        public string Unit { get; set; }
    }
}
