import { useCallback, useEffect, useState } from "react";
import {
  Trash2,
  Database,
  ImageIcon,
  FolderX,
  FolderSearch,
  HardDrive,
  Plus,
  Pencil,
  X,
  ListChecks,
  Bell,
  Zap,
  Loader2,
  RefreshCw,
  type LucideIcon,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { useSearchParams, useNavigate } from "react-router-dom";
import { PageHeader } from "@/components/PageHeader";
import { CarefulBatchAction } from "@/components/CarefulBatchAction";
import { JunkGrantField } from "@/components/JunkGrantField";
import { JUNK_LABEL } from "@/lib/junkLabels";
import { Switch } from "@/components/Switch";
import {
  AUTO_EXEC_RULE_TARGETS,
  cleanupFolderHistory,
  cleanupLogRuleReceipts,
  cleanupPlanList,
  folderKey,
  folderUsage,
  formatBytes,
  onRuleFired,
  ruleFireStates,
  ruleWatches,
  type CleanupFolderHistory,
  type CleanupPlan,
  type FolderUsage,
  type RuleConfig,
  type RuleFireState,
  type RuleReceipt,
  type RuleWatch,
} from "@/bridge/tauri";
import { useAppStore } from "@/stores/app.store";

const TARGET_META: Record<string, { icon: LucideIcon; labelKey: string }> = {
  recycle_bin: { icon: Trash2, labelKey: "rules.ruleBin" },
  search_index: { icon: Database, labelKey: "rules.ruleIndex" },
  thumbnail_cache: { icon: ImageIcon, labelKey: "rules.ruleThumb" },
  temp_files: { icon: FolderX, labelKey: "rules.ruleTemp" },
  folder: { icon: FolderSearch, labelKey: "rules.ruleFolder" },
  system_junk: { icon: HardDrive, labelKey: "rules.ruleJunk" },
};

const TARGET_KEYS = Object.keys(TARGET_META);

/**
 * Targets the scheduler can actually act on in the background. Everything else
 * is threshold-alert only: the UI must not offer "auto execute" for them, or a
 * rule silently fires and does nothing.
 */
const AUTO_EXEC_TARGETS = new Set<string>(AUTO_EXEC_RULE_TARGETS);

function canAutoExecute(target: string): boolean {
  return AUTO_EXEC_TARGETS.has(target);
}

type SizeUnit = "MB" | "GB";
const MB = 1024 * 1024;
const GB = 1024 * MB;

interface RuleDraft {
  target: string;
  thresholdValue: string;
  unit: SizeUnit;
  action: string;
  /** 目录规则的路径与年龄线。 */
  path: string;
  olderDays: string;
  /** 系统占用规则的清理范围：safe（默认）/ safe_careful。 */
  junkScope: string;
  /** 系统占用里点名不动的项（按 id）。范围是「最多清到哪」，排除项是「这些别动」。 */
  junkExclude: string[];
}

function bytesToDraft(bytes: number | null): { value: string; unit: SizeUnit } {
  if (bytes == null || bytes <= 0) return { value: "", unit: "GB" };
  if (bytes >= GB) return { value: trimNum(bytes / GB), unit: "GB" };
  return { value: trimNum(bytes / MB), unit: "MB" };
}

function trimNum(n: number): string {
  return Number.isInteger(n) ? String(n) : n.toFixed(1);
}

function draftToBytes(value: string, unit: SizeUnit): number | null {
  const n = parseFloat(value);
  if (!Number.isFinite(n) || n <= 0) return null;
  return Math.round(n * (unit === "GB" ? GB : MB));
}

function thresholdText(rule: RuleConfig): string {
  if (rule.threshold_bytes != null) return `> ${formatBytes(rule.threshold_bytes)}`;
  if (rule.schedule) return rule.schedule;
  return "—";
}

/** 目录规则的副标题：路径 · N 天以上没动过。 */
function folderText(rule: RuleConfig, daysUnit: string): string {
  if (rule.target !== "folder" || !rule.path) return "";
  return `${rule.path} · ${rule.older_days ?? 30}${daysUnit}`;
}

/** 成效里的时间戳：只到分钟，卡片上不需要秒。 */
function histStamp(unix: number): string {
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(
    d.getHours(),
  )}:${pad(d.getMinutes())}`;
}

const DEFAULT_DRAFT: RuleDraft = {
  target: "recycle_bin",
  thresholdValue: "1",
  unit: "GB",
  action: "notify_only",
  path: "",
  olderDays: "30",
  junkScope: "safe",
  junkExclude: [],
};

/** 回执时间：`MM-DD HH:mm`，本地时区。取不到时间就留一个空格子，不编。 */
function receiptTime(at: number): string {
  if (!at) return "—";
  const date = new Date(at * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/** 只到天：`MM-DD`。「自什么时候起开始记」不需要时分。 */
function shortDate(at: number): string {
  if (!at) return "—";
  const date = new Date(at * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/**
 * 一条规则的「上次执行」。
 *
 * 这一行是为了回答用户在规则页最常问的那句「它到底跑过没有」：配了自动执行却
 * 从来没跑过、跑了但被门槛拦住、跑了却只清了安全档——三种情况在界面上必须能分开，
 * 否则用户只能怀疑规则坏了，或者以为谨慎项也被清了。按下的项一并给出入口。
 */
function RuleReceiptLine({
  receipt,
  onGotoJunk,
}: {
  receipt: RuleReceipt | undefined;
  onGotoJunk: () => void;
}) {
  const { t } = useTranslation();
  if (!receipt) {
    return (
      <div className="truncate text-caption text-tertiary" data-rule-receipt="never">
        {t("rules.receiptNever")}
      </div>
    );
  }
  return (
    <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-caption" data-rule-receipt="ran">
      <span
        className={receipt.ok ? "text-tertiary" : "text-danger"}
        title={receipt.note}
        data-rule-receipt-bytes={receipt.bytes}
      >
        {receipt.ok
          ? t("rules.receiptRan", {
              at: receiptTime(receipt.at),
              bytes: formatBytes(receipt.bytes),
            })
          : t("rules.receiptFailed", { at: receiptTime(receipt.at) })}
      </span>
      {receipt.withheld > 0 && (
        <>
          <span className="text-warning" data-rule-receipt-withheld={receipt.withheld}>
            {t("rules.receiptWithheld", { n: receipt.withheld })}
          </span>
          <button className="btn-ghost btn-sm" onClick={onGotoJunk} data-rule-receipt-goto>
            {t("rules.receiptGoto")}
          </button>
        </>
      )}
    </div>
  );
}

/** 时间说人话：平静期还剩几小时几分。后端给秒，这里只做进位。 */
function waitText(secs: number, hourUnit: string, minuteUnit: string): string {
  const total = Math.max(0, Math.ceil(secs / 60));
  const h = Math.floor(total / 60);
  const m = total % 60;
  if (h > 0 && m > 0) return `${h} ${hourUnit} ${m} ${minuteUnit}`;
  if (h > 0) return `${h} ${hourUnit}`;
  return `${m} ${minuteUnit}`;
}

/**
 * 「这条规则到点到底会不会动」——一句结论，加一句为什么。
 *
 * 结论由后端一处判定（`rule_fire_states`），这里只做文案映射：门槛、平静期、
 * 批次闸、量不量得到，任何一项各算一遍都会和后台说成两回事。
 *
 * 结论说到哪，出口跟到哪：
 * - `under`（永远够不着门槛）→ 就地按现在的占用改门槛，否则这条规则等于没配；
 * - `waiting`（有一批在等确认）→ 去计划页结掉那批；
 * - `blind`（量不到）→ 编辑里的目录要改，出口就是旁边那支铅笔；
 * - `off` → 右边就是开关。
 */
function RuleFiresLine({
  state,
  rule,
  onFitThreshold,
  onGotoPending,
  busy,
}: {
  state: RuleFireState | undefined;
  rule: RuleConfig;
  onFitThreshold: () => void;
  onGotoPending: () => void;
  busy: boolean;
}) {
  const { t } = useTranslation();
  if (!state) return null;

  const now = state.metric >= 0 ? formatBytes(state.metric) : "";
  const threshold = state.threshold != null ? formatBytes(state.threshold) : "";
  const tone =
    state.fires_as === "live"
      ? "text-secondary"
      : state.fires_as === "blind" || state.fires_as === "under" || state.fires_as === "cooling"
        ? "text-warning"
        : "text-tertiary";

  const line = (() => {
    switch (state.fires_as) {
      case "off":
        return t("rules.firesOff");
      case "blind":
        return t(`rules.firesBlind.${state.why || "unreadable"}`);
      case "under":
        return t("rules.firesUnder", { now, threshold });
      case "cooling":
        return t("rules.firesCooling", {
          wait: waitText(state.cooling_secs, t("rules.firesHour"), t("rules.firesMinute")),
        });
      case "waiting":
        return t("rules.firesWaiting");
      case "notify":
        return t("rules.firesNotify");
      default:
        return rule.target === "folder" ? t("rules.firesLiveFolder") : t("rules.firesLive");
    }
  })();

  return (
    <div
      className="flex flex-wrap items-center gap-x-2 gap-y-1 text-caption"
      data-rule-fires-as={state.fires_as}
    >
      <span className={tone} data-rule-fires-now={state.metric}>
        {line}
      </span>
      {state.fires_as === "under" && state.metric >= 0 && (
        <button
          className="btn-ghost btn-sm"
          onClick={onFitThreshold}
          disabled={busy}
          data-rule-fires-fit
        >
          {t("rules.firesFit")}
        </button>
      )}
      {state.fires_as === "waiting" && (
        <button className="btn-ghost btn-sm" onClick={onGotoPending} data-rule-fires-pending>
          {t("rules.firesGotoPending")}
        </button>
      )}
      {/* 「没到门槛」只说了一半：它到底会不会涨过门槛，得靠过去这些天的真实越线
          次数回答。刚装上这版只能说「自 X 起」，不能冒充「近 30 天 0 次」。 */}
      {state.fires_as === "under" && state.trail_since != null && (
        <span className="text-tertiary" data-rule-fires-trail={state.crossings_30d}>
          {state.covered_30d
            ? state.crossings_30d === 0
              ? t("rules.crossedNoneMonth")
              : t("rules.crossedMonth", { n: state.crossings_30d })
            : t("rules.crossedSince", {
                at: shortDate(state.trail_since),
                n: state.crossings_30d,
              })}
        </span>
      )}
    </div>
  );
}

/**
 * 处置之后，后台到底看没看它。
 *
 * 规则页最容易含糊过去的一段是「我刚改完，它到底生效了没有」：改完既没越线也
 * 没报错，用户没法区分「后台评估过、只是没到门槛」和「后台压根没在看这条规则」。
 * 这两种在前端算不出来——被门槛挡下的一轮不写台账，只有后台的评估证据能分开
 * 它们，所以档位和出口都取 `rule_watches`。
 *
 * 结论说到哪，出口跟到哪：
 * - `waiting`（评估过、够不着门槛）→ 按现在的读数改门槛；
 * - `fired_fail`（动过手没删到）→ 先看配置，再看流水上的原话；
 * - `blind`（量不到）→ 只能去改目录，别的都没用；
 * - `expired`（两小时没人评估）→ 先给「关掉」，这时候多半要重配一条。
 */
function RuleWatchLine({
  watch,
  busy,
  onFitThreshold,
  onEdit,
  onTurnOff,
  onGotoLog,
}: {
  watch: RuleWatch | undefined;
  busy: boolean;
  onFitThreshold: (metric: number) => void;
  onEdit: () => void;
  onTurnOff: () => void;
  onGotoLog: () => void;
}) {
  const { t } = useTranslation();
  if (!watch || !watch.outcome) return null;

  const now = watch.metric >= 0 ? formatBytes(watch.metric) : "";
  const threshold = watch.threshold > 0 ? formatBytes(watch.threshold) : "";
  const tone =
    watch.outcome === "fired_ok"
      ? "text-secondary"
      : watch.outcome === "fired_fail" || watch.outcome === "expired" || watch.outcome === "blind"
        ? "text-warning"
        : "text-tertiary";

  const line = (() => {
    switch (watch.outcome) {
      case "fired_ok":
        return t("rules.watchOk", {
          at: shortDate(watch.at),
          size: formatBytes(watch.freed_bytes),
        });
      case "fired_fail":
        return t("rules.watchFail", { at: shortDate(watch.at) });
      case "blind":
        return t("rules.watchBlind", { at: shortDate(watch.eval_at) });
      case "waiting":
        return t("rules.watchWaiting", {
          at: shortDate(watch.eval_at),
          now,
          threshold,
        });
      case "expired":
        return t("rules.watchExpired", { at: shortDate(watch.since) });
      default:
        return t("rules.watchPending", { at: shortDate(watch.since) });
    }
  })();

  return (
    <div
      className="flex flex-wrap items-center gap-x-2 gap-y-1 text-caption"
      data-rule-watch={watch.outcome}
      data-rule-watch-since={watch.since}
      data-rule-watch-eval={watch.eval_at}
    >
      <span className={tone}>{line}</span>
      {watch.actions.includes("tune") && watch.metric > 0 && (
        <button
          className="btn-ghost btn-sm"
          onClick={() => onFitThreshold(watch.metric)}
          disabled={busy}
          data-rule-watch-tune
        >
          {t("rules.watchTune")}
        </button>
      )}
      {watch.actions.includes("edit") && (
        <button className="btn-ghost btn-sm" onClick={onEdit} disabled={busy} data-rule-watch-edit>
          {t("rules.watchEdit")}
        </button>
      )}
      {watch.actions.includes("go_log") && (
        <button className="btn-ghost btn-sm" onClick={onGotoLog} data-rule-watch-log>
          {t("rules.watchLog")}
        </button>
      )}
      {watch.actions.includes("off") && (
        <button className="btn-ghost btn-sm" onClick={onTurnOff} disabled={busy} data-rule-watch-off>
          {t("rules.watchOff")}
        </button>
      )}
    </div>
  );
}

export function Rules() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const settings = useAppStore((s) => s.settings);
  const loaded = useAppStore((s) => s.loaded);
  const hydrate = useAppStore((s) => s.hydrate);
  const updateRules = useAppStore((s) => s.updateRules);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [editingId, setEditingId] = useState<string | null>(null);
  const [draft, setDraft] = useState<RuleDraft>(DEFAULT_DRAFT);
  const [creating, setCreating] = useState(false);
  const [createDraft, setCreateDraft] = useState<RuleDraft>(DEFAULT_DRAFT);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  /** 目录规则的当场读数：填阈值之前先看一眼这个目录到底多大。 */
  const [probe, setProbe] = useState<FolderUsage | null>(null);
  const [probing, setProbing] = useState(false);
  /** 每个目录近 90 天的清理成效，键是归一后的目录键。 */
  const [histories, setHistories] = useState<Record<string, CleanupFolderHistory>>({});
  /** 每条规则最近一次真动手的回执，键是规则 id。 */
  const [receipts, setReceipts] = useState<Record<string, RuleReceipt>>({});
  /** 每条规则「到点到底会不会动」的结论，键是规则 id。 */
  const [fires, setFires] = useState<Record<string, RuleFireState>>({});
  /** 每条规则处置之后的回执（后台看没看它），键是规则 id。 */
  const [watches, setWatches] = useState<Record<string, RuleWatch>>({});

  const measurePath = async (path: string) => {
    const trimmed = path.trim();
    if (!trimmed) return;
    setProbing(true);
    try {
      // 面积和历史是两件事，但出口应该只有一个「量一下」。
      const [usage, history] = await Promise.all([
        folderUsage(trimmed, true),
        cleanupFolderHistory(trimmed, 90).catch(() => null),
      ]);
      setProbe(usage);
      if (history) {
        setHistories((prev) => ({ ...prev, [folderKey(trimmed)]: history }));
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setProbing(false);
    }
  };

  useEffect(() => {
    if (!loaded) void hydrate();
  }, [loaded, hydrate]);

  // 规则配了「自动执行」不等于它跑过。上次什么时候跑的、清了几项、回收多少、
  // 几项谨慎项被按下——这三件事只有台账知道，所以进页面读一次；规则真的动手时
  // 后端先写台账再发事件，收到事件再读就是最新的一份。
  const refreshReceipts = useCallback(() => {
    cleanupLogRuleReceipts()
      .then((list) => {
        const map: Record<string, RuleReceipt> = {};
        for (const receipt of list) map[receipt.rule_id] = receipt;
        setReceipts(map);
      })
      .catch(() => {
        // 台账读不出来时宁可不显示「上次执行」，也不要编一条。
      });
  }, []);

  // 「到点会不会动」比回执更要紧：回执说的是上一次，结论说的是下一次。
  // 会现场量读数（目录与系统占用走缓存），所以只在进页面、规则改了、规则真
  // 动手之后各读一次，不在渲染里算。
  const refreshFires = useCallback(() => {
    ruleFireStates()
      .then((list) => {
        const map: Record<string, RuleFireState> = {};
        for (const state of list) map[state.id] = state;
        setFires(map);
      })
      .catch(() => {
        // 量不出来就整行不显示，不猜一个「大概会动」。
      });
  }, []);

  // 「刚改完生效了没有」要的是后台的评估证据，前端算不出来：被门槛挡下的一轮
  // 不写台账，只有评估证据能说明这条规则到底被看过没有。
  const refreshWatches = useCallback(() => {
    ruleWatches()
      .then((list) => {
        const map: Record<string, RuleWatch> = {};
        for (const watch of list) map[watch.rule_id] = watch;
        setWatches(map);
      })
      .catch(() => {
        // 读不出来就不显示这一行，不编一个「已生效」。
      });
  }, []);

  useEffect(() => {
    refreshReceipts();
    refreshFires();
    refreshWatches();
    let unlisten: (() => void) | null = null;
    let alive = true;
    onRuleFired(() => {
      refreshReceipts();
      refreshFires();
      refreshWatches();
    })
      .then((fn) => {
        if (alive) unlisten = fn;
        else fn();
      })
      .catch(() => {});
    return () => {
      alive = false;
      unlisten?.();
    };
  }, [refreshReceipts, refreshFires, refreshWatches]);

  const persistRules = useCallback(
    async (rules: RuleConfig[]) => {
      setBusy(true);
      try {
        await updateRules(rules);
        setError(null);
        // 门槛、开关、目录、动作任何一项变了，「会不会动」的结论就得重算——
        // 写盘之后立刻重读一次，别让同一张卡片上写着旧结论。
        refreshFires();
        // 刚写完的设置就是「处置」本身，处置回执也要跟着重取——
        // 否则同一张卡片上会出现「刚改完」和「上次改完」两条不同的说法。
        refreshWatches();
      } catch (e) {
        setError(String(e));
      } finally {
        setBusy(false);
      }
    },
    [updateRules, refreshFires, refreshWatches],
  );

  const rules = settings?.rules ?? [];

  /**
   * 「门槛永远够不着」的就地处置：把门槛按现在的占用重设到**略高于**当前读数。
   *
   * 为什么不设成当前读数：门槛是「达到即触发」，设成读数等于让这条规则在下一
   * 轮立刻动手——用户点的是「让门槛贴合现实」，不是「现在就把回收站清了」。
   * 留 10% 的余量，意思就是「涨一点就动」。
   */
  const fitThreshold = useCallback(
    (rule: RuleConfig, metric: number) => {
      if (metric <= 0) return;
      const step = 1024 * 1024;
      const next = Math.max(step, Math.ceil((metric * 1.1) / step) * step);
      const updated = rules.map((r) =>
        r.id === rule.id ? { ...r, threshold_bytes: next } : r,
      );
      void persistRules(updated);
    },
    [rules, persistRules],
  );

  // 计划页那边也在清目录。规则表单要能说一句「这个目录已经有计划在管了」，
  // 否则用户会在两处各配一遍。
  const [plans, setPlans] = useState<CleanupPlan[]>([]);
  useEffect(() => {
    let alive = true;
    cleanupPlanList()
      .then((list) => {
        if (alive) setPlans(list);
      })
      .catch(() => {
        // 读不到计划列表不影响规则页本身的读写，只是少一条提示。
      });
    return () => {
      alive = false;
    };
  }, [loaded]);

  /**
   * 体检页「去规则页」会带着 `?folder=<路径>` 过来：滚到那条规则并高亮一下，
   * 然后把这个参数从地址里摘掉——留在地址栏里一刷新又会跳一次，还会和用户
   * 手工切换页面打架。
   */
  const [params, setParams] = useSearchParams();
  const focusFolder = params.get("folder");
  /** 体检/台账带过来的规则 id：比按目录比字符串更准，短名长名混写也不会找错。 */
  const focusRule = params.get("rule");
  const [focusId, setFocusId] = useState<string | null>(null);
  /** 带过来的目录在这页找不到规则时的说明（规则可能刚被删掉）。 */
  const [focusMiss, setFocusMiss] = useState<string | null>(null);
  useEffect(() => {
    if (!focusFolder && !focusRule) return;
    // 设置还没水合时 rules 是空的，等它到位再定位。
    if (!loaded) return;
    const hit = focusRule
      ? rules.find((r) => r.id === focusRule)
      : (() => {
          const key = folderKey(focusFolder as string);
          return rules.find(
            (r) => r.target === "folder" && !!r.path && folderKey(r.path) === key,
          );
        })();
    if (hit) {
      setFocusId(hit.id);
      // 卡片要等这一帧渲染完才有节点。
      window.requestAnimationFrame(() => {
        document
          .getElementById(`rule-${hit.id}`)
          ?.scrollIntoView({ block: "center", behavior: "smooth" });
      });
    } else {
      setFocusMiss(focusFolder ?? `#${focusRule}`);
    }
    const next = new URLSearchParams(params);
    next.delete("rule");
    next.delete("folder");
    setParams(next, { replace: true });
    const timer = window.setTimeout(() => setFocusId(null), 4000);
    return () => window.clearTimeout(timer);
  }, [focusFolder, focusRule, loaded, rules, params, setParams]);

  /** 哪条规则已经盯着这个目录了（排除自己）。 */
  const duplicateOf = (key: string, selfId?: string) =>
    rules.find(
      (r) =>
        r.id !== selfId &&
        r.target === "folder" &&
        !!r.path &&
        folderKey(r.path) === key,
    );

  /** 哪条清理计划已经把这个目录当目标了。 */
  const planOf = (key: string) =>
    plans.find((p) => p.targets?.some((tg) => folderKey(tg.path) === key));

  // 规则卡片上直接给「这个目录清过几次、回收多少」，不然配完规则就断了线索。
  const folderPaths = rules
    .filter((r) => r.target === "folder" && !!r.path)
    .map((r) => r.path as string)
    .join("\u0000");
  useEffect(() => {
    if (!folderPaths) return;
    let alive = true;
    const paths = folderPaths.split("\u0000");
    void Promise.all(
      paths.map((path) =>
        cleanupFolderHistory(path, 90)
          .then((h) => [folderKey(path), h] as const)
          .catch(() => null),
      ),
    ).then((pairs) => {
      if (!alive) return;
      const next: Record<string, CleanupFolderHistory> = {};
      for (const pair of pairs) {
        if (pair) next[pair[0]] = pair[1];
      }
      setHistories((prev) => ({ ...prev, ...next }));
    });
    return () => {
      alive = false;
    };
  }, [folderPaths]);

  const historyOf = (path: string): CleanupFolderHistory | null =>
    path.trim() ? (histories[folderKey(path)] ?? null) : null;

  /** 一行成效：清过几次 / 回收多少 / 最近一次。没清过就直说没清过。 */
  const historyLine = (path: string): string | null => {
    const h = historyOf(path);
    if (!h) return null;
    if (h.runs === 0) return t("rules.folderHistoryNone", { days: h.days });
    const head = t("rules.folderHistory", {
      days: h.days,
      runs: h.runs,
      size: formatBytes(h.bytes),
    });
    return h.last_at > 0
      ? `${head} · ${t("rules.folderHistoryLast", { at: histStamp(h.last_at) })}`
      : head;
  };

  // Normalise rules persisted by older builds: a target without a background
  // action must not stay on "auto execute", otherwise it fires and does nothing.
  useEffect(() => {
    if (!loaded) return;
    const stale = rules.filter(
      (r) => r.action !== "notify_only" && !canAutoExecute(r.target),
    );
    if (stale.length === 0) return;
    void updateRules(
      rules.map((r) =>
        canAutoExecute(r.target) ? r : { ...r, action: "notify_only" },
      ),
    );
  }, [loaded, rules, updateRules]);

  const toggleRule = (ruleId: string) => {
    void persistRules(
      rules.map((r) => (r.id === ruleId ? { ...r, enabled: !r.enabled } : r)),
    );
  };

  const startEdit = (rule: RuleConfig) => {
    const { value, unit } = bytesToDraft(rule.threshold_bytes);
    setDraft({
      target: rule.target,
      thresholdValue: value,
      unit,
      action: rule.action,
      path: rule.path ?? "",
      olderDays: String(rule.older_days ?? 30),
      junkScope: rule.junk_scope ?? "safe",
      junkExclude: rule.junk_exclude ?? [],
    });
    setEditingId(rule.id);
    setCreating(false);
    setProbe(null);
  };

  /**
   * 目标专属字段：目录的路径/年龄线、系统占用的清理范围。
   * 不是这个目标就一律清空，不留脏数据——留着会在下次改目标时变成幽灵配置。
   */
  const targetFields = (d: RuleDraft): Partial<RuleConfig> => {
    const folder =
      d.target === "folder"
        ? {
            path: d.path.trim(),
            older_days: Math.max(1, Math.min(3650, Math.round(Number(d.olderDays) || 30))),
          }
        : { path: null, older_days: null };
    const junk =
      d.target === "system_junk"
        ? {
            junk_scope: d.junkScope === "safe_careful" ? "safe_careful" : "safe",
            junk_exclude: d.junkExclude,
          }
        : { junk_scope: null, junk_exclude: null };
    return { ...folder, ...junk };
  };

  const saveEdit = (ruleId: string) => {
    const bytes = draftToBytes(draft.thresholdValue, draft.unit);
    if (bytes == null) {
      setError(t("rules.invalidThreshold"));
      return;
    }
    if (draft.target === "folder" && draft.path.trim().length === 0) {
      setError(t("rules.folderNeedsPath"));
      return;
    }
    if (draft.target === "folder" && duplicateOf(folderKey(draft.path), ruleId)) {
      setError(t("rules.folderDuplicate", { path: draft.path.trim() }));
      return;
    }
    setError(null);
    void persistRules(
      rules.map((r) =>
        r.id === ruleId
          ? {
              ...r,
              target: draft.target,
              threshold_bytes: bytes,
              schedule: null,
              action: draft.action,
              ...targetFields(draft),
            }
          : r,
      ),
    );
    setEditingId(null);
  };

  const startCreate = () => {
    setCreateDraft(DEFAULT_DRAFT);
    setCreating(true);
    setEditingId(null);
    setProbe(null);
  };

  const saveCreate = () => {
    const bytes = draftToBytes(createDraft.thresholdValue, createDraft.unit);
    if (bytes == null) {
      setError(t("rules.invalidThreshold"));
      return;
    }
    if (createDraft.target === "folder" && createDraft.path.trim().length === 0) {
      setError(t("rules.folderNeedsPath"));
      return;
    }
    if (createDraft.target === "folder" && duplicateOf(folderKey(createDraft.path))) {
      setError(t("rules.folderDuplicate", { path: createDraft.path.trim() }));
      return;
    }
    setError(null);
    const rule: RuleConfig = {
      id: `rule-${Date.now()}`,
      enabled: true,
      target: createDraft.target,
      threshold_bytes: bytes,
      schedule: null,
      action: createDraft.action,
      ...targetFields(createDraft),
    };
    void persistRules([...rules, rule]);
    setCreating(false);
  };

  const removeRule = (ruleId: string) => {
    void persistRules(rules.filter((r) => r.id !== ruleId));
  };

  const renderForm = (
    d: RuleDraft,
    setD: (d: RuleDraft) => void,
    onSave: () => void,
    onCancel: () => void,
    selfId?: string,
  ) => {
    const autoAllowed = canAutoExecute(d.target);
    const key = d.target === "folder" && d.path.trim() ? folderKey(d.path) : "";
    const twin = key ? duplicateOf(key, selfId) : undefined;
    const planHit = key ? planOf(key) : undefined;
    return (
    <div className="flex flex-wrap items-center gap-3">
      <label className="flex items-center gap-2 text-footnote text-secondary">
        {t("rules.target")}
        <select
          className="input"
          value={d.target}
          onChange={(e) => {
            const target = e.target.value;
            setD({
              ...d,
              target,
              action: canAutoExecute(target) ? d.action : "notify_only",
            });
          }}
          disabled={busy}
        >
          {TARGET_KEYS.map((key) => (
            <option key={key} value={key}>
              {t(TARGET_META[key].labelKey)}
            </option>
          ))}
        </select>
      </label>
      <label className="flex items-center gap-2 text-footnote text-secondary">
        {t("rules.threshold")}
        <input
          type="number"
          min="0"
          step="0.1"
          className="input w-24"
          value={d.thresholdValue}
          onChange={(e) => setD({ ...d, thresholdValue: e.target.value })}
          disabled={busy}
        />
        <select
          className="input"
          value={d.unit}
          onChange={(e) => setD({ ...d, unit: e.target.value as SizeUnit })}
          disabled={busy}
        >
          <option value="MB">MB</option>
          <option value="GB">GB</option>
        </select>
      </label>
      <label className="flex items-center gap-2 text-footnote text-secondary">
        {t("rules.action")}
        <select
          className="input"
          value={d.action}
          onChange={(e) => setD({ ...d, action: e.target.value })}
          disabled={busy || !autoAllowed}
          title={autoAllowed ? undefined : t("rules.autoUnsupported")}
        >
          <option value="auto_execute" disabled={!autoAllowed}>
            {t("rules.autoExecute")}
          </option>
          <option value="notify_only">{t("rules.notifyOnly")}</option>
        </select>
      </label>
      <div className="flex gap-2">
        <button className="btn-accent" onClick={onSave} disabled={busy}>
          {t("rules.save")}
        </button>
        <button className="btn-secondary" onClick={onCancel} disabled={busy}>
          {t("rules.cancel")}
        </button>
      </div>
      {d.target === "folder" && (
        <div className="flex w-full flex-wrap items-end gap-3 rounded-[--radius-sm] border border-border px-3 py-2">
          <label className="flex min-w-[18rem] flex-1 flex-col gap-1">
            <span className="text-footnote text-secondary">{t("rules.folderPath")}</span>
            <input
              className="input font-mono"
              placeholder={t("rules.folderPathPlaceholder")}
              value={d.path}
              onChange={(e) => setD({ ...d, path: e.target.value })}
              disabled={busy}
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="text-footnote text-secondary">{t("rules.folderAge")}</span>
            <div className="flex items-center gap-2">
              <input
                className="input w-20"
                inputMode="numeric"
                value={d.olderDays}
                onChange={(e) => setD({ ...d, olderDays: e.target.value })}
                disabled={busy}
              />
              <span className="text-footnote text-tertiary">{t("rules.folderAgeUnit")}</span>
            </div>
          </label>
          <button
            type="button"
            className="btn btn-secondary"
            onClick={() => void measurePath(d.path)}
            disabled={busy || probing || d.path.trim().length === 0}
          >
            {probing ? (
              <Loader2 className="h-4 w-4 animate-spin" />
            ) : (
              <RefreshCw className="h-4 w-4" />
            )}
            {t("rules.folderMeasure")}
          </button>
          <div className="flex w-full flex-wrap items-center gap-2 text-footnote">
            {probe && probe.path.toLowerCase() === d.path.trim().toLowerCase() ? (
              probe.error ? (
                <span className="text-warning">
                  {t("rules.folderMeasureFailed", { reason: probe.error })}
                </span>
              ) : (
                <span className="text-secondary">
                  {t("rules.folderNow", {
                    size: formatBytes(probe.bytes),
                    files: probe.files,
                  })}
                  {probe.denied > 0 && (
                    <span className="ml-1 text-tertiary">
                      {t("rules.folderDenied", { n: probe.denied })}
                    </span>
                  )}
                  {probe.truncated && (
                    <span className="ml-1 text-tertiary">{t("rules.folderPartial")}</span>
                  )}
                </span>
              )
            ) : (
              <span className="text-tertiary">{t("rules.folderHint")}</span>
            )}
          </div>
          {historyLine(d.path) && (
            <p className="w-full text-caption text-tertiary">{historyLine(d.path)}</p>
          )}
          <p className="w-full text-caption text-tertiary">
            {d.action === "auto_execute" ? t("rules.folderAutoNote") : t("rules.folderNotifyNote")}
          </p>
          {twin && (
            <p className="w-full text-caption text-danger">
              {t("rules.folderDuplicate", { path: d.path.trim() })}
            </p>
          )}
          {planHit && (
            <p className="w-full text-caption text-warning">
              {t("rules.folderInPlan", { name: planHit.name })}
            </p>
          )}
        </div>
      )}
      {!autoAllowed && (
        <p className="w-full text-caption text-tertiary">
          {t("rules.autoUnsupported")}
        </p>
      )}
      {d.action === "auto_execute" && d.target === "recycle_bin" && (
        <p className="w-full text-caption text-warning">
          {t("rules.autoBinWarning")}
        </p>
      )}
      {d.target === "system_junk" && (
        <JunkGrantField
          scope={d.junkScope}
          exclude={d.junkExclude}
          onScope={(scope) => setD({ ...d, junkScope: scope })}
          onExclude={(exclude) => setD({ ...d, junkExclude: exclude })}
          auto={d.action === "auto_execute"}
          busy={busy}
        />
      )}
    </div>
    );
  };

  return (
    <div>
      <PageHeader
        title={t("rules.title")}
        subtitle={t("rules.subtitle")}
        action={
          <button className="btn-accent" onClick={startCreate} disabled={busy}>
            <Plus className="h-4 w-4" /> {t("rules.newRule")}
          </button>
        }
      />

      <div className="mb-4 grid grid-cols-3 gap-4">
        <div className="card flex items-center gap-3.5">
          <div className="tile tile-blue tile-sm">
            <ListChecks className="h-4 w-4" />
          </div>
          <div>
            <div className="text-caption text-tertiary">{t("rules.kpiTotal")}</div>
            <div className="text-[24px] font-semibold leading-8 text-primary">{rules.length}</div>
          </div>
        </div>
        <div className="card flex items-center gap-3.5">
          <div className="tile tile-green tile-sm">
            <Zap className="h-4 w-4" />
          </div>
          <div>
            <div className="text-caption text-tertiary">{t("rules.kpiAuto")}</div>
            <div className="text-[24px] font-semibold leading-8 text-primary">
              {rules.filter((r) => r.enabled && r.action === "auto_execute" && canAutoExecute(r.target)).length}
            </div>
          </div>
        </div>
        <div className="card flex items-center gap-3.5">
          <div className="tile tile-violet tile-sm">
            <Bell className="h-4 w-4" />
          </div>
          <div>
            <div className="text-caption text-tertiary">{t("rules.kpiNotify")}</div>
            <div className="text-[24px] font-semibold leading-8 text-primary">
              {rules.filter((r) => r.action === "notify_only" || !canAutoExecute(r.target)).length}
            </div>
          </div>
        </div>
      </div>

      <div className="space-y-3">
        {creating && (
          <div className="card">
            {renderForm(
              createDraft,
              setCreateDraft,
              saveCreate,
              () => setCreating(false),
            )}
          </div>
        )}

        {focusMiss && (
          <div className="card flex items-center gap-3 px-4 py-2.5">
            <span className="min-w-0 flex-1 truncate text-footnote text-secondary">
              {t("rules.focusMiss", { path: focusMiss })}
            </span>
            <button className="btn-ghost btn-sm" onClick={() => setFocusMiss(null)}>
              {t("rules.cancel")}
            </button>
          </div>
        )}

        {rules.map((rule) => {
          const meta = TARGET_META[rule.target] ?? {
            icon: HardDrive,
            labelKey: rule.target,
          };
          const Icon = meta.icon;
          const isEditing = editingId === rule.id;
          return (
            <div
              key={rule.id}
              id={`rule-${rule.id}`}
              className="card space-y-3"
              style={
                focusId === rule.id
                  ? { boxShadow: "0 0 0 2px var(--color-accent-ring, var(--color-accent))" }
                  : undefined
              }
            >
              {isEditing ? (
                renderForm(draft, setDraft, () => saveEdit(rule.id), () => setEditingId(null), rule.id)
              ) : (
                <div className="flex items-center gap-4">
                  <div className="tile tile-blue tile-sm">
                    <Icon className="h-4 w-4" />
                  </div>
                  <div className="w-56">
                    <div className="text-subhead text-primary">{t(meta.labelKey)}</div>
                    {rule.target === "folder" && rule.path && (
                      <div
                        className="truncate text-caption text-tertiary"
                        title={rule.path}
                      >
                        {folderText(rule, t("rules.folderAgeUnit"))}
                      </div>
                    )}
                    {rule.target === "folder" && rule.path && historyLine(rule.path) && (
                      <div
                        className="truncate text-caption text-tertiary"
                        title={historyLine(rule.path) ?? undefined}
                      >
                        {historyLine(rule.path)}
                      </div>
                    )}
                    {/* 范围要跟规则一起显示：只写「自动执行」，用户会以为它连
                        Windows.old 都敢半夜删。排除项同理——列在里面的一项是
                        用户亲手保下来的，别让它在界面上消失。 */}
                    {rule.target === "system_junk" && (
                      <div
                        className={`truncate text-caption ${
                          rule.junk_scope === "safe_careful" ? "text-warning" : "text-tertiary"
                        }`}
                        title={(rule.junk_exclude ?? [])
                          .map((id) => t(`tools.${JUNK_LABEL[id] ?? "sysJunkWerUser"}`))
                          .join("、")}
                      >
                        {rule.junk_scope === "safe_careful"
                          ? t("rules.junkScopeCareful")
                          : t("rules.junkScopeSafe")}
                        {rule.junk_scope === "safe_careful" &&
                          rule.action === "auto_execute" &&
                          canAutoExecute(rule.target) && (
                            <span className="ml-1" data-rule-junk-auto-safe>
                              {t("rules.junkAutoSafeTag")}
                            </span>
                          )}
                        {(rule.junk_exclude ?? []).length > 0 && (
                          <span className="ml-1">
                            {t("rules.junkExcludedCount", { n: (rule.junk_exclude ?? []).length })}
                          </span>
                        )}
                      </div>
                    )}
                    {/* 「自动触发只清安全档」是个结论，不是出口。结论说到哪，出口就
                        得跟到哪：这里给同一批一次清掉，清完回执重新取，按下的项变了
                        没有由回执行自己说。规则没配自动执行时不给——那种规则本来
                        就要人看着点，出口在系统占用页。 */}
                    {rule.target === "system_junk" &&
                      rule.action === "auto_execute" &&
                      canAutoExecute(rule.target) &&
                      rule.junk_scope === "safe_careful" && (
                        <div className="mt-1">
                          <CarefulBatchAction target="system_junk" onDone={refreshReceipts} />
                        </div>
                      )}
                  </div>
                  <div className="flex-1 text-footnote text-secondary">
                    {thresholdText(rule)}
                    {/* 「会不会动」是这一次的结论，「上次跑没跑」是上一次的事实。
                        两件事都要说，但顺序固定：先说下一次，再说上一次。 */}
                    <RuleFiresLine
                      state={fires[rule.id]}
                      rule={rule}
                      busy={busy}
                      onFitThreshold={() => fitThreshold(rule, fires[rule.id]?.metric ?? -1)}
                      onGotoPending={() => navigate("/tools", { state: { view: "cleanupPlan" } })}
                    />
                    {/* 「自动执行」是个承诺，不是事实。上次到底跑没跑、清了什么、
                        有没有按下的东西，只有台账知道——所以在这里说出来，并且
                        有按下的项就给出口，而不是让用户去台账里翻。 */}
                    {rule.action === "auto_execute" && canAutoExecute(rule.target) && (
                      <RuleReceiptLine
                        receipt={receipts[rule.id]}
                        onGotoJunk={() => navigate("/tools", { state: { view: "systemJunk" } })}
                      />
                    )}
                    {/* 上一次跑没跑说完了，还差紧接着的那句：改完之后它被看过没有。
                        只在真处置过之后出现，没处置过就什么都不说。 */}
                    <RuleWatchLine
                      watch={watches[rule.id]}
                      busy={busy}
                      onFitThreshold={(metric) => fitThreshold(rule, metric)}
                      onEdit={() => startEdit(rule)}
                      onTurnOff={() => toggleRule(rule.id)}
                      onGotoLog={() => navigate("/tools", { state: { view: "cleanupLog" } })}
                    />
                  </div>
                  <span className="badge">
                    {t(
                      rule.action === "notify_only" || !canAutoExecute(rule.target)
                        ? "rules.notifyOnly"
                        : rule.target === "folder"
                          ? "rules.folderAutoBadge"
                          : "rules.autoExecute",
                    )}
                  </span>
                  <button
                    className="btn-ghost !px-2.5"
                    onClick={() => startEdit(rule)}
                    disabled={busy}
                    title={t("rules.edit")}
                  >
                    <Pencil className="h-4 w-4" />
                  </button>
                  {confirmDeleteId === rule.id ? (
                    <div className="flex items-center gap-1.5">
                      <button
                        className="btn-danger btn-sm"
                        onClick={() => {
                          setConfirmDeleteId(null);
                          removeRule(rule.id);
                        }}
                        disabled={busy}
                      >
                        {t("rules.deleteConfirm")}
                      </button>
                      <button
                        className="btn-ghost btn-sm"
                        onClick={() => setConfirmDeleteId(null)}
                        disabled={busy}
                      >
                        {t("rules.cancel")}
                      </button>
                    </div>
                  ) : (
                    <button
                      className="btn-danger !px-2.5"
                      onClick={() => setConfirmDeleteId(rule.id)}
                      disabled={busy}
                      title={t("rules.delete")}
                    >
                      <Trash2 className="h-4 w-4" />
                    </button>
                  )}
                  <Switch
                    checked={rule.enabled}
                    onChange={() => toggleRule(rule.id)}
                    disabled={busy}
                    label={t("rules.enabled")}
                  />
                </div>
              )}
            </div>
          );
        })}

        {!rules.length && !creating && (
          <div className="card flex flex-col items-center gap-2 py-10 text-center">
            <ListChecks className="h-6 w-6 text-tertiary" />
            <div className="text-footnote text-tertiary">{t("rules.emptyRule")}</div>
          </div>
        )}
      </div>

      {error && (
        <div className="mt-3 flex items-center gap-2 text-footnote text-danger">
          <X className="h-3.5 w-3.5" /> {error}
        </div>
      )}
    </div>
  );
}
