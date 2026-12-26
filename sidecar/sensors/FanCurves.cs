// 风扇曲线引擎（批 Y / Y1）。
//
// 三条口径决定了这里的形状：
//   1) 曲线跑在**服务里**，不跑在界面里。界面关掉、用户锁屏，风扇仍按曲线走；
//      界面只负责下发「曲线定义」，不参与控制回路。
//   2) 曲线定义**落盘**到 %ProgramData%\Dockio\fan-curves.json，服务启动自己读，
//      不依赖 App 先跑一次。
//   3) 曲线用「多点折线 + 滞回 + 起停延迟」：可判定、可测试，够覆盖常用配置；
//      不做任意曲线拟合——那既难验收，也容易在两台机器上跑出不同结果。

using System.Text.Json;
using System.Text.Json.Nodes;
using LibreHardwareMonitor.Hardware;

namespace Dockio.Sensors;

internal static class FanCurves
{
    internal const int SchemaVersion = 1;
    internal const int DefaultHysteresisPercent = 3;
    internal const int DefaultStartDelaySec = 5;

    private static readonly object Gate = new();
    private static readonly JsonSerializerOptions WriteOptions = new() { WriteIndented = true };
    private static readonly List<JsonObject> Curves = new();
    private static readonly Dictionary<string, double> LastApplied = new(StringComparer.Ordinal);

    // 接管顺序（批 Z / Z2）：同一通道只许一个主人。
    // 谁最后被保存/启用，谁就是这个通道的 owner——用户新开一条曲线去接管一路风扇时，
    // 不需要先去把旧曲线停掉；旧的那条会明确标成「让位」，而不是两边每轮互相覆盖。
    private static long _seq;

    private static DateTime _enabledAtUtc = DateTime.UtcNow;
    private static string _loadReason;

    internal static string StorePath => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData), "Dockio", "fan-curves.json");

    /// <summary>服务启动时读一次；坏档只报告原因，不覆盖、不删除用户文件。</summary>
    internal static void Load()
    {
        lock (Gate)
        {
            Curves.Clear();
            LastApplied.Clear();
            _loadReason = null;
            try
            {
                if (!File.Exists(StorePath))
                {
                    _loadReason = "curve_store_absent";
                    return;
                }

                var node = JsonNode.Parse(File.ReadAllText(StorePath)) as JsonObject;
                if (node?.GetValueKind() == JsonValueKind.Object && node["curves"] is JsonArray rows)
                {
                    foreach (var row in rows)
                    {
                        if (row is JsonObject curve && Normalize(curve, out _))
                        {
                            Curves.Add(curve);
                        }
                    }
                }
                else
                {
                    _loadReason = "curve_store_corrupt";
                }
            }
            catch (Exception ex)
            {
                _loadReason = "curve_store_corrupt:" + ex.GetType().Name;
                SensorsService.Log("curve_load_failed " + ex.GetType().Name + ": " + ex.Message);
            }

            _enabledAtUtc = DateTime.UtcNow;
            _seq = Curves.Count == 0 ? 0 : Curves.Max(OwnerSeq);
        }
    }

    /// <summary>整本落盘：先写临时文件再替换，并留一份 .bak——写坏了用户还有一份在。</summary>
    internal static bool Save(out string error)
    {
        error = null;
        try
        {
            var dir = Path.GetDirectoryName(StorePath);
            if (!string.IsNullOrEmpty(dir))
            {
                Directory.CreateDirectory(dir);
            }

            var root = new JsonObject
            {
                ["version"] = SchemaVersion,
                ["savedAt"] = DateTimeOffset.Now.ToString("O"),
                ["curves"] = new JsonArray(Curves.Select(c => c.DeepClone()).ToArray()),
            };

            var temp = StorePath + ".tmp";
            File.WriteAllText(temp, root.ToJsonString(WriteOptions));
            if (File.Exists(StorePath))
            {
                File.Copy(StorePath, StorePath + ".bak", overwrite: true);
            }

            File.Move(temp, StorePath, overwrite: true);
            return true;
        }
        catch (Exception ex)
        {
            error = "curve_save_failed:" + ex.GetType().Name;
            return false;
        }
    }

    internal static JsonObject List() => new()
    {
        ["ok"] = true,
        ["version"] = SchemaVersion,
        ["path"] = StorePath,
        ["loadReason"] = _loadReason,
        ["sources"] = Sources(),
        ["curves"] = new JsonArray(Curves.Select(c => c.DeepClone()).ToArray()),
        ["conflicts"] = Conflicts(),
    };

    /// <summary>可选温度源：只列真实读得到数的温度传感器，不猜「哪一路最准」。</summary>
    internal static JsonArray Sources()
    {
        var sink = new JsonArray();
        foreach (var (id, name, value) in Program.TemperatureSources())
        {
            sink.Add(new JsonObject { ["id"] = id, ["name"] = name, ["value"] = Math.Round(value, 1) });
        }

        return sink;
    }

    /// <summary>新增或按 id 覆盖一条曲线。校验不过就不落盘，并把原因原样回给调用方。</summary>
    internal static JsonObject Upsert(JsonObject curve)
    {
        lock (Gate)
        {
            if (!Normalize(curve, out var reason))
            {
                return Problem(reason);
            }

            var id = (string)curve["id"];
            var index = Curves.FindIndex(c => (string)c["id"] == id);
            if (index >= 0)
            {
                Curves[index] = curve;
            }
            else
            {
                Curves.Add(curve);
            }

            // 刚保存的这条就是它占的那几路的最新主人（Z2）。
            curve["ownerSeq"] = NextSeq();

            if (!Save(out var error))
            {
                return Problem(error);
            }

            _enabledAtUtc = DateTime.UtcNow;
            return new JsonObject { ["ok"] = true, ["curve"] = curve.DeepClone(), ["saved"] = true };
        }
    }

    internal static JsonObject Delete(string id)
    {
        lock (Gate)
        {
            var target = Curves.FirstOrDefault(c => (string)c["id"] == id);
            if (target is null)
            {
                return Problem("curve_not_found");
            }

            var released = ReleaseTargets(target);
            Curves.Remove(target);
            LastApplied.Remove(id);
            return Save(out var error)
                ? new JsonObject { ["ok"] = true, ["deleted"] = 1, ["released"] = released }
                : Problem(error);
        }
    }

    internal static JsonObject Toggle(string id, bool enabled)
    {
        lock (Gate)
        {
            var curve = Curves.FirstOrDefault(c => (string)c["id"] == id);
            if (curve is null)
            {
                return Problem("curve_not_found");
            }

            curve["enabled"] = enabled;
            if (enabled)
            {
                // 重新启用的这条也拿回接管权：启用是个明确动作，用户期望它现在生效。
                curve["ownerSeq"] = NextSeq();
            }

            _enabledAtUtc = DateTime.UtcNow;

            // 关掉一条曲线就必须把它占的通道交回 BIOS，否则风扇会卡在最后一个百分比上。
            var released = enabled ? 0 : ReleaseTargets(curve);
            if (!enabled)
            {
                LastApplied.Remove(id);
            }

            return Save(out var error)
                ? new JsonObject { ["ok"] = true, ["id"] = id, ["enabled"] = enabled, ["released"] = released }
                : Problem(error);
        }
    }

    /// <summary>交回一条曲线占的通道；还被别的启用曲线引用的通道不动。</summary>
    private static int ReleaseTargets(JsonObject curve)
    {
        var others = Curves
            .Where(c => !ReferenceEquals(c, curve) && Truthy(c["enabled"]))
            .SelectMany(c => (c["targets"] as JsonArray ?? new JsonArray()).Select(t => (string)t))
            .Where(s => s is not null)
            .ToHashSet(StringComparer.Ordinal);

        var released = 0;
        foreach (var raw in curve["targets"] as JsonArray ?? new JsonArray())
        {
            var channel = (string)raw;
            if (channel is not null && !others.Contains(channel) && Program.ReleaseChannel(channel))
            {
                released++;
            }
        }

        return released;
    }

    /// <summary>每轮控制回路：读源温度 → 折线插值 → 滞回 → 逐目标通道写入。</summary>
    internal static void Tick()
    {
        List<JsonObject> active;
        lock (Gate)
        {
            active = Curves.Where(c => Truthy(c["enabled"])).ToList();
        }

        if (active.Count == 0)
        {
            return;
        }

        var now = DateTime.UtcNow;
        var warm = false;
        var rows = new JsonArray();

        // 先算这一轮的接管归属：一个通道只写一次，避免两条曲线同轮互相覆盖（Z2）。
        var owners = Ownership(active);

        foreach (var curve in active)
        {
            var id = (string)curve["id"];
            var delay = (int)(Number(curve["startDelaySec"]) ?? DefaultStartDelaySec);
            var percent = Compute(curve, now, delay, out var sourceTemp, out var reason);
            var shadowed = 0;
            string yieldedTo = null;

            if (percent is double target)
            {
                foreach (var raw in curve["targets"] as JsonArray ?? new JsonArray())
                {
                    var channel = (string)raw;
                    if (channel is null)
                    {
                        continue;
                    }

                    if (owners.TryGetValue(channel, out var holder) && holder != id)
                    {
                        // 这一路已被更新的曲线接管：不写，但要把「让位给谁」说清。
                        shadowed++;
                        yieldedTo = holder;
                        continue;
                    }

                    if (Program.ApplyPercent(channel, target))
                    {
                        warm = true;
                    }
                }
            }

            rows.Add(new JsonObject
            {
                ["id"] = id,
                ["sourceTemp"] = sourceTemp,
                ["percent"] = percent,
                ["reason"] = reason,
                ["shadowed"] = shadowed,
                ["yieldedTo"] = yieldedTo,
            });
        }

        LastTick = rows;

        if (warm)
        {
            // 只要这一轮真写了通道，就按「软件接管」上保险：看门狗 + 进程外守卫。
            SensorsService.OnSoftwareControl();
        }
    }

    private static double? Compute(JsonObject curve, DateTime now, int delaySec, out double? sourceTemp, out string reason)
    {
        sourceTemp = null;
        reason = null;

        var id = (string)curve["id"] ?? "";

        if (now - _enabledAtUtc < TimeSpan.FromSeconds(delaySec))
        {
            reason = "curve_start_delay";
            return null;
        }

        var source = (string)curve["source"];
        sourceTemp = source is null ? null : Program.ReadTemperature(source);
        if (sourceTemp is not double temp)
        {
            reason = "curve_source_unreadable";
            return null;
        }

        var points = Points(curve["points"] as JsonArray);
        if (points.Count < 2)
        {
            reason = "curve_points_invalid";
            return null;
        }

        var percent = Interpolate(points, temp);
        var hysteresis = Number(curve["hysteresisPercent"]) ?? DefaultHysteresisPercent;

        if (LastApplied.TryGetValue(id, out var last) && Math.Abs(percent - last) < hysteresis)
        {
            // 滞回：小于阈值的变化不写，避免在阈值附近来回抖。
            percent = last;
        }

        LastApplied[id] = percent;
        return Math.Round(percent, 1);
    }

    private static double Interpolate(List<(double Temp, double Percent)> points, double temp)
    {
        if (temp <= points[0].Temp)
        {
            return points[0].Percent;
        }

        if (temp >= points[^1].Temp)
        {
            return points[^1].Percent;
        }

        for (var i = 1; i < points.Count; i++)
        {
            if (temp <= points[i].Temp)
            {
                var (t0, p0) = points[i - 1];
                var (t1, p1) = points[i];
                var span = t1 - t0;
                return span <= 0 ? p1 : p0 + (p1 - p0) * (temp - t0) / span;
            }
        }

        return points[^1].Percent;
    }

    /// <summary>有没有启用的曲线——心跳超时只收「界面手动开的控制」，曲线在跑时主人是曲线。</summary>
    internal static bool HasEnabled
    {
        get
        {
            lock (Gate)
            {
                return Curves.Any(c => Truthy(c["enabled"]));
            }
        }
    }

    /// <summary>最近一轮控制回路的读数，给界面一个「曲线到底在做什么」的事实。</summary>
    internal static JsonArray LastTick { get; private set; } = new();

    internal static JsonObject Status() => new()
    {
        ["ok"] = true,
        ["tick"] = LastTick.DeepClone(),
        ["applied"] = new JsonArray(LastApplied
            .Select(kv => (JsonNode)new JsonObject { ["id"] = kv.Key, ["percent"] = kv.Value })
            .ToArray()),
        ["conflicts"] = Conflicts(),
    };

    /// <summary>通道 → 接管它的曲线 id。ownerSeq 大者胜；同值按列表顺序，保证每轮结果一致。</summary>
    private static Dictionary<string, string> Ownership(IEnumerable<JsonObject> active)
    {
        var owners = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (var curve in active.OrderByDescending(OwnerSeq))
        {
            var id = (string)curve["id"];
            if (id is null)
            {
                continue;
            }

            foreach (var raw in curve["targets"] as JsonArray ?? new JsonArray())
            {
                if ((string)raw is string channel && !owners.ContainsKey(channel))
                {
                    owners[channel] = id;
                }
            }
        }

        return owners;
    }

    /// <summary>启用曲线之间抢同一路通道时，摊成「谁管、谁让位」，让界面能当面说清。</summary>
    internal static JsonArray Conflicts()
    {
        List<JsonObject> enabled;
        lock (Gate)
        {
            enabled = Curves.Where(c => Truthy(c["enabled"])).ToList();
        }

        var claimants = new Dictionary<string, List<string>>(StringComparer.Ordinal);
        foreach (var curve in enabled.OrderByDescending(OwnerSeq))
        {
            var id = (string)curve["id"];
            if (id is null)
            {
                continue;
            }

            foreach (var raw in curve["targets"] as JsonArray ?? new JsonArray())
            {
                if ((string)raw is not string channel)
                {
                    continue;
                }

                if (!claimants.TryGetValue(channel, out var list))
                {
                    list = new List<string>();
                    claimants[channel] = list;
                }

                if (!list.Contains(id))
                {
                    list.Add(id);
                }
            }
        }

        var sink = new JsonArray();
        foreach (var (channel, ids) in claimants)
        {
            if (ids.Count < 2)
            {
                continue;
            }

            sink.Add(new JsonObject
            {
                ["channel"] = channel,
                ["owner"] = ids[0],
                ["others"] = new JsonArray(ids.Skip(1).Select(x => (JsonNode)JsonValue.Create(x)).ToArray()),
            });
        }

        return sink;
    }

    // 序号是整数，但 JSON 里可能被写成 1 或 1.0：两种都认，认不出来当 0（老档没有这个字段）。
    private static long OwnerSeq(JsonObject curve)
    {
        if (curve["ownerSeq"] is not JsonValue value)
        {
            return 0;
        }

        if (value.TryGetValue<long>(out var asLong))
        {
            return asLong;
        }

        return value.TryGetValue<double>(out var asDouble) ? (long)asDouble : 0;
    }

    private static long NextSeq() => ++_seq;

    /// <summary>关掉全部曲线并把通道交回 BIOS：不留下「曲线关了自己还在占位」的状态。</summary>
    internal static JsonObject Clear()
    {
        lock (Gate)
        {
            foreach (var curve in Curves)
            {
                curve["enabled"] = false;
            }

            LastApplied.Clear();
            LastTick = new JsonArray();
        }

        var released = Program.ReleaseAllForCurves();
        var saved = Save(out var error);
        return new JsonObject
        {
            ["ok"] = saved,
            ["released"] = released,
            ["reason"] = error,
        };
    }

    // 校验 + 规范化：缺省字段补默认值，点序按温度升序，目标与源必须指得到真实对象。
    private static bool Normalize(JsonObject curve, out string reason)
    {
        reason = null;

        var id = (string)curve["id"];
        if (string.IsNullOrWhiteSpace(id))
        {
            reason = "curve_missing_id";
            return false;
        }

        if (curve["name"] is null)
        {
            curve["name"] = id;
        }

        var source = (string)curve["source"];
        if (string.IsNullOrWhiteSpace(source))
        {
            reason = "curve_missing_source";
            return false;
        }

        if (curve["targets"] is not JsonArray targets || targets.Count == 0)
        {
            reason = "curve_missing_targets";
            return false;
        }

        foreach (var raw in targets)
        {
            var channel = (string)raw;
            if (channel is null || !Program.HasChannel(channel))
            {
                reason = "curve_unknown_target";
                return false;
            }
        }

        var points = Points(curve["points"] as JsonArray);
        if (points.Count < 2)
        {
            reason = "curve_points_invalid";
            return false;
        }

        var sorted = new JsonArray();
        foreach (var (temp, percent) in points)
        {
            if (temp < -20 || temp > 120 || percent < 0 || percent > 100)
            {
                reason = "curve_points_out_of_range";
                return false;
            }

            sorted.Add(new JsonArray { temp, percent });
        }

        curve["points"] = sorted;
        curve["enabled"] ??= true;
        curve["hysteresisPercent"] ??= DefaultHysteresisPercent;
        curve["startDelaySec"] ??= DefaultStartDelaySec;
        return true;
    }

    private static List<(double Temp, double Percent)> Points(JsonArray points)
    {
        var list = new List<(double, double)>();
        if (points is null)
        {
            return list;
        }

        foreach (var raw in points)
        {
            if (raw is not JsonArray pair || pair.Count < 2)
            {
                continue;
            }

            if (pair[0] is JsonValue tv && tv.TryGetValue<double>(out var temp)
                && pair[1] is JsonValue pv && pv.TryGetValue<double>(out var percent))
            {
                list.Add((temp, percent));
            }
        }

        list.Sort((a, b) => a.Item1.CompareTo(b.Item1));
        return list;
    }

    private static bool Truthy(JsonNode node) =>
        node is JsonValue v && v.TryGetValue<bool>(out var flag) && flag;

    private static double? Number(JsonNode node) =>
        node is JsonValue v && v.TryGetValue<double>(out var d) ? d : null;

    private static JsonObject Problem(string reason) => new() { ["ok"] = false, ["reason"] = reason };
}
