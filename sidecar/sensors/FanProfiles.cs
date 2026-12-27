// 风扇方案（批 AA / AA1）：把「定速」和「曲线」收成同一类对象。
//
// 三条口径决定这里的形状：
//   1) 一路风扇同一时刻只能被一个方案接管。启用一个方案就是抢占：覆盖同通道的旧方案
//      自动停用，并把「抢了谁」随回执返回，界面不必自己算，也不会两个控制器互相覆盖。
//   2) 定速也落盘、也每轮重写。只写一次的手动值活不过一次服务重启，那不叫方案；
//      每轮重写同时兼作「BIOS 想抢回去」的兜底。
//   3) 停方案/删方案就把通道交回 BIOS，风扇不会卡在最后一个百分比上。
//
// 老档兼容：v1 的 `fan-curves.json` 只读不写，迁移成 type=curve 的方案落到新档
// `fan-profiles.json`(v2)。用户原文件一个字节都不动。

using System.Text.Json;
using System.Text.Json.Nodes;

namespace Dockio.Sensors;

internal static class FanProfiles
{
    internal const int SchemaVersion = 2;
    internal const int DefaultHysteresisPercent = 3;
    internal const int DefaultStartDelaySec = 5;
    // FanControl 曲线的 step 就是 8：一轮最多挪这么多，温度跳一格不会让风扇整段呼啸。
    internal const int DefaultStepPercent = 8;

    private static readonly object Gate = new();
    private static readonly JsonSerializerOptions WriteOptions = new() { WriteIndented = true };
    private static readonly List<JsonObject> Profiles = new();
    private static readonly Dictionary<string, string> Aliases = new(StringComparer.Ordinal);
    private static readonly Dictionary<string, double> LastApplied = new(StringComparer.Ordinal);
    // 加载期没通过校验的方案：保留在内存与文件里，只是不参与控制，并把原因带在快照上。
    // 绝不能在加载阶段丢弃——下一次 Save 会按内存重写，等于把用户的方案从盘上删掉。
    private static readonly Dictionary<string, string> Rejected = new(StringComparer.Ordinal);

    // 抢占顺序：数字大的更晚启用。仅用于「谁最后动的谁生效」的兜底与显示顺序。
    private static long _seq;

    private static DateTime _enabledAtUtc = DateTime.UtcNow;
    private static string _loadReason;

    private static string DataDir => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData), "Dockio");

    internal static string StorePath => Path.Combine(DataDir, "fan-profiles.json");

    /// <summary>批 Y 的旧档：只读，用来迁移。</summary>
    internal static string LegacyPath => Path.Combine(DataDir, "fan-curves.json");

    /// <summary>服务启动时读一次；坏档只报原因，不覆盖、不删除用户文件。</summary>
    internal static void Load()
    {
        lock (Gate)
        {
            Profiles.Clear();
            Aliases.Clear();
            LastApplied.Clear();
            Rejected.Clear();
            _loadReason = null;

            try
            {
                if (File.Exists(StorePath))
                {
                    LoadCurrent();
                }
                else if (File.Exists(LegacyPath))
                {
                    if (MigrateLegacy())
                    {
                        _loadReason = Save(out var migrateError)
                            ? "profiles_migrated"
                            : migrateError ?? "profile_migrate_failed";
                    }
                    else
                    {
                        _loadReason ??= "profile_migrate_failed";
                    }
                }
                else
                {
                    _loadReason = "profile_store_absent";
                }
            }
            catch (Exception ex)
            {
                _loadReason = "profile_store_corrupt:" + ex.GetType().Name;
                SensorsService.Log("profile_load_failed " + ex.GetType().Name + ": " + ex.Message);
            }

            _enabledAtUtc = DateTime.UtcNow;
            _seq = Profiles.Count == 0 ? 0 : Profiles.Max(SeqOf);
        }
    }

    private static void LoadCurrent()
    {
        var node = JsonNode.Parse(File.ReadAllText(StorePath)) as JsonObject;
        if (node?.GetValueKind() != JsonValueKind.Object || node["profiles"] is not JsonArray rows)
        {
            _loadReason = "profile_store_corrupt";
            return;
        }

        foreach (var row in rows)
        {
            if (row is not JsonObject profile)
            {
                continue;
            }

            // 校验只回答「这条能不能用来控风扇」，不回答「要不要留下它」。
            // 在这里丢等于：只要有一个字段读不出，用户下次任何一次保存都会把它从盘上抹掉。
            if (!Normalize(profile, out var reason))
            {
                var id = (string)profile["id"] ?? "";
                Rejected[id] = reason;
                SensorsService.Log($"profile_rejected id={id} reason={reason}");
            }

            Profiles.Add(profile);
        }

        if (node["aliases"] is JsonObject aliases)
        {
            foreach (var (channel, value) in aliases)
            {
                if (value is JsonValue v && v.TryGetValue<string>(out var text) && !string.IsNullOrWhiteSpace(text))
                {
                    Aliases[channel] = text;
                }
            }
        }
    }

    /// <summary>v1 曲线 → type=curve 方案。只读旧档，写的是新档。</summary>
    private static bool MigrateLegacy()
    {
        var node = JsonNode.Parse(File.ReadAllText(LegacyPath)) as JsonObject;
        if (node?["curves"] is not JsonArray rows)
        {
            _loadReason = "profile_store_corrupt:legacy";
            return false;
        }

        foreach (var row in rows)
        {
            if (row is not JsonObject curve)
            {
                continue;
            }

            var id = (string)curve["id"];
            if (string.IsNullOrWhiteSpace(id))
            {
                continue;
            }

            var migrated = new JsonObject
            {
                ["id"] = id,
                ["name"] = (string)curve["name"] ?? id,
                ["type"] = "curve",
                ["enabled"] = Truthy(curve["enabled"]),
                ["targets"] = curve["targets"]?.DeepClone() ?? new JsonArray(),
                ["source"] = curve["source"]?.DeepClone(),
                ["points"] = curve["points"]?.DeepClone() ?? new JsonArray(),
                ["hysteresisPercent"] = curve["hysteresisPercent"]?.DeepClone() ?? DefaultHysteresisPercent,
                ["startDelaySec"] = curve["startDelaySec"]?.DeepClone() ?? DefaultStartDelaySec,
                ["seq"] = SeqOf(curve),
            };

            if (Normalize(migrated, out _))
            {
                Profiles.Add(migrated);
            }
        }

        SensorsService.Log("profiles_migrated " + Profiles.Count);
        return true;
    }

    /// <summary>整本落盘：先写临时文件再替换，并留一份 .bak——写坏了用户还有一份在。</summary>
    internal static bool Save(out string error)
    {
        error = null;
        try
        {
            Directory.CreateDirectory(DataDir);

            var aliases = new JsonObject();
            foreach (var (channel, alias) in Aliases)
            {
                aliases[channel] = alias;
            }

            var root = new JsonObject
            {
                ["version"] = SchemaVersion,
                ["savedAt"] = DateTimeOffset.Now.ToString("O"),
                ["aliases"] = aliases,
                ["profiles"] = new JsonArray(Profiles.Select(p => p.DeepClone()).ToArray()),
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
            error = "profile_save_failed:" + ex.GetType().Name;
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
        ["profiles"] = Snapshot(),
        ["aliases"] = AliasMap(),
        ["tick"] = LastTick.DeepClone(),
        ["conflicts"] = Conflicts(),
    };

    private static JsonArray Snapshot()
    {
        lock (Gate)
        {
            var rows = new JsonArray();
            foreach (var profile in Profiles.OrderByDescending(SeqOf))
            {
                var copy = profile.DeepClone();
                var id = (string)copy["id"] ?? "";
                if (Rejected.TryGetValue(id, out var reason))
                {
                    // 带原因、并且对外一律算停用：它还在盘上，但这一轮没有在控风扇。
                    copy["rejected"] = reason;
                    copy["enabled"] = false;
                }

                rows.Add(copy);
            }

            return rows;
        }
    }

    private static JsonObject AliasMap()
    {
        lock (Gate)
        {
            var sink = new JsonObject();
            foreach (var (channel, alias) in Aliases)
            {
                sink[channel] = alias;
            }

            return sink;
        }
    }

    /// <summary>通道别名（没有就是 null，界面回落到通道原名）。</summary>
    internal static string AliasOf(string channel)
    {
        lock (Gate)
        {
            return channel is not null && Aliases.TryGetValue(channel, out var alias) ? alias : null;
        }
    }

    /// <summary>这一路现在归谁：`static:&lt;id&gt;` / `curve:&lt;id&gt;` / null（=BIOS 控制）。</summary>
    internal static string HeldBy(string channel)
    {
        lock (Gate)
        {
            foreach (var profile in Profiles.Where(p => Truthy(p["enabled"])).OrderByDescending(SeqOf))
            {
                if (TargetsOf(profile).Contains(channel, StringComparer.Ordinal))
                {
                    return ((string)profile["type"] ?? "curve") + ":" + (string)profile["id"];
                }
            }

            return null;
        }
    }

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

    /// <summary>新增或按 id 覆盖一个方案。校验不过就不落盘，原因原样回给调用方。</summary>
    internal static JsonObject Upsert(JsonObject profile)
    {
        lock (Gate)
        {
            if (!Normalize(profile, out var reason))
            {
                return Problem(reason);
            }

            var id = (string)profile["id"];
            var index = Profiles.FindIndex(p => (string)p["id"] == id);
            if (index >= 0)
            {
                Profiles[index] = profile;
            }
            else
            {
                Profiles.Add(profile);
            }

            // 这次存进来的已经过校验：把加载期的「不能用」标记撤掉。
            Rejected.Remove(id ?? "");

            var displaced = new JsonArray();
            if (Truthy(profile["enabled"]))
            {
                profile["seq"] = NextSeq();
                displaced = DisplaceConflicts(profile);
                // 起停延迟按「这一次启用」算；改一条已启用曲线时也应重新起算。
                _enabledAtUtc = DateTime.UtcNow;
            }

            if (!Save(out var error))
            {
                return Problem(error);
            }

            return new JsonObject
            {
                ["ok"] = true,
                ["profile"] = profile.DeepClone(),
                ["saved"] = true,
                ["displaced"] = displaced,
            };
        }
    }

    internal static JsonObject Toggle(string id, bool enabled)
    {
        lock (Gate)
        {
            var profile = Profiles.FirstOrDefault(p => (string)p["id"] == id);
            if (profile is null)
            {
                return Problem("profile_not_found");
            }

            var displaced = new JsonArray();
            var released = 0;

            if (enabled)
            {
                profile["enabled"] = true;
                profile["seq"] = NextSeq();
                // 起停延迟从「这一次启用」开始算，不是从写档那一刻。
                _enabledAtUtc = DateTime.UtcNow;
                displaced = DisplaceConflicts(profile);
            }
            else
            {
                profile["enabled"] = false;
                released = ReleaseExclusive(profile);
                LastApplied.Remove(id);
            }

            return Save(out var error)
                ? new JsonObject
                {
                    ["ok"] = true,
                    ["id"] = id,
                    ["enabled"] = enabled,
                    ["released"] = released,
                    ["displaced"] = displaced,
                }
                : Problem(error);
        }
    }

    internal static JsonObject Delete(string id)
    {
        lock (Gate)
        {
            var target = Profiles.FirstOrDefault(p => (string)p["id"] == id);
            if (target is null)
            {
                return Problem("profile_not_found");
            }

            var released = Truthy(target["enabled"]) ? ReleaseExclusive(target) : 0;
            Profiles.Remove(target);
            LastApplied.Remove(id);
            Rejected.Remove(id);

            return Save(out var error)
                ? new JsonObject { ["ok"] = true, ["deleted"] = 1, ["released"] = released }
                : Problem(error);
        }
    }

    internal static JsonObject SetAlias(string channel, string alias)
    {
        lock (Gate)
        {
            if (string.IsNullOrWhiteSpace(channel) || !Program.HasChannel(channel))
            {
                return Problem("unknown_channel");
            }

            var text = alias?.Trim();
            if (string.IsNullOrEmpty(text))
            {
                Aliases.Remove(channel);
            }
            else
            {
                Aliases[channel] = text.Length > 40 ? text[..40] : text;
            }

            return Save(out var error)
                ? new JsonObject { ["ok"] = true, ["id"] = channel, ["alias"] = AliasOf(channel) }
                : Problem(error);
        }
    }

    /// <summary>关掉全部方案并把通道交回 BIOS：不留下「方案停了自己还在占位」的状态。</summary>
    internal static JsonObject Clear()
    {
        int stopped;
        lock (Gate)
        {
            stopped = Profiles.Count(p => Truthy(p["enabled"]));
            foreach (var profile in Profiles)
            {
                profile["enabled"] = false;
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
            ["stopped"] = stopped,
            ["reason"] = error,
        };
    }

    /// <summary>每轮控制回路：定速直接写、曲线算完再写；一个通道只由它的 owner 写。</summary>
    internal static void Tick()
    {
        List<JsonObject> active;
        lock (Gate)
        {
            active = Profiles
                .Where(p => Truthy(p["enabled"]) && !Rejected.ContainsKey((string)p["id"] ?? ""))
                .ToList();
        }

        if (active.Count == 0)
        {
            return;
        }

        var now = DateTime.UtcNow;
        var warm = false;
        var rows = new JsonArray();

        var owners = Ownership(active);

        foreach (var profile in active)
        {
            var id = (string)profile["id"];
            var type = (string)profile["type"] ?? "curve";
            var shadowed = 0;
            string yieldedTo = null;
            double? sourceTemp = null;
            string reason = null;
            var written = new JsonArray();

            double? percent;
            if (type == "static")
            {
                percent = Number(profile["percent"]);
                if (percent is null)
                {
                    reason = "profile_percent_missing";
                }
            }
            else
            {
                var delay = (int)(Number(profile["startDelaySec"]) ?? DefaultStartDelaySec);
                percent = Compute(profile, now, delay, out sourceTemp, out reason);
            }

            if (percent is double target)
            {
                foreach (var channel in TargetsOf(profile))
                {
                    if (owners.TryGetValue(channel, out var holder) && holder != id)
                    {
                        shadowed++;
                        yieldedTo = holder;
                        continue;
                    }

                    if (Program.ApplyPercent(channel, target))
                    {
                        warm = true;
                    }

                    // 写后立刻读回：这一路固件到底收没收到，就在这一行里定死。
                    // 界面若拿「10 秒抽样一次的实际转速」当判据，会撞上 BIOS 覆盖的间隙，
                    // 把跑得好好的风扇标成警告——判据必须来自写入后的即时读数。
                    var readback = Program.Readback(channel, out _);
                    written.Add(new JsonObject
                    {
                        ["channel"] = channel,
                        ["target"] = Math.Round(target, 1),
                        ["readback"] = readback,
                        ["applied"] = readback is double rb && Math.Abs(rb - target) <= 2.0,
                    });
                }
            }

            rows.Add(new JsonObject
            {
                ["id"] = id,
                ["type"] = type,
                ["sourceTemp"] = sourceTemp,
                ["percent"] = percent,
                ["reason"] = reason,
                ["shadowed"] = shadowed,
                ["yieldedTo"] = yieldedTo,
                ["written"] = written,
            });
        }

        LastTick = rows;

        if (warm)
        {
            // 只要这一轮真写了通道，就按「软件接管」上保险：看门狗 + 进程外守卫。
            SensorsService.OnSoftwareControl();
        }
    }

    private static double? Compute(JsonObject profile, DateTime now, int delaySec, out double? sourceTemp, out string reason)
    {
        sourceTemp = null;
        reason = null;

        var id = (string)profile["id"] ?? "";

        if (now - _enabledAtUtc < TimeSpan.FromSeconds(delaySec))
        {
            reason = "curve_start_delay";
            return null;
        }

        var source = (string)profile["source"];
        sourceTemp = source is null ? null : Program.ReadTemperature(source);
        if (sourceTemp is not double temp)
        {
            reason = "curve_source_unreadable";
            return null;
        }

        var points = Points(profile["points"] as JsonArray);
        if (points.Count < 2)
        {
            reason = "curve_points_invalid";
            return null;
        }

        var percent = Interpolate(points, temp);
        var lastApplied = LastApplied.TryGetValue(id, out var last) ? last : (double?)null;

        // 起停滞环（FanControl 的 Start / Stop）：低于停转阈值归 0；从 0 起步时先抬到起转阈值。
        // 两项都填 0 就是整段不启用——不填不替用户做决定。
        var startPercent = Number(profile["startPercent"]) ?? 0;
        var stopPercent = Number(profile["stopPercent"]) ?? 0;
        if (stopPercent > 0 && percent < stopPercent && (lastApplied ?? stopPercent) > 0)
        {
            percent = 0;
        }
        else if (startPercent > 0 && percent > 0 && (lastApplied ?? startPercent) <= 0)
        {
            percent = Math.Max(percent, startPercent);
        }

        // 单步限幅（FanControl 的 step）：跟上次写下去的值比，一轮最多挪 step 个百分点。
        var step = Number(profile["stepPercent"]) ?? DefaultStepPercent;
        if (lastApplied is double previous && step > 0 && step < 100 && Math.Abs(percent - previous) > step)
        {
            percent = Math.Min(100, Math.Max(0, previous + Math.Sign(percent - previous) * step));
        }

        var hysteresis = Number(profile["hysteresisPercent"]) ?? DefaultHysteresisPercent;
        if (lastApplied is double baseline && Math.Abs(percent - baseline) < hysteresis)
        {
            percent = baseline; // 滞回：小于阈值的变化不写，避免在阈值附近来回抖。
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

    /// <summary>有没有启用的方案——心跳超时只收「界面手动开的控制」，方案在跑时主人是方案。</summary>
    internal static bool HasEnabled
    {
        get
        {
            lock (Gate)
            {
                return Profiles.Any(p => Truthy(p["enabled"]) && !Rejected.ContainsKey((string)p["id"] ?? ""));
            }
        }
    }

    /// <summary>最近一轮控制回路的读数，给界面一个「到底在做什么」的事实。</summary>
    internal static JsonArray LastTick { get; private set; } = new();

    /// <summary>通道 → 接管它的方案 id。存储层已保证唯一，这里兜底防手改档。</summary>
    private static Dictionary<string, string> Ownership(IEnumerable<JsonObject> active)
    {
        var owners = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (var profile in active.OrderByDescending(SeqOf))
        {
            var id = (string)profile["id"];
            if (id is null)
            {
                continue;
            }

            foreach (var channel in TargetsOf(profile))
            {
                if (!owners.ContainsKey(channel))
                {
                    owners[channel] = id;
                }
            }
        }

        return owners;
    }

    /// <summary>启用中的方案之间抢同一路时，摊成「谁管、谁让位」，让界面能当面说清。</summary>
    internal static JsonArray Conflicts()
    {
        List<JsonObject> enabled;
        lock (Gate)
        {
            enabled = Profiles
                .Where(p => Truthy(p["enabled"]) && !Rejected.ContainsKey((string)p["id"] ?? ""))
                .ToList();
        }

        var claimants = new Dictionary<string, List<string>>(StringComparer.Ordinal);
        foreach (var profile in enabled.OrderByDescending(SeqOf))
        {
            var id = (string)profile["id"];
            if (id is null)
            {
                continue;
            }

            foreach (var channel in TargetsOf(profile))
            {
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

    /// <summary>启用即抢占：把覆盖同通道的其它启用方案停掉，返回「停用了谁、让出哪几路」。</summary>
    private static JsonArray DisplaceConflicts(JsonObject profile)
    {
        var mine = TargetsOf(profile).ToHashSet(StringComparer.Ordinal);
        var id = (string)profile["id"];
        var sink = new JsonArray();

        foreach (var other in Profiles)
        {
            if (ReferenceEquals(other, profile) || (string)other["id"] == id || !Truthy(other["enabled"]))
            {
                continue;
            }

            var shared = TargetsOf(other).Where(mine.Contains).ToList();
            if (shared.Count == 0)
            {
                continue;
            }

            other["enabled"] = false;
            LastApplied.Remove((string)other["id"] ?? "");

            sink.Add(new JsonObject
            {
                ["id"] = (string)other["id"],
                ["name"] = (string)other["name"],
                ["channels"] = new JsonArray(shared.Select(c => (JsonNode)JsonValue.Create(c)).ToArray()),
            });
        }

        return sink;
    }

    /// <summary>交回「只被这个方案占着」的通道；还被别的启用方案引用的不动。</summary>
    private static int ReleaseExclusive(JsonObject profile)
    {
        var others = Profiles
            .Where(p => !ReferenceEquals(p, profile) && Truthy(p["enabled"]))
            .SelectMany(TargetsOf)
            .ToHashSet(StringComparer.Ordinal);

        var released = 0;
        foreach (var channel in TargetsOf(profile))
        {
            if (!others.Contains(channel) && Program.ReleaseChannel(channel))
            {
                released++;
            }
        }

        return released;
    }

    // 序号是整数，但 JSON 里可能被写成 1 或 1.0：两种都认，认不出来当 0。
    private static long SeqOf(JsonObject profile)
    {
        if (profile["seq"] is not JsonValue value)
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

    private static List<string> TargetsOf(JsonObject profile)
    {
        var list = new List<string>();
        if (profile["targets"] is JsonArray rows)
        {
            foreach (var raw in rows)
            {
                if ((string)raw is string channel && !string.IsNullOrWhiteSpace(channel))
                {
                    list.Add(channel);
                }
            }
        }

        return list;
    }

    // 校验 + 规范化：类型只认 static/curve，点序按温度升序，目标与源必须指得到真实对象。
    private static bool Normalize(JsonObject profile, out string reason)
    {
        reason = null;

        var id = (string)profile["id"];
        if (string.IsNullOrWhiteSpace(id))
        {
            reason = "profile_missing_id";
            return false;
        }

        var type = (string)profile["type"];
        if (type != "static" && type != "curve")
        {
            reason = "profile_bad_type";
            return false;
        }

        if (string.IsNullOrWhiteSpace((string)profile["name"]))
        {
            profile["name"] = id;
        }

        var targets = TargetsOf(profile);
        if (targets.Count == 0)
        {
            reason = "profile_missing_targets";
            return false;
        }

        foreach (var channel in targets)
        {
            if (!Program.HasChannel(channel))
            {
                reason = "profile_unknown_target";
                return false;
            }
        }

        if (type == "static")
        {
            if (targets.Count > 1)
            {
                reason = "profile_static_single_target";
                return false;
            }

            var percent = Number(profile["percent"]);
            if (percent is not double pct)
            {
                reason = "profile_bad_percent";
                return false;
            }

            if (pct < 0 || pct > 100)
            {
                reason = "profile_percent_out_of_range";
                return false;
            }

            profile.Remove("points");
            profile.Remove("source");
        }
        else
        {
            var source = (string)profile["source"];
            if (string.IsNullOrWhiteSpace(source))
            {
                reason = "curve_missing_source";
                return false;
            }

            var points = Points(profile["points"] as JsonArray);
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

            profile["points"] = sorted;
            // 默认值一律按 double 写：`JsonValue.Create(3)`（int）读 double 会返回 false，
            // 补进去的默认值自己就成了「读不出的数」——旧代码靠 `?? 默认` 把这层错盖住了。
            profile["hysteresisPercent"] ??= (double)DefaultHysteresisPercent;
            profile["startDelaySec"] ??= (double)DefaultStartDelaySec;
            // 响应三项：老档缺字段走默认，越界直接拒——不静默改用户填的数。
            profile["stepPercent"] ??= (double)DefaultStepPercent;
            profile["startPercent"] ??= 0.0;
            profile["stopPercent"] ??= 0.0;
            foreach (var key in new[] { "hysteresisPercent", "stepPercent", "startPercent", "stopPercent" })
            {
                var value = Number(profile[key]);
                if (value is not double v || v < 0 || v > 100)
                {
                    reason = "curve_response_out_of_range";
                    return false;
                }
            }

            profile.Remove("percent");
        }

        profile["enabled"] ??= false;
        profile["seq"] ??= 0.0;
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

    // 读数字必须容忍「整数写成 3 而不是 3.0」：JsonNode 解析出来的 3 是整型，
    // TryGetValue<double> 对它返回 false，整条曲线就会静默退回默认值（用户填 10 s 还是 5 s）。
    private static double? Number(JsonNode node)
    {
        if (node is not JsonValue v)
        {
            return null;
        }

        if (v.TryGetValue<double>(out var d))
        {
            return d;
        }

        if (v.TryGetValue<long>(out var l))
        {
            return l;
        }

        if (v.TryGetValue<int>(out var i))
        {
            return i;
        }

        if (v.TryGetValue<decimal>(out var m))
        {
            return (double)m;
        }

        if (v.TryGetValue<JsonElement>(out var element) && element.ValueKind == JsonValueKind.Number)
        {
            return element.GetDouble();
        }

        return null;
    }

    private static JsonObject Problem(string reason) => new() { ["ok"] = false, ["reason"] = reason };
}
