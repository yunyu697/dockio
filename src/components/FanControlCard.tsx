import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, Gauge, Pencil, Plus, Search, ShieldCheck, Trash2 } from "lucide-react";
import { Switch } from "@/components/Switch";
import {
  fanChannels,
  fanProfileClear,
  fanProfileDelete,
  fanProfileRefreshTray,
  fanProfileSave,
  fanProfiles,
  fanProfileToggle,
  fanServiceInstall,
  fanServiceStatus,
  fanSetAlias,
  fanTouch,
  type FanChannel,
  type FanChannelSnapshot,
  type FanProfile,
  type FanProfileSource,
  type FanProfileState,
  type FanServiceStatus,
} from "@/bridge/tauri";
import { seedWarm, takeWarm } from "@/lib/monitorWarm";

/**
 * 风扇控制卡（批 AA，收成一张卡）。
 *
 * 口径（用户定稿的模型）：
 * · 一张卡两段：**状态**只读（别名 + 实时转速 + 控制方式），**控制**里放「方案」；
 * · 定速与曲线都是「方案」，不在入口处分流——只给「+ 新建方案」，方式在表单里单选；
 * · 一路通道同时只归一个启用方案，启用即抢占（弹确认条，被抢的方案落成「被 X 接管」）；
 * · 没有任何方案启用 = BIOS 控制，方案默认保存成停用，开关才真写风扇；
 * · 方案存服务侧档案（`%ProgramData%\Dockio\fan-profiles.json`），关窗、锁屏照走。
 */
type Draft = {
  id: string;
  name: string;
  kind: "static" | "curve";
  targets: string[];
  percent: number;
  source: string;
  points: [number, number][];
  hysteresisPercent: number;
  startDelaySec: number;
  enabled: boolean;
  editing: boolean;
};

const PRESET_POINTS: [number, number][] = [
  [40, 30],
  [55, 40],
  [70, 65],
  [85, 100],
];

/**
 * 首屏快照：上次读到的真值。只用来「先画出来、再刷新」，不参与任何判断。
 *
 * 为什么要它：状态探测已经是毫秒级（管道探活），可通道 8 路 + 31 个温度源还得走一次管道
 * 往返；冷启动那一两秒整张卡空着，看上去像坏了。用上次读数占位，真值回来就覆盖。
 * 缓存态一律禁止写操作——旧读数不能当现况去点开关。
 */
const CACHE_KEY = "dockio.fan.snapshot.v1";
const CACHE_MAX_AGE_MS = 24 * 3600 * 1000;
/** 上次选过的温度源。31 路里挑过一次，下次不该再从头上找一遍。 */
const SOURCE_LAST_KEY = "dockio.fan.lastSource";

/**
 * 温度源按硬件归类。只用来给选择面板分组，不参与任何匹配或判断——
 * 归错组最多是位置不理想，不会让人选不到。
 */
type SourceGroup = "cpu" | "board" | "gpu" | "drive" | "other";

function groupOfSource(source: FanProfileSource): SourceGroup {
  const text = `${source.id} ${source.name}`.toLowerCase();
  // 显卡先判：AMD 的显存/热点温度叫 GPU Core、GPU Hot Spot，名字里带 core，
  // 先判处理器会把它们归到处理器组（机侧已复现）。
  if (/(gpu|radeon|geforce|nvidia|amdgpu|vddc|hot ?spot|vram)/.test(text)) return "gpu";
  if (/(cpu|core|ryzen|intel|package|ccd|tdie|threadripper)/.test(text)) return "cpu";
  if (/(nuvoton|it87|super io|board|mainboard|mag |tomahawk|chipset|vrm|motherboard|acpi)/.test(text)) {
    return "board";
  }
  if (/(drive|ssd|hdd|nvme|samsung|wdc|seagate|toshiba|crucial|disk|hgst|evo)/.test(text)) return "drive";
  return "other";
}

type FanCache = {
  at: number;
  status: FanServiceStatus;
  snap: FanChannelSnapshot;
  state: FanProfileState;
};

function readFanCache(): FanCache | null {
  try {
    const raw = window.localStorage.getItem(CACHE_KEY);
    if (!raw) return null;
    const cached = JSON.parse(raw) as FanCache;
    if (!cached?.status) return null;
    if (!Array.isArray(cached.snap?.channels) || !Array.isArray(cached.state?.profiles)) return null;
    // 跨天的读数没有参考价值，宁可空一帧也不要拿昨天的风扇当现在。
    if (Date.now() - (cached.at ?? 0) > CACHE_MAX_AGE_MS) return null;
    return cached;
  } catch {
    return null;
  }
}

function writeFanCache(status: FanServiceStatus, snap: FanChannelSnapshot, state: FanProfileState) {
  try {
    window.localStorage.setItem(CACHE_KEY, JSON.stringify({ at: Date.now(), status, snap, state }));
  } catch {
    // 存不下就算了，这只是首屏占位，不影响任何功能。
  }
}

export function FanControlCard() {
  const { t } = useTranslation();
  // 首帧就带上上次的真值（如果有），别让用户对着空卡等管道往返。
  // 首帧就带上真值：应用启动时已经读过一份（monitorWarm），没有才回落到上次的本地缓存。
  const cached = useMemo<FanCache | null>(() => {
    const warm = takeWarm();
    if (warm?.status && warm.channels && warm.profiles) {
      return { at: warm.at, status: warm.status, snap: warm.channels, state: warm.profiles };
    }
    return readFanCache();
  }, []);
  const [status, setStatus] = useState<FanServiceStatus | null>(() => cached?.status ?? null);
  const [snap, setSnap] = useState<FanChannelSnapshot | null>(() => cached?.snap ?? null);
  const [state, setState] = useState<FanProfileState | null>(() => cached?.state ?? null);
  /** 这一帧画的是缓存还是真值；缓存期间禁止一切写操作。 */
  const [fromCache, setFromCache] = useState(() => cached !== null);
  /** 读到哪一步了：给「正在读取」这句话分阶段，别让人等一句没信息的话。 */
  const [phase, setPhase] = useState<"status" | "data" | "ready">(() =>
    cached ? "data" : "status",
  );
  const [failed, setFailed] = useState("");
  const [busy, setBusy] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [installNote, setInstallNote] = useState("");
  const [draft, setDraft] = useState<Draft | null>(null);
  /** 温度源选择面板：31 项塞进原生下拉是找不到的，展开成可搜的分组列表。 */
  const [sourceOpen, setSourceOpen] = useState(false);
  const [sourceQuery, setSourceQuery] = useState("");
  const [receipt, setReceipt] = useState("");
  const [rowBusy, setRowBusy] = useState("");
  const [aliasEdit, setAliasEdit] = useState<{ id: string; value: string } | null>(null);
  /** 启用撞通道时先确认：确认式接管，不硬阻止。 */
  const [pending, setPending] = useState<{ profile: FanProfile; rows: { channel: string; owner: string }[] } | null>(null);

  const load = useCallback(async (probe = false) => {
    setBusy(true);
    setPhase("status");
    try {
      // 三件事一起发。状态探测现在是毫秒级（管道探活），但没必要等它回来再去问通道：
      // 服务不在时这两个请求会立刻失败，不会拖慢失败路径。
      const statusP = fanServiceStatus();
      const snapP = fanChannels(probe).catch(() => null);
      const profP = fanProfiles().catch(() => null);

      const st = await statusP;
      setStatus(st);
      if (st.installed && st.state === "Running") {
        setPhase("data");
        const [s, p] = await Promise.all([snapP, profP]);
        if (s && p) {
          setSnap(s);
          setState(p);
          setFailed(s.ok ? (p.ok ? "" : p.loadReason ?? "") : s.reason ?? "");
          if (s.ok && p.ok) {
            writeFanCache(st, s, p);
            seedWarm({ status: st, channels: s, profiles: p });
          }
        } else {
          // 有一个没应答：旧值不动（缓存里那份还能看），只把原因说出来。
          setFailed(
            (s && !s.ok ? s.reason : "") || (p && !p.ok ? p.loadReason : "") || "pipe_no_answer",
          );
        }
      } else {
        setSnap(null);
        setState(null);
        setFailed("");
      }
    } catch (e) {
      setFailed(String(e));
      setSnap(null);
      setState(null);
    } finally {
      setFromCache(false);
      setPhase("ready");
      setBusy(false);
    }
  }, []);

  useEffect(() => {
    void load(false);
  }, [load]);

  const running = status?.installed === true && status.state === "Running";
  /** 这一帧的读数还算不算数：读的过程中、或是缓存占位时，都不许动开关。 */
  const locked = busy || (fromCache && phase !== "ready");

  // 界面还在看，服务就不该把风扇判成「没人管」；方案读数每 10s 刷一次。
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => {
      void fanTouch().catch(() => {});
      void fanProfiles()
        .then((next) => setState(next))
        .catch(() => {});
      void fanChannels(false)
        .then((next) => setSnap(next))
        .catch(() => {});
    }, 10000);
    return () => window.clearInterval(timer);
  }, [running]);

  const channels = useMemo(() => snap?.channels ?? [], [snap?.channels]);
  const profiles = useMemo(() => state?.profiles ?? [], [state?.profiles]);
  const sources = useMemo(() => state?.sources ?? [], [state?.sources]);
  const enabledCount = useMemo(() => profiles.filter((p) => p.enabled).length, [profiles]);
  const writableChannels = useMemo(() => channels.filter((c) => c.writable !== "no"), [channels]);

  /** 有启用中的曲线方案时，光点得跟上服务 2s 一次的 tick；10s 那一档只管心跳与通道读数。 */
  const liveCurve = useMemo(
    () => (state?.profiles ?? []).some((p) => p.enabled === true && p.type === "curve"),
    [state?.profiles],
  );

  useEffect(() => {
    if (!running || !liveCurve) return;
    const timer = window.setInterval(() => {
      // 窗口在后台时不打管道：光点看不见，读数也没人看。
      if (document.visibilityState !== "visible") return;
      void fanProfiles()
        .then((next) => setState(next))
        .catch(() => {});
    }, 2000);
    return () => window.clearInterval(timer);
  }, [running, liveCurve]);

  /**
   * 温度源分组：最近用过的一组置顶（没有搜索词时），其余按 CPU / 主板 / 显卡 / 硬盘 / 其他。
   * 搜索词直接过滤名字与 id —— 「core」「radeon」「nvme」都能打。
   */
  const sourceBuckets = useMemo(() => {
    const query = sourceQuery.trim().toLowerCase();
    const matched = query
      ? sources.filter(
          (s) => s.name.toLowerCase().includes(query) || s.id.toLowerCase().includes(query),
        )
      : sources;
    let lastId = "";
    try {
      lastId = window.localStorage.getItem(SOURCE_LAST_KEY) ?? "";
    } catch {
      lastId = "";
    }
    const recent = query ? undefined : matched.find((s) => s.id === lastId);
    const groups: { key: string; label: string; items: FanProfileSource[] }[] = [];
    if (recent) {
      groups.push({ key: "recent", label: t("monitor.fan.sourceRecent"), items: [recent] });
    }
    for (const group of ["cpu", "board", "gpu", "drive", "other"] as SourceGroup[]) {
      const items = matched.filter((s) => groupOfSource(s) === group && s.id !== recent?.id);
      if (items.length > 0) {
        groups.push({ key: group, label: t(`monitor.fan.sourceGroup.${group}`), items });
      }
    }
    return { groups, matched };
  }, [sources, sourceQuery, t]);

  const pickSource = (id: string) => {
    setDraft((cur) => (cur ? { ...cur, source: id } : cur));
    try {
      window.localStorage.setItem(SOURCE_LAST_KEY, id);
    } catch {
      // 记不住就算了，不影响选择本身。
    }
    setSourceOpen(false);
    setSourceQuery("");
  };


  const reasonText = (code: string) => {
    const key = `monitor.fan.reason.${code.split(":")[0]}`;
    const text = t(key);
    return text === key ? code : text;
  };

  const nameOfChannel = useCallback(
    (id: string) => {
      const ch = channels.find((c) => c.id === id);
      if (!ch) return id.split("::").pop() ?? id;
      return displayName(ch);
    },
    // displayName 是纯函数，依赖 channels 即可
    [channels],
  );

  const tickOf = (id: string) => (state?.tick ?? []).find((row) => row.id === id);
  /** 曲线光点认的是 tick 里算出来的工作点；这一轮没算出来（有 reason）就不画点，别拿旧点冒充。 */
  const liveOf = (id: string): { temp: number; percent: number } | null => {
    const row = tickOf(id);
    const temp = row?.sourceTemp;
    const percent = row?.percent;
    if (typeof temp !== "number" || typeof percent !== "number") return null;
    return { temp, percent };
  };

  /**
   * 一路的「控制方式」：BIOS / 定速 x% / 曲线「名」· 目标 y%。只读。
   *
   * 硬件不给面子时不许骗人，但也不能反过来冤枉它：判据只认服务侧「写完立刻读回」
   * 的那一笔账（tick.written）。用界面上的 10 秒抽样去比目标会撞上 BIOS 覆盖的间隙，
   * 把正按方案跑的通道标成警告——本机 Fan #1 与 GPU Fan 是真的写不进去，那两路才该亮。
   */
  const controlOf = (ch: FanChannel): { text: string; warn: boolean } => {
    const held = ch.heldBy ?? "";
    const cut = held.indexOf(":");
    if (cut < 0) return { text: t("monitor.fan.controlBios"), warn: false };
    const kind = held.slice(0, cut);
    const id = held.slice(cut + 1);
    const profile = profiles.find((p) => p.id === id);
    const tick = tickOf(id);
    const row = (tick?.written ?? []).find((w) => w.channel === ch.id);
    const warn = row != null && row.applied === false;
    const suffix =
      warn && row?.readback != null
        ? t("monitor.fan.readbackSuffix", { percent: Math.round(row.readback) })
        : "";

    if (kind === "static") {
      const target = Math.round(row?.target ?? profile?.percent ?? 0);
      return { text: t("monitor.fan.controlStatic", { percent: target }) + suffix, warn };
    }
    const name = profile?.name || id;
    if (tick?.percent == null) {
      return { text: t("monitor.fan.controlCurveNoTick", { name }), warn: false };
    }
    const target = Math.round(tick.percent);
    return { text: t("monitor.fan.controlCurve", { name, percent: target }) + suffix, warn };
  };

  /**
   * 停用的方案是不是被别的启用方案占了通道：从 channels 的 heldBy 派生，不是界面记账。
   *
   * 上一版用「启用回执里的 displaced」当场记一笔，重启（或刷新后服务侧重算 heldBy）就丢了，
   * 于是「曲线方案」明明被「机箱常速」占着通道，却只显示一枚灰色「已停用」——刚抢完看得见、
   * 第二天看不见。改为按 heldBy 反查占用者，任何时候都能一眼看出被谁接管。
   */
  const takenOwnerOf = (profile: FanProfile): string | null => {
    if (profile.enabled) return null;
    for (const ch of profile.targets) {
      const held = channels.find((c) => c.id === ch)?.heldBy ?? "";
      const cut = held.indexOf(":");
      if (cut < 0) continue;
      const ownerId = held.slice(cut + 1);
      if (!ownerId || ownerId === profile.id) continue;
      const owner = profiles.find((p) => p.id === ownerId);
      return owner?.name || ownerId;
    }
    return null;
  };

  const toggle = async (profile: FanProfile, confirmed = false) => {
    if (!profile.enabled && !confirmed) {
      const rows = profiles
        .filter((o) => o.enabled && o.id !== profile.id)
        .flatMap((o) =>
          o.targets
            .filter((ch) => profile.targets.includes(ch))
            .map((ch) => ({ channel: ch, owner: o.name || o.id })),
        );
      if (rows.length > 0) {
        setPending({ profile, rows });
        setReceipt("");
        return;
      }
    }

    setRowBusy(profile.id);
    setPending(null);
    try {
      const res = await fanProfileToggle(profile.id, !profile.enabled);
      if (!res.ok) {
        setReceipt(t("monitor.fan.rejected", { reason: reasonText(res.reason ?? "") }));
        return;
      }
      const displaced = res.displaced ?? [];
      const channelsTaken = displaced.reduce((n, row) => n + row.channels.length, 0);
      // 回执最后写：先把列表拉成服务侧的真值，再落这句话，避免「已经说保存好了，卡片还是旧的」。
      let note = t("monitor.fan.enabledNote");
      if (profile.enabled) {
        note = t("monitor.fan.disabledNote", { n: res.released ?? 0 });
      } else if (displaced.length > 0) {
        note = t(
          "monitor.fan.displacedNote",
          { n: channelsTaken, names: displaced.map((row) => row.name || row.id).join(" / ") },
        );
      }
      await load(false);
      setReceipt(note);
      void fanProfileRefreshTray().catch(() => {});
    } catch (e) {
      setReceipt(t("monitor.fan.rejected", { reason: String(e) }));
    } finally {
      setRowBusy("");
    }
  };

  const remove = async (profile: FanProfile) => {
    setRowBusy(profile.id);
    try {
      const res = await fanProfileDelete(profile.id);
      const note = res.ok
        ? t("monitor.fan.deleted", { n: res.released ?? 0 })
        : t("monitor.fan.rejected", { reason: reasonText(res.reason ?? "") });
      if (draft?.id === profile.id) setDraft(null);
      await load(false);
      setReceipt(note);
      void fanProfileRefreshTray().catch(() => {});
    } catch (e) {
      setReceipt(t("monitor.fan.rejected", { reason: String(e) }));
    } finally {
      setRowBusy("");
    }
  };

  const stopAll = async () => {
    setBusy(true);
    try {
      const res = await fanProfileClear();
      await load(false);
      setReceipt(
        res.ok
          ? t("monitor.fan.clearedNote", { n: res.released ?? 0 })
          : t("monitor.fan.rejected", { reason: reasonText(res.reason ?? "") }),
      );
      void fanProfileRefreshTray().catch(() => {});
    } catch (e) {
      setReceipt(t("monitor.fan.rejected", { reason: String(e) }));
    } finally {
      setBusy(false);
    }
  };

  const startNew = () => {
    const first = writableChannels[0]?.id ?? "";
    setDraft({
      id: `profile-${Date.now().toString(36)}`,
      name: t("monitor.fan.defaultStaticName"),
      kind: "static",
      targets: first ? [first] : [],
      percent: 50,
      source: sources[0]?.id ?? "",
      points: PRESET_POINTS.map(([a, b]) => [a, b] as [number, number]),
      hysteresisPercent: 3,
      startDelaySec: 5,
      enabled: false,
      editing: false,
    });
    setPending(null);
    setReceipt("");
  };

  const startEdit = (profile: FanProfile) => {
    setDraft({
      id: profile.id,
      name: profile.name || profile.id,
      kind: profile.type === "static" ? "static" : "curve",
      targets: [...profile.targets],
      percent: Math.round(profile.percent ?? 50),
      source: profile.source ?? sources[0]?.id ?? "",
      points: (profile.points?.length ? profile.points : PRESET_POINTS).map(
        ([a, b]) => [a, b] as [number, number],
      ),
      hysteresisPercent: profile.hysteresisPercent ?? 3,
      startDelaySec: profile.startDelaySec ?? 5,
      enabled: profile.enabled === true,
      editing: true,
    });
    setPending(null);
    setReceipt("");
  };

  const switchKind = (kind: "static" | "curve") => {
    if (!draft) return;
    const nextName = draft.editing
      ? draft.name
      : kind === "static"
        ? t("monitor.fan.defaultStaticName")
        : t("monitor.fan.defaultCurveName");
    setDraft({
      ...draft,
      kind,
      name: nextName,
      // 定速只管一路：切成定速时只留第一路。
      targets: kind === "static" ? draft.targets.slice(0, 1) : draft.targets,
      source: draft.source || sources[0]?.id || "",
    });
  };

  const save = async () => {
    if (!draft) return;
    if (draft.targets.length === 0) {
      setReceipt(t("monitor.fan.rejected", { reason: t("monitor.fan.reason.profile_missing_targets") }));
      return;
    }
    if (draft.kind === "curve" && !draft.source) {
      setReceipt(t("monitor.fan.rejected", { reason: t("monitor.fan.reason.curve_missing_source") }));
      return;
    }

    const profile: FanProfile =
      draft.kind === "static"
        ? {
            id: draft.id,
            name: draft.name.trim() || draft.id,
            type: "static",
            targets: draft.targets.slice(0, 1),
            enabled: draft.enabled,
            percent: draft.percent,
          }
        : {
            id: draft.id,
            name: draft.name.trim() || draft.id,
            type: "curve",
            targets: draft.targets,
            enabled: draft.enabled,
            source: draft.source,
            points: [...draft.points].sort((a, b) => a[0] - b[0]),
            hysteresisPercent: draft.hysteresisPercent,
            startDelaySec: draft.startDelaySec,
          };

    setBusy(true);
    try {
      const res = await fanProfileSave(profile);
      if (!res.ok) {
        setReceipt(t("monitor.fan.rejected", { reason: reasonText(res.reason ?? "") }));
        return;
      }
      setDraft(null);
      await load(false);
      setReceipt(draft.enabled ? t("monitor.fan.savedOn") : t("monitor.fan.savedOff"));
      void fanProfileRefreshTray().catch(() => {});
    } catch (e) {
      setReceipt(t("monitor.fan.rejected", { reason: String(e) }));
    } finally {
      setBusy(false);
    }
  };

  const saveAlias = async (id: string) => {
    const value = (aliasEdit?.value ?? "").trim();
    setRowBusy(id);
    try {
      const res = await fanSetAlias(id, value);
      const note = res.ok
        ? value
          ? t("monitor.fan.aliasSaved", { alias: value })
          : t("monitor.fan.aliasCleared")
        : t("monitor.fan.rejected", { reason: reasonText(res.reason ?? "") });
      setAliasEdit(null);
      await load(false);
      setReceipt(note);
      void fanProfileRefreshTray().catch(() => {});
    } catch (e) {
      setReceipt(t("monitor.fan.rejected", { reason: String(e) }));
    } finally {
      setRowBusy("");
    }
  };

  const install = async () => {
    setInstalling(true);
    setInstallNote("");
    try {
      const r = await fanServiceInstall();
      setInstallNote(
        r.ok
          ? t("monitor.fan.installDone")
          : t("monitor.fan.installFailed", { step: r.step ?? "", exit: r.exit ?? 0 }),
      );
      await load(false);
    } catch (e) {
      setInstallNote(t("monitor.fan.installFailed", { step: String(e), exit: 0 }));
    } finally {
      setInstalling(false);
    }
  };

  const businessOf = (profile: FanProfile) =>
    profile.type === "static"
      ? t("monitor.fan.profileStatic", { percent: Math.round(profile.percent ?? 0) })
      : t("monitor.fan.profileCurve", {
          points: profile.points?.length ?? 0,
          source: sources.find((s) => s.id === profile.source)?.name ?? profile.source ?? "",
        });

  // 状态按硬件分组：一台机器上主板 SuperIO 的几路与显卡自己的风扇不是一回事，
  // 混成一列长表格既看不出归属，也把 4K 宽屏的两侧留成空白。
  const channelGroups = useMemo(() => {
    const rank = (kind: string) => (kind === "Motherboard" ? 0 : kind.startsWith("Gpu") ? 1 : 2);
    const title = (list: FanChannel[]) => {
      const hardware = list[0]?.hardware ?? "";
      const tail = hardware.split(" / ").pop() ?? "";
      return tail || list[0]?.kind || "";
    };
    const map = new Map<string, FanChannel[]>();
    channels.forEach((ch) => {
      const key = ch.kind || "Other";
      const list = map.get(key);
      if (list) list.push(ch);
      else map.set(key, [ch]);
    });
    return Array.from(map.entries())
      .sort((a, b) => rank(a[0]) - rank(b[0]))
      .map(([kind, list]) => ({ kind, title: title(list), list }));
  }, [channels]);

  return (
    <div
      className="card"
      data-fan-card="1"
      data-fan-cards="1"
      data-fan-service={status ? (running ? "running" : status.state.toLowerCase()) : "unknown"}
      data-fan-profile-count={profiles.length}
      data-fan-profile-enabled={enabledCount}
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-2.5">
          <div className="tile tile-blue tile-sm">
            <Gauge className="h-4 w-4" />
          </div>
          <span className="text-callout font-medium text-primary">{t("monitor.fan.title")}</span>
          {status ? (
            <span
              className={`badge ${running ? "text-success" : "text-tertiary"}`}
              data-fan-badge={running ? "running" : status.state.toLowerCase()}
            >
              {running
                ? t("monitor.fan.serviceRunning")
                : status.installed
                  ? t("monitor.fan.serviceStopped")
                  : t("monitor.fan.serviceAbsent")}
            </span>
          ) : null}
          {fromCache && phase !== "ready" ? (
            // 这一屏是上次的读数，正在被真值替换；写操作此刻全部锁着。
            <span className="badge text-tertiary" data-fan-cache="1">
              {t("monitor.fan.refreshing")}
            </span>
          ) : null}
        </div>
        <div className="flex items-center gap-2">
          {status === null ? (
            // 还在探：这时的正确动作是等，不是叫人「安装控制服务」——服务明明在跑。
            // 等的这一两秒也得说清在等什么：先连服务，再读通道。
            <button type="button" className="btn btn-ghost btn-sm" disabled data-fan-pending="1">
              {t(phase === "data" ? "monitor.fan.readingData" : "monitor.fan.readingStatus")}
            </button>
          ) : running ? (
            <>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                disabled={locked}
                onClick={() => void load(true)}
                data-fan-probe="1"
              >
                {busy ? t("monitor.fan.reading") : t("monitor.fan.probe")}
              </button>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                disabled={locked}
                onClick={() => void load(false)}
                data-fan-refresh="1"
              >
                {t("monitor.fan.refresh")}
              </button>
            </>
          ) : (
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              disabled={installing}
              onClick={() => void install()}
              data-fan-install="1"
            >
              {installing ? t("monitor.fan.installing") : t("monitor.fan.install")}
            </button>
          )}
        </div>
      </div>

      {status === null ? (
        <div className="mt-3 rounded-lg bg-inset px-3 py-2 text-caption text-secondary" data-fan-hint="1">
          {t("monitor.fan.reading")}
        </div>
      ) : !running ? (
        <div className="mt-3 rounded-lg bg-inset px-3 py-2 text-caption text-secondary" data-fan-hint="1">
          {status?.installed ? t("monitor.fan.stoppedHint") : t("monitor.fan.installNote")}
          {installNote ? <div className="mt-1 text-tertiary">{installNote}</div> : null}
        </div>
      ) : channels.length === 0 ? (
        <div className="mt-3 text-footnote text-secondary" data-fan-empty="1">
          {busy ? t("monitor.fan.reading") : t("monitor.fan.noChannel")}
          {failed ? <div className="mt-1 text-caption text-warning">{failed}</div> : null}
        </div>
      ) : (
        <>
          {/* —— 状态：只读 —— */}
          <div className="mt-4" data-fan-section="state">
            <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
              <span className="text-caption font-medium text-primary">{t("monitor.fan.sectionState")}</span>
              <span className="text-caption text-tertiary">{t("monitor.fan.stateHint")}</span>
            </div>
            <div className="mt-2 space-y-2">
              {channelGroups.map((group) => (
                <div key={group.kind} data-fan-group={group.kind}>
                  <div className="text-caption text-tertiary">{group.title}</div>
                  <div className="mt-1 grid grid-cols-1 gap-1.5 xl:grid-cols-2 2xl:grid-cols-3">
              {group.list.map((ch) => {
                const edited = aliasEdit?.id === ch.id;
                const rowed = rowBusy === ch.id || locked;
                const control = controlOf(ch);
                return (
                  <div
                    key={ch.id}
                    className="rounded-lg bg-inset px-3 py-2"
                    data-fan-state-row={ch.id}
                    data-fan-held-by={ch.heldBy ?? "bios"}
                  >
                    <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                      <span
                        className="shrink-0 whitespace-nowrap text-footnote text-primary"
                        title={ch.hardware}
                      >
                        {displayName(ch)}
                      </span>
                      <button
                        type="button"
                        className="btn btn-ghost btn-xs shrink-0"
                        disabled={rowed}
                        onClick={() =>
                          setAliasEdit({ id: ch.id, value: ch.alias ?? "" })
                        }
                        data-fan-alias-edit={ch.id}
                      >
                        <Pencil className="mr-1 h-3 w-3" />
                        {t("monitor.fan.aliasEdit")}
                      </button>
                      <span className="text-caption text-tertiary" data-fan-rpm={ch.id}>
                        {ch.fanRpm != null && ch.fanRpm > 0
                          ? `${Math.round(ch.fanRpm)} RPM`
                          : t("monitor.fan.rpmStopped")}
                      </span>
                      <span
                        className={`ml-auto text-caption ${control.warn ? "text-warning" : "text-secondary"}`}
                        data-fan-control={ch.id}
                        data-fan-control-kind={ch.heldBy ? ch.heldBy.split(":")[0] : "bios"}
                        data-fan-control-warn={control.warn ? "1" : "0"}
                      >
                        {control.text}
                      </span>
                      {ch.writable === "no" ? (
                        <span className="badge shrink-0 text-tertiary" data-fan-readonly={ch.id}>
                          {t("monitor.fan.readOnlyChannel")}
                        </span>
                      ) : null}
                    </div>

                    {edited ? (
                      <div className="mt-1.5 flex flex-wrap items-center gap-2" data-fan-alias-form={ch.id}>
                        <input
                          className="input max-w-[16rem]"
                          value={aliasEdit?.value ?? ""}
                          placeholder={t("monitor.fan.aliasPlaceholder")}
                          onChange={(e) => setAliasEdit({ id: ch.id, value: e.target.value })}
                          data-fan-alias-input={ch.id}
                        />
                        <button
                          type="button"
                          className="btn btn-secondary btn-sm"
                          disabled={rowed}
                          onClick={() => void saveAlias(ch.id)}
                          data-fan-alias-save={ch.id}
                        >
                          {t("monitor.fan.aliasSave")}
                        </button>
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm"
                          disabled={rowed}
                          onClick={() => setAliasEdit(null)}
                          data-fan-alias-cancel={ch.id}
                        >
                          {t("monitor.fan.aliasCancel")}
                        </button>
                      </div>
                    ) : null}
                  </div>
                );
              })}
                  </div>
                </div>
              ))}
            </div>
          </div>

          {/* —— 控制：方案 —— */}
          <div className="mt-4" data-fan-section="control">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-caption font-medium text-primary">
                {t("monitor.fan.sectionControl")}
                <span className="ml-2 font-normal text-tertiary" data-fan-count="1">
                  {t("monitor.fan.count", { n: profiles.length, active: enabledCount })}
                </span>
              </span>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  disabled={busy || draft !== null}
                  onClick={startNew}
                  data-fan-new-profile="1"
                >
                  <Plus className="mr-1 h-3.5 w-3.5" />
                  {t("monitor.fan.newProfile")}
                </button>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  disabled={busy || enabledCount === 0}
                  onClick={() => void stopAll()}
                  data-fan-stop-all="1"
                >
                  {t("monitor.fan.stopAll")}
                </button>
              </div>
            </div>

            {profiles.length === 0 && !draft ? (
              <div className="mt-2 text-footnote text-secondary" data-fan-profiles-empty="1">
                {t("monitor.fan.empty")}
              </div>
            ) : null}

            {profiles.length > 0 ? (
              <div className="mt-2 grid grid-cols-1 gap-2 sm:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-4 min-[2000px]:grid-cols-5">
                {profiles.map((profile) => {
                  const rowed = rowBusy === profile.id || locked;
                  const takenOwner = takenOwnerOf(profile);
                  return (
                    <div
                      key={profile.id}
                      className={`flex flex-col rounded-lg border border-border bg-surface p-3 ${profile.enabled ? "" : "opacity-90"}`}
                      data-fan-profile={profile.id}
                      data-fan-profile-enabled={profile.enabled ? "1" : "0"}
                      data-fan-profile-kind={profile.type}
                    >
                      <div className="flex items-start gap-2">
                        <div className="min-w-0 flex-1">
                          <div
                            className="truncate text-footnote text-primary"
                            title={profile.name || profile.id}
                          >
                            {profile.name || profile.id}
                          </div>
                          <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1">
                            {profile.enabled ? (
                              <span className="badge shrink-0 text-success" data-fan-profile-state="on">
                                {t("monitor.fan.on")}
                              </span>
                            ) : takenOwner ? (
                              // 接管这件事只说一遍：徽标本身就是「已停用（被「X」接管）」。
                              <span
                                className="badge shrink-0 text-warning"
                                data-fan-profile-state="off"
                                data-fan-profile-taken={profile.id}
                              >
                                {t("monitor.fan.displacedBy", { owner: takenOwner })}
                              </span>
                            ) : (
                              <span className="badge shrink-0 text-tertiary" data-fan-profile-state="off">
                                {t("monitor.fan.off")}
                              </span>
                            )}
                            <span
                              className="min-w-0 text-caption text-tertiary"
                              data-fan-profile-summary={profile.id}
                            >
                              {businessOf(profile)}
                            </span>
                          </div>
                        </div>
                        {/* 磁贴正常态只读：要改就点这支铅笔，磁贴上不摆可拖的控件。 */}
                        <button
                          type="button"
                          className="btn btn-ghost btn-xs shrink-0"
                          disabled={rowed}
                          onClick={() => startEdit(profile)}
                          aria-label={t("monitor.fan.edit")}
                          title={t("monitor.fan.edit")}
                          data-fan-profile-edit={profile.id}
                        >
                          <Pencil className="h-3.5 w-3.5" />
                        </button>
                      </div>

                      {/* 预览撑满磁贴剩余高度：同排有曲线卡（更高）时，定速轨道落在中间而不是顶上去留一片空。 */}
                      <div className="flex flex-1 flex-col justify-center">
                        {profile.type === "curve" ? (
                          <CurvePreview
                            points={profile.points ?? []}
                            compact
                            live={profile.enabled ? liveOf(profile.id) : null}
                          />
                        ) : (
                          <TrackPreview percent={profile.percent ?? 0} />
                        )}
                      </div>

                      <div
                        className="mt-2 text-caption text-tertiary"
                        data-fan-profile-targets={profile.id}
                      >
                        {t("monitor.fan.profileTargets", {
                          n: profile.targets.length,
                          channels: profile.targets.map(nameOfChannel).join(" / "),
                        })}
                      </div>

                      <div className="mt-auto flex items-center justify-between gap-2 pt-2">
                        <Switch
                          checked={profile.enabled === true}
                          disabled={rowed}
                          onChange={() => void toggle(profile)}
                          label={t(profile.enabled ? "monitor.fan.toggleOff" : "monitor.fan.toggleOn")}
                        />
                        <button
                          type="button"
                          className="btn btn-ghost btn-xs"
                          disabled={rowed}
                          onClick={() => void remove(profile)}
                          aria-label={t("monitor.fan.delete")}
                          title={t("monitor.fan.delete")}
                          data-fan-profile-delete={profile.id}
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            ) : null}

            {pending ? (
              <div
                className="mt-2 rounded-lg border border-border px-3 py-2"
                data-fan-conflict="1"
              >
                <div className="text-caption text-warning">
                  {t("monitor.fan.conflictTitle", {
                    name: pending.profile.name || pending.profile.id,
                    channels: uniqueChannels(pending.rows).map(nameOfChannel).join(" / "),
                  })}
                </div>
                <div className="mt-1 space-y-0.5">
                  {uniqueChannels(pending.rows).map((channel) => (
                    <div key={channel} className="text-caption text-secondary" data-fan-conflict-line={channel}>
                      {t("monitor.fan.conflictLine", {
                        channel: nameOfChannel(channel),
                        owner: pending.rows.find((row) => row.channel === channel)?.owner ?? "",
                      })}
                    </div>
                  ))}
                </div>
                <div className="mt-2 flex items-center gap-2">
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    onClick={() => void toggle(pending.profile, true)}
                    data-fan-conflict-confirm="1"
                  >
                    {t("monitor.fan.conflictConfirm")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => setPending(null)}
                    data-fan-conflict-cancel="1"
                  >
                    {t("monitor.fan.conflictCancel")}
                  </button>
                </div>
              </div>
            ) : null}

            {draft ? (
              <div className="mt-2 rounded-lg border border-border px-3 py-3" data-fan-form="1">
                <div className="text-caption font-medium text-primary">
                  {draft.editing ? t("monitor.fan.formEdit") : t("monitor.fan.formCreate")}
                </div>

                {/* 1 方案名称 */}
                <label className="mt-2 flex flex-col gap-1">
                  <span className="text-caption text-tertiary">{t("monitor.fan.stepName")}</span>
                  <input
                    className="input max-w-[20rem]"
                    value={draft.name}
                    onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                    data-fan-field="name"
                  />
                </label>

                {/* 2 选择通道 */}
                <div className="mt-3">
                  <div className="flex flex-wrap items-baseline gap-x-2">
                    <span className="text-caption text-tertiary">{t("monitor.fan.stepChannels")}</span>
                    <span className="text-caption text-tertiary">
                      {draft.kind === "static"
                        ? t("monitor.fan.stepChannelsStatic")
                        : t("monitor.fan.stepChannelsCurve")}
                    </span>
                  </div>
                  <div className="mt-1 flex flex-wrap gap-x-4 gap-y-1">
                    {writableChannels.length === 0 ? (
                      <span className="text-caption text-warning">{t("monitor.fan.noTarget")}</span>
                    ) : (
                      writableChannels.map((ch) => {
                        const owner = profiles.find(
                          (p) => p.enabled && p.id !== draft.id && p.targets.includes(ch.id),
                        );
                        return (
                          <label
                            key={ch.id}
                            className="flex items-center gap-1.5 text-caption text-secondary"
                          >
                            <input
                              type={draft.kind === "static" ? "radio" : "checkbox"}
                              name="fan-profile-target"
                              checked={draft.targets.includes(ch.id)}
                              onChange={(e) => {
                                const next =
                                  draft.kind === "static"
                                    ? [ch.id]
                                    : e.target.checked
                                      ? [...draft.targets, ch.id]
                                      : draft.targets.filter((x) => x !== ch.id);
                                setDraft({ ...draft, targets: next });
                              }}
                              data-fan-field-target={ch.id}
                            />
                            {displayName(ch)}
                            {owner ? (
                              <span className="text-tertiary" data-fan-field-owner={ch.id}>
                                {t("monitor.fan.takeoverHint", { owner: owner.name || owner.id })}
                              </span>
                            ) : null}
                          </label>
                        );
                      })
                    )}
                  </div>
                </div>

                {/* 3 控制方式（单选框） */}
                <div className="mt-3">
                  <span className="text-caption text-tertiary">{t("monitor.fan.stepKind")}</span>
                  <div className="mt-1 flex flex-wrap items-center gap-x-4 gap-y-1">
                    <label className="flex items-center gap-1.5 text-caption text-secondary">
                      <input
                        type="radio"
                        name="fan-profile-kind"
                        checked={draft.kind === "static"}
                        onChange={() => switchKind("static")}
                        data-fan-field-kind="static"
                      />
                      {t("monitor.fan.kindStatic")}
                    </label>
                    <label className="flex items-center gap-1.5 text-caption text-secondary">
                      <input
                        type="radio"
                        name="fan-profile-kind"
                        checked={draft.kind === "curve"}
                        onChange={() => switchKind("curve")}
                        data-fan-field-kind="curve"
                      />
                      {t("monitor.fan.kindCurve")}
                    </label>
                  </div>
                </div>

                {draft.kind === "static" ? (
                  <div className="mt-2 flex flex-wrap items-center gap-2" data-fan-static="1">
                    <span className="text-caption text-tertiary">{t("monitor.fan.staticPercent")}</span>
                    <input
                      type="range"
                      min={0}
                      max={100}
                      step={1}
                      value={draft.percent}
                      onChange={(e) => setDraft({ ...draft, percent: Number(e.target.value) })}
                      className="w-40 md:w-56"
                      aria-label={t("monitor.fan.staticPercent")}
                      data-fan-field-percent="1"
                    />
                    <span className="w-10 text-right text-caption text-primary tabular-nums">
                      {draft.percent}%
                    </span>
                  </div>
                ) : (
                  <div className="mt-2" data-fan-curve="1">
                    <div className="flex flex-col gap-1">
                      <span className="text-caption text-tertiary">{t("monitor.fan.fieldSource")}</span>
                      <button
                        type="button"
                        className="input flex max-w-[20rem] items-center justify-between gap-2 text-left"
                        onClick={() => {
                          setSourceOpen((open) => !open);
                          setSourceQuery("");
                        }}
                        data-fan-source-btn={draft.source}
                        data-fan-source-open={sourceOpen ? "1" : "0"}
                      >
                        <span className="min-w-0 truncate">
                          {(() => {
                            const hit = sources.find((s) => s.id === draft.source);
                            return hit ? `${hit.name} · ${Math.round(hit.value)}°C` : draft.source;
                          })()}
                        </span>
                        <ChevronDown className="h-3.5 w-3.5 shrink-0 text-tertiary" />
                      </button>
                      {sourceOpen ? (
                        <div
                          className="mt-1 max-h-64 w-full max-w-[20rem] overflow-y-auto rounded-lg bg-inset p-1"
                          data-fan-source-panel="1"
                        >
                          <div className="relative mb-1">
                            <Search className="pointer-events-none absolute left-2 top-1/2 h-3 w-3 -translate-y-1/2 text-tertiary" />
                            <input
                              className="input h-7 pl-6 text-caption"
                              autoFocus
                              value={sourceQuery}
                              placeholder={t("monitor.fan.sourceSearch")}
                              onChange={(e) => setSourceQuery(e.target.value)}
                              onKeyDown={(e) => {
                                if (e.key === "Enter" && sourceBuckets.matched[0]) {
                                  e.preventDefault();
                                  pickSource(sourceBuckets.matched[0].id);
                                }
                                if (e.key === "Escape") {
                                  setSourceOpen(false);
                                  setSourceQuery("");
                                }
                              }}
                              data-fan-source-search="1"
                            />
                          </div>
                          {sourceBuckets.groups.length === 0 ? (
                            <div className="px-2 py-2 text-caption text-tertiary">
                              {t("monitor.fan.sourceEmpty")}
                            </div>
                          ) : (
                            sourceBuckets.groups.map((group) => (
                              <div key={group.key} data-fan-source-group={group.key}>
                                <div className="px-2 py-1 text-caption text-tertiary">{group.label}</div>
                                {group.items.map((s) => (
                                  <button
                                    key={s.id}
                                    type="button"
                                    className={`flex w-full items-center justify-between gap-2 rounded-md px-2 py-1 text-left text-caption hover:bg-hover ${
                                      s.id === draft.source ? "text-accent" : "text-primary"
                                    }`}
                                    onClick={() => pickSource(s.id)}
                                    data-fan-source-option={s.id}
                                  >
                                    <span className="min-w-0 truncate">{s.name}</span>
                                    <span className="shrink-0 tabular-nums text-tertiary">
                                      {Math.round(s.value)}°C
                                    </span>
                                  </button>
                                ))}
                              </div>
                            ))
                          )}
                        </div>
                      ) : null}
                    </div>

                    <div className="mt-2 flex items-center justify-between">
                      <span className="text-caption text-tertiary">{t("monitor.fan.fieldPoints")}</span>
                      <button
                        type="button"
                        className="btn btn-ghost btn-sm"
                        onClick={() =>
                          setDraft({
                            ...draft,
                            points: [
                              ...draft.points,
                              [
                                Math.min(95, (draft.points[draft.points.length - 1]?.[0] ?? 60) + 5),
                                100,
                              ] as [number, number],
                            ],
                          })
                        }
                        data-fan-addpoint="1"
                      >
                        {t("monitor.fan.addPoint")}
                      </button>
                    </div>
                    <div className="mt-1 space-y-1">
                      {draft.points.map((point, index) => (
                        <div key={index} className="flex items-center gap-2" data-fan-point={index}>
                          <input
                            type="number"
                            className="input w-20"
                            value={point[0]}
                            onChange={(e) => {
                              const next = [...draft.points];
                              next[index] = [Number(e.target.value), point[1]];
                              setDraft({ ...draft, points: next });
                            }}
                            aria-label={t("monitor.fan.pointTemp")}
                          />
                          <span className="text-caption text-tertiary">°C →</span>
                          <input
                            type="number"
                            className="input w-20"
                            value={point[1]}
                            onChange={(e) => {
                              const next = [...draft.points];
                              next[index] = [point[0], Number(e.target.value)];
                              setDraft({ ...draft, points: next });
                            }}
                            aria-label={t("monitor.fan.pointPercent")}
                          />
                          <span className="text-caption text-tertiary">%</span>
                          <button
                            type="button"
                            className="btn btn-ghost btn-sm"
                            disabled={draft.points.length <= 2}
                            onClick={() =>
                              setDraft({ ...draft, points: draft.points.filter((_, i) => i !== index) })
                            }
                            data-fan-removepoint={index}
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </button>
                        </div>
                      ))}
                    </div>
                    <CurvePreview points={draft.points} />

                    <div className="mt-2 grid gap-2 md:grid-cols-2">
                      <label className="flex flex-col gap-1">
                        <span className="text-caption text-tertiary">{t("monitor.fan.fieldHysteresis")}</span>
                        <input
                          type="number"
                          min={0}
                          max={20}
                          className="input"
                          value={draft.hysteresisPercent}
                          onChange={(e) => setDraft({ ...draft, hysteresisPercent: Number(e.target.value) })}
                          data-fan-field="hysteresis"
                        />
                      </label>
                      <label className="flex flex-col gap-1">
                        <span className="text-caption text-tertiary">{t("monitor.fan.fieldDelay")}</span>
                        <input
                          type="number"
                          min={0}
                          max={120}
                          className="input"
                          value={draft.startDelaySec}
                          onChange={(e) => setDraft({ ...draft, startDelaySec: Number(e.target.value) })}
                          data-fan-field="delay"
                        />
                      </label>
                    </div>
                  </div>
                )}

                <div className="mt-3 flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    disabled={locked}
                    onClick={() => void save()}
                    data-fan-save="1"
                  >
                    {busy ? t("monitor.fan.saving") : t("monitor.fan.save")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    disabled={locked}
                    onClick={() => setDraft(null)}
                    data-fan-cancel="1"
                  >
                    {t("monitor.fan.cancel")}
                  </button>
                </div>
              </div>
            ) : null}
          </div>
        </>
      )}

      {receipt ? (
        <div className="mt-2 text-caption text-secondary" data-fan-receipt="1">
          {receipt}
        </div>
      ) : null}

      {failed && channels.length > 0 ? (
        <div className="mt-2 text-caption text-warning" data-fan-failed="1">
          {reasonText(failed)}
        </div>
      ) : null}

      {state?.path && running ? (
        <div className="mt-2 text-caption text-tertiary" data-fan-store="1">
          {t("monitor.fan.store", { path: state.path })}
        </div>
      ) : null}

      <div className="mt-3 flex items-start gap-2 rounded-lg bg-inset px-3 py-2" data-fan-guard="1">
        <ShieldCheck className="mt-0.5 h-3.5 w-3.5 shrink-0 text-success" />
        <span className="min-w-0 flex-1 text-caption text-tertiary">{t("monitor.fan.guardNoteShort")}</span>
      </div>
    </div>
  );
}

/** 通道显示名：有别名就「别名（Fan #1）」，没有就是原名。原文永远保留兜底。 */
function displayName(ch: FanChannel): string {
  if (!ch.alias) return ch.name;
  return `${ch.alias}（${ch.name}）`;
}

/** 冲突行按通道去重，保持出现顺序。 */
function uniqueChannels(rows: { channel: string }[]): string[] {
  const seen: string[] = [];
  rows.forEach((row) => {
    if (!seen.includes(row.channel)) seen.push(row.channel);
  });
  return seen;
}

/** 定速预览：一条水平轨道 + 刻度 + 当前值，只读。磁贴上不摆可拖的滑块，改值一律走编辑。 */
function TrackPreview({ percent }: { percent: number }) {
  const raw = Number.isFinite(percent) ? percent : 0;
  const clamped = Math.max(0, Math.min(100, Math.round(raw)));

  return (
    <div className="mt-2" data-fan-track-preview="1" aria-label={`fan track ${clamped}%`}>
      <div className="relative h-1.5 w-full rounded-full bg-inset">
        <div
          className="absolute inset-y-0 left-0 rounded-full bg-accent"
          style={{ width: `${clamped}%` }}
        />
        <div
          className="absolute top-1/2 h-3 w-3 -translate-y-1/2 rounded-full border-2 border-accent bg-inset"
          style={{ left: `calc(${clamped}% - 0.375rem)` }}
        />
      </div>
      {/* 有刻度的轨道才看得出「45%」在全程里偏哪边。 */}
      <div className="mt-1 flex items-center justify-between text-caption text-tertiary">
        <span>0%</span>
        <span className="text-primary">{clamped}%</span>
        <span>100%</span>
      </div>
    </div>
  );
}

/**
 * 曲线预览：带温度轴（30–100 °C）与占比轴（0–100 %），按卡片宽度等比铺满。
 *
 * 以前只画一根没有任何刻度的折线：看不出「多少度转多少」，也看不出这张图本该占满整张卡片——
 * viewBox 比例和固定高度打架，实际只画在中间一小块。现在比例固定、宽度铺满、点值直接标在点上。
 */
function CurvePreview({
  points,
  compact,
  live,
}: {
  points: [number, number][];
  compact?: boolean;
  /** 服务这一轮 tick 算出来的工作点（温度 + 占空比）。停用的方案不给，图上就没有光点。 */
  live?: { temp: number; percent: number } | null;
}) {
  const sorted = [...points].sort((a, b) => a[0] - b[0]);
  const W = 320;
  const H = compact ? 142 : 196;
  const padL = 30;
  const padR = 10;
  const padT = 16;
  const padB = 20;
  const plotW = W - padL - padR;
  const plotH = H - padT - padB;
  const clampTemp = (v: number) => Math.min(100, Math.max(30, v));
  const clampPct = (v: number) => Math.min(100, Math.max(0, v));
  const x = (temp: number) => padL + ((clampTemp(temp) - 30) / 70) * plotW;
  const y = (percent: number) => padT + (1 - clampPct(percent) / 100) * plotH;
  const line = sorted
    .map(([temp, percent]) => `${x(temp).toFixed(1)},${y(percent).toFixed(1)}`)
    .join(" ");
  const xTicks = [30, 50, 70, 90, 100];
  const yTicks = [0, 50, 100];

  return (
    <svg
      viewBox={`0 0 ${W} ${H}`}
      className="mt-2 w-full"
      role="img"
      data-fan-curve-preview="1"
      aria-label="curve preview"
    >
      <rect x={padL} y={padT} width={plotW} height={plotH} rx="4" className="fill-inset" />

      {yTicks.map((v) => (
        <g key={`y${v}`}>
          <line
            x1={padL}
            x2={padL + plotW}
            y1={y(v)}
            y2={y(v)}
            stroke="currentColor"
            strokeWidth="0.6"
            strokeDasharray="2 3"
            className="text-accent-line"
            opacity="0.5"
          />
          <text
            x={padL - 3}
            y={y(v) + 3}
            textAnchor="end"
            fontSize="8"
            fill="currentColor"
            className="text-tertiary"
          >
            {v}%
          </text>
        </g>
      ))}

      {xTicks.map((v) => (
        <g key={`x${v}`}>
          <line
            x1={x(v)}
            x2={x(v)}
            y1={padT}
            y2={padT + plotH}
            stroke="currentColor"
            strokeWidth="0.6"
            strokeDasharray="2 3"
            className="text-accent-line"
            opacity="0.3"
          />
          <text
            x={x(v)}
            y={padT + plotH + 11}
            textAnchor="middle"
            fontSize="8"
            fill="currentColor"
            className="text-tertiary"
          >
            {/* 单位只写在最右一档，省掉与末档重叠的独立 °C 标注。 */}
            {v === 100 ? `${v}°C` : `${v}°`}
          </text>
        </g>
      ))}

      <polyline
        points={line}
        fill="none"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinejoin="round"
        className="text-accent"
      />
      {sorted.map(([temp, percent], index) => (
        <g key={index}>
          <circle cx={x(temp)} cy={y(percent)} r="2.4" className="fill-accent" />
          <text
            x={x(temp)}
            y={y(percent) - 6}
            textAnchor="middle"
            fontSize="8"
            fill="currentColor"
            className="text-secondary"
          >
            {Math.round(clampPct(percent))}%
          </text>
        </g>
      ))}

      {/*
        当前工作点：温度在横轴、占空比在纵轴，光点就是「这条曲线此刻落在哪」。
        位置由服务 2s 一次的 tick 推过来，走 CSS transition 滑过去，别让它一格一格跳。
        读数胶囊绕到点所在象限的对角，尽量不压住折线本身。
      */}
      {live
        ? (() => {
            const lt = clampTemp(live.temp);
            const lp = clampPct(live.percent);
            const px = x(lt);
            const py = y(lp);
            const boxW = 60;
            const boxH = 13;
            const onRight = px > padL + plotW * 0.55;
            const onLow = py > padT + plotH * 0.5;
            const boxX = onRight ? padL + 3 : padL + plotW - 3 - boxW;
            const boxY = onLow ? padT + 3 : padT + plotH - 3 - boxH;
            return (
              <g data-fan-curve-live="1">
                <line
                  x1={px}
                  x2={px}
                  y1={py}
                  y2={padT + plotH}
                  stroke="currentColor"
                  strokeWidth="0.8"
                  strokeDasharray="2 3"
                  className="text-accent"
                  opacity="0.45"
                />
                <g
                  className="fan-live-move"
                  style={{ transform: `translate(${px.toFixed(1)}px, ${py.toFixed(1)}px)` }}
                >
                  <circle r="7" className="fill-accent fan-live-ping" opacity="0.3" />
                  <circle r="4" className="fill-accent stroke-surface" strokeWidth="1.4" />
                </g>
                <g data-fan-curve-live-label="1">
                  {/* 底板要真能盖住网格：跟图底同色等于没画，白底 + 一道淡边才看得出这是一块读数。 */}
                  <rect
                    x={boxX}
                    y={boxY}
                    width={boxW}
                    height={boxH}
                    rx="3"
                    className="fill-surface stroke-accent-line"
                    strokeWidth="0.8"
                  />
                  <text
                    x={boxX + boxW / 2}
                    y={boxY + boxH / 2 + 2.6}
                    textAnchor="middle"
                    fontSize="7.5"
                    fill="currentColor"
                    className="text-primary"
                  >
                    {`${Math.round(lt)}°C · ${Math.round(lp)}%`}
                  </text>
                </g>
              </g>
            );
          })()
        : null}
    </svg>
  );
}
