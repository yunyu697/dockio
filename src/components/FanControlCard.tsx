import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Gauge, Pencil, Plus, ShieldCheck, Trash2 } from "lucide-react";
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
  type FanProfileState,
  type FanServiceStatus,
} from "@/bridge/tauri";
import { seedWarm, takeWarm } from "@/lib/monitorWarm";
import { friendlySourceName } from "@/lib/fanSources";
import { FanProfileDialog, type FanDraft } from "@/components/FanProfileDialog";
import { CurvePreview, TrackPreview } from "@/components/FanCharts";

/**
 * 风扇控制卡（批 AA，收成一张卡）。
 *
 * 口径（用户定稿的模型）：
 * · 一张卡两段：**状态**只读（别名 + 实时转速 + 控制方式），**控制**里放「方案」；
 * · 定速与曲线都是「方案」，不在入口处分流——只给「+ 新建方案」，方式在表单里单选；
 * · 一路通道同时只归一个启用方案，启用即抢占（弹确认条，被抢的方案落成「被 X 接管」）；
 * · 没有任何方案启用 = BIOS 控制，方案默认保存成停用，开关才真写风扇；
 * · 方案存服务侧档案（`%ProgramData%\Dockio\fan-profiles.json`），关窗、锁屏照走。
 * · 表单收进弹窗（`FanProfileDialog`）：填字段的地方和看曲线的地方不该是同一列。
 */
type Draft = FanDraft;

const PRESET_POINTS: [number, number][] = [
  [40, 30],
  [55, 40],
  [70, 65],
  [85, 100],
];

/** 磁贴档宽与间距（批 AM / BN）：列数由「方案数」决定时的三个常量，读宽也用它反推能放几档。 */
const TILE_MIN_W = 340;
/**
 * 单张磁贴的宽度上限（批 BN：720 → 900）。
 *
 * 720 当初是按「1319 窗口、两条方案」定的，那时两张卡刚好铺满。到 4K 200% 全宽（CSS 3623）
 * 同两条方案只剩 1448，右边空 2175，控制区看起来像整块漏了。上限提到 900 后同一窗口是
 * 1808，缺口收窄三分之二；同时方案数 ≥ 4 时本行均分宽自己就落回 900 以下（4 条 899、
 * 5 条 718），整行仍是铺满的，不会因为抬上限把多方案行撑出容器。
 */
const TILE_MAX_W = 900;
const TILE_GAP = 8;

/**
 * 首屏快照：上次读到的真值。只用来「先画出来、再刷新」，不参与任何判断。
 *
 * 为什么要它：状态探测已经是毫秒级（管道探活），可通道 8 路 + 31 个温度源还得走一次管道
 * 往返；冷启动那一两秒整张卡空着，看上去像坏了。用上次读数占位，真值回来就覆盖。
 * 缓存态一律禁止写操作——旧读数不能当现况去点开关。
 */
const CACHE_KEY = "dockio.fan.snapshot.v1";
const CACHE_MAX_AGE_MS = 24 * 3600 * 1000;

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
  /** 弹窗底部那行红字：只装「这次保存为什么没成」，跟页面回执分开。 */
  const [draftError, setDraftError] = useState("");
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
   * 转速三态：读到 N RPM / 停转 / 无转速回报。
   *
   * 少一态就会替硬件说假话：GPU Fan 以前的配对规则只看名字尾号，显卡那路
   * 「GPU Fan」没有尾号，配不到转速传感器 → 界面把「没回报」显示成「停转」。
   * 没转和没报是两件事，用户据此判断显卡风扇坏没坏会直接判断错。
   */
  const rpmTextOf = (ch: FanChannel): string => {
    if (typeof ch.fanRpm === "number" && ch.fanRpm > 0) {
      return `${Math.round(ch.fanRpm)} RPM`;
    }
    if (ch.fanRpmKnown === false || (ch.fanSensorCount === 0 && ch.fanRpm == null)) {
      return t("monitor.fan.rpmNoSensor");
    }
    if (typeof ch.fanRpm === "number") return t("monitor.fan.rpmStopped");
    return t("monitor.fan.rpmDash");
  };

  /**
   * 一张卡的三笔账：这一轮写进去的目标、硬件回读的占空比、扇叶实测转速。
   *
   * 三列各认自己的源（tick.written 与 channels），谁也不推算谁：目标 22% 而回读 15%
   * 就是硬件没吃满，两列并排摆着才看得见；把回读取整成目标等于把问题抹掉。
   * 多路方案取 min–max，明细进 title，卡面上只留一段范围。
   */
  const factsOf = (profile: FanProfile) => {
    const spanOf = (values: number[]) => {
      const list = values.filter((v) => Number.isFinite(v));
      if (list.length === 0) return null;
      return { min: Math.min(...list), max: Math.max(...list) };
    };
    const empty = {
      written: null as { min: number; max: number } | null,
      readback: null as { min: number; max: number } | null,
      rpm: null as { min: number; max: number } | null,
      detail: "",
    };
    if (!profile.enabled) return empty;

    const written = (tickOf(profile.id)?.written ?? []).filter((row) =>
      profile.targets.includes(row.channel),
    );
    const writtenSpan = spanOf(
      written
        .map((row) => row.target)
        .filter((v): v is number => typeof v === "number")
        .map((v) => Math.round(v)),
    );
    const readSpan = spanOf(
      written
        .map((row) => row.readback)
        .filter((v): v is number => typeof v === "number")
        .map((v) => Math.round(v)),
    );
    const rpmSpan = spanOf(
      profile.targets
        .map((id) => channels.find((c) => c.id === id)?.fanRpm)
        .filter((v): v is number => typeof v === "number")
        .map((v) => Math.round(v)),
    );
    const detail = profile.targets
      .map((id) => {
        const ch = channels.find((c) => c.id === id);
        if (!ch) return null;
        const rpm = typeof ch.fanRpm === "number" ? `${Math.round(ch.fanRpm)} RPM` : rpmTextOf(ch);
        return `${nameOfChannel(id)} ${rpm}`;
      })
      .filter((line): line is string => line !== null)
      .join(" · ");

    return { written: writtenSpan, readback: readSpan, rpm: rpmSpan, detail };
  };

  const pctText = (span: { min: number; max: number } | null) => {
    if (!span) return t("monitor.fan.rpmDash");
    return span.min === span.max ? `${span.min}%` : `${span.min}–${span.max}%`;
  };

  const rpmText = (span: { min: number; max: number } | null) => {
    if (!span) return t("monitor.fan.rpmDash");
    // 卡面只给结论：最快那一路。多路方案的 min–max 会被读成「有一路停着」——
    // 实测 fc-cpu 四路里 Fan #6 没接（真读数 0），卡面成「0–673 RPM」，
    // 一眼看去像故障。0 与未回报的路仍在状态区通道行与下面的 title 明细里，不隐瞒。
    return `${span.max} RPM`;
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
      stepPercent: 8,
      startPercent: 0,
      stopPercent: 0,
      enabled: false,
      editing: false,
    });
    setPending(null);
    setDraftError("");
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
        // 档案里是浮点（FanControl 搬过来的点是 99.661503 这种），进表单就取整，别把长小数摆到用户眼前。
        ([a, b]) => [Math.round(a), Math.round(b)] as [number, number],
      ),
      hysteresisPercent: profile.hysteresisPercent ?? 3,
      startDelaySec: profile.startDelaySec ?? 5,
      stepPercent: profile.stepPercent ?? 8,
      startPercent: profile.startPercent ?? 0,
      stopPercent: profile.stopPercent ?? 0,
      enabled: profile.enabled === true,
      editing: true,
    });
    setPending(null);
    setDraftError("");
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
      setDraftError(t("monitor.fan.rejected", { reason: t("monitor.fan.reason.profile_missing_targets") }));
      return;
    }
    if (draft.kind === "curve" && !draft.source) {
      setDraftError(t("monitor.fan.rejected", { reason: t("monitor.fan.reason.curve_missing_source") }));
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
            points: [...draft.points]
              .map(([a, b]) => [Math.round(a), Math.round(b)] as [number, number])
              .sort((a, b) => a[0] - b[0]),
            hysteresisPercent: draft.hysteresisPercent,
            startDelaySec: draft.startDelaySec,
            stepPercent: draft.stepPercent,
            startPercent: draft.startPercent,
            stopPercent: draft.stopPercent,
          };

    setBusy(true);
    setDraftError("");
    try {
      const res = await fanProfileSave(profile);
      if (!res.ok) {
        setDraftError(t("monitor.fan.rejected", { reason: reasonText(res.reason ?? "") }));
        return;
      }
      setDraft(null);
      await load(false);
      setReceipt(draft.enabled ? t("monitor.fan.savedOn") : t("monitor.fan.savedOff"));
      void fanProfileRefreshTray().catch(() => {});
    } catch (e) {
      setDraftError(t("monitor.fan.rejected", { reason: String(e) }));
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
          source: profile.source
            ? friendlySourceName(sources.find((s) => s.id === profile.source) ?? { id: profile.source }, t)
            : "",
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

  /**
   * 磁贴列数跟方案数走（批 AM）。
   *
   * 为什么不用 CSS `auto-fill` 定列数：auto-fill 按「容器能放几档」铺，方案比档位少时右边
   * 必定空出整档；而靠「补一张占位卡」去填，要先算补几张——3 档补 1、4 档补 2、5 档补 3，
   * 只剩 1 条方案时要补 4 张，缺口没消掉，只是把缺口画成了占位块，还和「+ 新建方案」按钮重复。
   *
   * 口径：`cols = min(方案数, 容器能放的档位, 5)`；每档上限取 `min(900, 本行均分宽)`，下限 340。
   * 于是「方案数够多时整行铺满、方案数少时卡也不缩成一角」：
   *   1319 宽 · 2 条 → 2 列各 573（均分宽小于上限，铺满）
   *   1319 宽 · 7 条 → 3 列 434，排 3+3+1
   *   3800 宽 · 2 条 → 2 列各 900（夹在上限，右侧留白；不把两张卡拉成 1800 的长条）
   *   3800 宽 · 4 条 → 4 列各 899（铺满）
   *   3800 宽 · 5 条 → 5 列各 718（铺满）
   * 缺口只在「方案数少到均分宽超过上限」时出现，占位卡解决不了它。
   */
  const tileGridRef = useRef<HTMLDivElement | null>(null);
  const [tileW, setTileW] = useState(0);
  useEffect(() => {
    const el = tileGridRef.current;
    if (!el) return;
    const read = () => {
      const next = el.clientWidth;
      setTileW((prev) => (prev === next ? prev : next));
    };
    read();
    const ro = new ResizeObserver(read);
    ro.observe(el);
    return () => ro.disconnect();
  }, [profiles.length]);

  const tileGrid = useMemo(() => {
    const n = profiles.length;
    if (n === 0 || tileW === 0) return { cols: 0, style: undefined };
    const room = Math.max(1, Math.floor((tileW + TILE_GAP) / (TILE_MIN_W + TILE_GAP)));
    const cols = Math.min(n, room, 5);
    const span = Math.floor((tileW - TILE_GAP * (cols - 1)) / cols);
    const maxW = Math.max(TILE_MIN_W, Math.min(TILE_MAX_W, span));
    return {
      cols,
      style: { gridTemplateColumns: `repeat(${cols}, minmax(0, ${maxW}px))` },
    };
  }, [profiles.length, tileW]);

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
                        {rpmTextOf(ch)}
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
              // 列数由方案数算（见上方 tileStyle）：`min(方案数, 能放的档位, 5)`。
              // 5.4.0 是 auto-fit + 固定 680px 下限——两个方案时每张被拉到 1828px 宽，
              // 窗口一收窄又塌成 1 张全宽卡；5.4.2 用 clamp 档宽改成 auto-fill，2 条方案在
              // 3 档容器里仍会右侧空一整档。5.4.3 起列数跟数据走，空档只在方案数 ≥ 档位时出现。
              <div
                className="fan-tile-grid mt-2"
                ref={tileGridRef}
                style={tileGrid.style}
                data-fan-tile-cols={tileGrid.cols || undefined}
              >
                {profiles.map((profile) => {
                  const rowed = rowBusy === profile.id || locked;
                  const takenOwner = takenOwnerOf(profile);
                  const facts = factsOf(profile);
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

                      {/* 三列事实：写进去的、硬件回读到多少、扇叶实际多少。停用就全「—」，不留上一轮的账。 */}
                      <div
                        className="mt-2 grid grid-cols-3 gap-1.5"
                        data-fan-profile-facts={profile.id}
                        title={facts.detail || undefined}
                      >
                        {[
                          { key: "written", label: t("monitor.fan.factWritten"), value: pctText(facts.written) },
                          { key: "readback", label: t("monitor.fan.factReadback"), value: pctText(facts.readback) },
                          {
                            key: "rpm",
                            // 多路方案的卡面只有一个数，标签要说清它是「最快」那一路，否则等于让用户自己猜。
                            label:
                              profile.targets.length > 1
                                ? t("monitor.fan.factRpmFast")
                                : t("monitor.fan.factRpm"),
                            value: rpmText(facts.rpm),
                          },
                        ].map((cell) => (
                          <div
                            key={cell.key}
                            className="min-w-0 rounded-md bg-inset px-2 py-1"
                            data-fan-fact={cell.key}
                            data-fan-fact-value={cell.value}
                          >
                            <div className="truncate text-caption text-tertiary">{cell.label}</div>
                            <div
                              className={`truncate tabular-nums text-footnote ${
                                profile.enabled ? "text-primary" : "text-tertiary"
                              }`}
                            >
                              {cell.value}
                            </div>
                          </div>
                        ))}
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

      {/* 表单在弹窗里：左栏填、右栏看，关窗只走右上角 ×。 */}
      {draft ? (
        <FanProfileDialog
          draft={draft}
          onChange={(next) => {
            setDraft(next);
            if (draftError) setDraftError("");
          }}
          onSwitchKind={switchKind}
          onSave={() => void save()}
          onClose={() => setDraft(null)}
          busy={busy}
          locked={locked}
          error={draftError}
          channels={writableChannels}
          profiles={profiles}
          sources={sources}
        />
      ) : null}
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
