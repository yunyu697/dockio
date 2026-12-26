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
        for (var i = 0; i < args.Length; i++)
        {
            switch (args[i])
            {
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
                return JsonSerializer.Serialize(
                    new { ok = true, pong = true, elevated = IsElevated(), pid = Environment.ProcessId },
                    JsonOptions);
            case "read":
                return JsonSerializer.Serialize(Collect(), JsonOptions);
            case "channels":
                var probe = req["probe"] is JsonValue pv
                    && pv.TryGetValue<bool>(out var flag) && flag;
                return ChannelList(probe).ToJsonString(JsonOptions);
            case "set":
                return SetChannel((string)req["id"], req["percent"]).ToJsonString(JsonOptions);
            case "release":
                return Release((string)req["id"]).ToJsonString(JsonOptions);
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

        // 同一硬件内的风扇与通道按索引配对（SuperIO 上 Fan #n ↔ Fan Control #n）。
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
            if (s.SensorType != SensorType.Control || s.Control is null)
            {
                continue;
            }

            var id = path + "::" + s.Name;
            Channels[id] = s.Control;

            var index = TrailingIndex(s.Name);
            var rpm = (double?)null;
            var fanName = (string)null;
            if (index is int i && fans.TryGetValue(i, out var fan) && fan.Value is float fv
                && !float.IsNaN(fv) && !float.IsInfinity(fv))
            {
                rpm = Math.Round((double)fv, 1);
                fanName = fan.Name;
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
                ["fanName"] = fanName,
                ["fanRpm"] = rpm,
                ["writable"] = writable,
                ["note"] = probeNote,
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

    private static double? Readback(string id, out double? fanRpm)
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

    private static int ReleaseAll()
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
                control.SetDefault();
                n++;
            }
            catch { }
        }

        return n;
    }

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
