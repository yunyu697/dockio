import { useCallback, useEffect, useMemo, useState } from "react";
import { HelpTip } from "./HelpTip";
import {
  AlarmClock,
  AlertTriangle,
  FolderOpen,
  Loader2,
  RefreshCw,
  ShieldCheck,
  X,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { DetailHeader } from "@/components/DetailHeader";
import { groupOfView } from "@/lib/toolsCatalog";
import { ConfirmButton } from "@/components/ConfirmButton";
import { Switch } from "@/components/Switch";
import { JunkGrantField } from "@/components/JunkGrantField";
import { JunkRunConfirmDialog } from "@/components/JunkRunConfirmDialog";
import { CarefulBatchAction } from "@/components/CarefulBatchAction";
import { DiskGuardCard } from "@/components/DiskGuardCard";
import { CleanupSkipRules } from "@/components/CleanupSkipRules";
import { PlanPreflightDialog } from "@/components/PlanPreflightDialog";
import { JUNK_LABEL } from "@/lib/junkLabels";
import { toneClass } from "@/lib/receiptTone";
import { sayText } from "@/lib/say";
import {
  cleanupFolderRollup,
  cleanupPlanDelete,
  cleanupPlanHistory,
  cleanupPlanPending,
  cleanupPlanPendingCancel,
  cleanupPlanPendingRun,
  cleanupPlanStats,
  cleanupPlanReceipts,
  cleanupPlanWatches,
  cleanupPlanTrials,
  cleanupPlanTrialSweep,
  cleanupPlanTrialRevert,
  type CleanupStats,
  type PlanReceipt,
  type PlanTrialOutcome,
  type PlanWatch,
  cleanupPlanList,
  cleanupPlanPreflight,
  cleanupSkipRemove,
  cleanupPlanRun,
  cleanupPlanRunLeft,
  cleanupPlanRunPreview,
  cleanupPlanTopupAdmin,
  cleanupPlanBlockedItems,
  cleanupPlanBlockedSummary,
  cleanupPlanElevateReceipt,
  cleanupPlanElevateRetry,
  cleanupPlanManualRelease,
  cleanupPlanManualReleasePlan,
  type ManualReleasePlan,
  cleanupPlanBlockedBatch,
  cleanupPlanBlockedBatchPlan,
  cleanupPlanReleaseAndRetry,
  cleanupPlanRetryKeyAdmin,
  type BlockedItem,
  type BlockedSummary,
  type ElevateReceipt,
  type ManualItem,
  type BlockedBatch,
  type BlockedBatchPlan,
  cleanupPlanSave,
  cleanupPlanChangeKeys,
  cleanupPlanSetEnabled,
  folderKey,
  formatBytes,
  isElevated,
  isRuleBatch,
  largeFilesOpenDir,

  type CleanupActions,
  type CleanupFolderHistory,
  type CleanupPendingBatch,
  type CleanupPlan,
  type CleanupPlanTarget,
  type CleanupRun,
  type JunkLeftover,
  type Preflight,
  type RunNowPreview,
} from "@/bridge/tauri";

const DAY_KEYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"] as const;
type DayKey = (typeof DAY_KEYS)[number];

/** 与后端 `ELEVATE_MANUAL_AFTER` 同一口径：试满这么多次没成，就别再给「再试」。 */
const ELEV_MANUAL_AFTER = 2;

const ACTION_KEYS = [
  "temp_files",
  "recycle_bin",
  "thumbnail_cache",
  "system_junk",
  "wsl_compact",
] as const;

const EMPTY_ACTIONS: CleanupActions = {
  temp_files: false,
  recycle_bin: false,
  thumbnail_cache: false,
  system_junk: false,
  wsl_compact: false,
};

interface Draft {
  id: string;
  name: string;
  time: string;
  days: DayKey[];
  actions: CleanupActions;
  /** 门槛按 MB 输入，0 表示不设。存盘前换成字节。 */
  minMb: string;
  notify: boolean;
  /** 到点只测算、不删除。新计划默认开，关掉才是真删。 */
  dryRun: boolean;
  /** 点名的目录：只清其中 N 天以上没动过的文件。 */
  targets: CleanupPlanTarget[];
  /** 复核窗口（分钟）：带目录目标的计划到点先备批、留这么久可撤销；0 = 直接执行。 */
  reviewMin: string;
  /** 系统占用清到哪一档（safe / safe_careful）与点名不动的项。 */
  junkScope: string;
  junkExclude: string[];
}

function emptyDraft(): Draft {
  return {
    id: "",
    name: "",
    time: "03:30",
    days: [],
    actions: { ...EMPTY_ACTIONS },
    minMb: "0",
    notify: true,
    dryRun: true,
    targets: [],
    reviewMin: "10",
    junkScope: "safe",
    junkExclude: [],
  };
}

function draftOf(plan: CleanupPlan): Draft {
  return {
    id: plan.id,
    name: plan.name,
    time: plan.time,
    days: plan.days.filter((d): d is DayKey =>
      (DAY_KEYS as readonly string[]).includes(d),
    ),
    actions: { ...plan.actions },
    minMb: plan.min_bytes > 0 ? String(Math.round(plan.min_bytes / (1024 * 1024))) : "0",
    notify: plan.notify,
    dryRun: plan.dry_run,
    targets: (plan.targets ?? []).map((target) => ({ ...target })),
    reviewMin: String(plan.review_minutes ?? 10),
    junkScope: plan.junk_scope ?? "safe",
    junkExclude: plan.junk_exclude ?? [],
  };
}

/**
 * 这条计划到点**实际会怎么动**，一句话说完。
 *
 * 配置值是四个独立的开关（启用、试运行、门槛、复核），用户要在徽标里自己拼出
 * 「到底会不会删」。结论由后端 `runs_as` 一处判定，这里只负责把它说成人话：
 * 前端再算一遍就会和后端兜底规则（dry_run 缺字段为 true）对不上。
 */
function runsAsLine(
  plan: CleanupPlan,
  t: (key: string, vars?: Record<string, unknown>) => string,
  formatBytes: (bytes: number) => string,
): string {
  const review =
    (plan.targets?.length ?? 0) > 0 && (plan.review_minutes ?? 0) > 0
      ? t("tools.cpRunsReview", { minutes: plan.review_minutes })
      : "";
  switch (plan.runs_as) {
    case "off":
      return t("tools.cpRunsOff");
    case "dry":
      return t("tools.cpRunsDry");
    case "gated":
      return t("tools.cpRunsGated", { size: formatBytes(plan.min_bytes) }) + review;
    default:
      return t("tools.cpRunsLive") + review;
  }
}

function stamp(unix: number): string {
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(
    d.getMinutes(),
  )}`;
}

/** 只到天：`MM-DD`。「自什么时候起开始记」不需要时分。 */
function dayStamp(unix: number): string {
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/**
 * 这条计划过去这些天**到点跑成了什么**。
 *
 * `runsAsLine` 说的是预期（到点会不会删），这里说的是事实。三种「没删」在旧读数里
 * 长得一样——被门槛挡住、在试运行、动作失败——而处理方式完全不同：门槛挡住了要调
 * 门槛，试运行是用户自己的选择，失败要去修。所以这里必须分开数，并且各自给出口。
 *
 * 窗口没覆盖满时不许念「过去 30 天」：台账里最早一条是什么时候，就从那时说起。
 */
function PlanReceiptLine({
  receipt,
  t,
  formatBytes,
  onTune,
  onGoLog,
  onRunLeft,
  onElevate,
}: {
  receipt: PlanReceipt;
  t: (key: string, vars?: Record<string, unknown>) => string;
  formatBytes: (bytes: number) => string;
  onTune: () => void;
  onGoLog?: () => void;
  onRunLeft?: () => void;
  onElevate?: () => void;
}) {
  // 被挡的那几项说人话：键名不是给用户看的；目录键至少把路径露出来。
  const blockedKeys = (keys: string[]) =>
    keys
      .slice(0, 3)
      .map((id) => {
        const label = JUNK_LABEL[id];
        if (label) return t(`tools.${label}`);
        return id.startsWith("folder:") ? id.slice(7) : id;
      })
      .join(" · ");
  const head = receipt.covered
    ? t("tools.cpRcRounds", { days: receipt.days, n: receipt.rounds })
    : receipt.since
      ? t("tools.cpRcSince", { at: dayStamp(receipt.since), n: receipt.rounds })
      : t("tools.cpRcNone");
  // 断点之后补过的那几项不再算欠：中断是历史事实，补做是还账。
  const brk = receipt.last_break;
  const brkLive = brk && brk.planned > 0 && brk.left.length > 0 ? brk : null;
  const brkPending = brkLive
    ? brkLive.left.filter((key) => !(brkLive.settled ?? []).includes(key))
    : [];
  const brkFixable = brkPending.filter((key) => !key.startsWith("folder:"));

  return (
    <div
      className="flex flex-wrap items-center gap-x-2 gap-y-1 text-caption"
      data-plan-receipt={receipt.rounds}
      data-plan-receipt-covered={receipt.covered ? "1" : "0"}
    >
      <span className={receipt.rounds > 0 ? "text-tertiary" : "text-secondary"}>
        {head}
      </span>
      {receipt.live > 0 && (
        <span className="text-tertiary" data-plan-receipt-live={receipt.live}>
          {t("tools.cpRcLive", {
            n: receipt.live,
            size: formatBytes(receipt.freed_bytes),
          })}
        </span>
      )}
      {receipt.gated > 0 && (
        <button
          className="btn-ghost btn-sm"
          onClick={onTune}
          data-plan-receipt-gated={receipt.gated}
        >
          {t("tools.cpRcGated", { n: receipt.gated })}
        </button>
      )}
      {receipt.dry > 0 && (
        <span className="text-tertiary">{t("tools.cpRcDry", { n: receipt.dry })}</span>
      )}
      {receipt.interrupted > 0 && (
        <span className="text-warning" data-plan-receipt-interrupted={receipt.interrupted}>
          {t("tools.cpRcInterrupted", { n: receipt.interrupted })}
        </span>
      )}
      {receipt.interrupt_verdict === "repeat" && (
        <span
          className="text-warning"
          data-plan-receipt-broken={receipt.interrupt_streak}
        >
          {t("tools.cpRcBrokenRepeat", { times: receipt.interrupt_streak })}
        </span>
      )}
      {receipt.blocked?.rounds > 1 &&
        (receipt.blocked.admin.length > 0 ? (
          // 反复被同一批权限挡住时，「上一轮还剩几项」是句常驻提示；连着第 N 轮才说明
          // 这是每跑到点都白跑一趟——把数摆出来，并在原地给提权入口。
          <button
            className="btn-ghost btn-sm text-warning"
            onClick={onElevate}
            title={t("tools.cpLeftoverElevate")}
            data-plan-receipt-blocked={receipt.blocked.rounds}
            data-plan-receipt-blocked-by="admin"
          >
            {t("tools.cpRcBlockedAdmin", {
              n: receipt.blocked.rounds,
              keys: blockedKeys(receipt.blocked.admin),
            })}
          </button>
        ) : (
          <span
            className="text-warning"
            data-plan-receipt-blocked={receipt.blocked.rounds}
            data-plan-receipt-blocked-by="held"
          >
            {t("tools.cpRcBlockedHeld", {
              n: receipt.blocked.rounds,
              keys: blockedKeys(receipt.blocked.withheld),
            })}
          </span>
        ))}
      {receipt.topup_answer &&
        (() => {
          // 提权补清要认账：「点了提权之后到底清掉了什么」没答案，下次还是没人点。
          // 一项都没清掉也是结论——那说明不是权限不够，是别的东西挡着。
          const ans = receipt.topup_answer;
          const nothing = ans.planned > 0 && ans.cleared.length === 0;
          return (
            <>
              <span
                className={nothing ? "text-warning" : "text-tertiary"}
                title={ans.note || undefined}
                data-plan-topup-answer={ans.cleared.length}
                data-plan-topup-planned={ans.planned}
                data-plan-topup-nothing={nothing ? "1" : "0"}
              >
                {nothing
                  ? t("tools.cpTopupNothing", {
                      at: dayStamp(ans.at),
                      keys: blockedKeys(ans.still),
                    })
                  : t("tools.cpTopupCleared", {
                      at: dayStamp(ans.at),
                      n: ans.cleared.length,
                      keys: blockedKeys(ans.cleared),
                    })}
              </span>
              {ans.cleared.length > 0 && ans.still.length > 0 && (
                <span
                  className="text-warning"
                  data-plan-topup-still={ans.still.length}
                >
                  {t("tools.cpTopupStill", { n: ans.still.length })}
                </span>
              )}
              {ans.held.length > 0 && (
                <span className="text-tertiary" data-plan-topup-held={ans.held.length}>
                  {t("tools.cpTopupHeld", { n: ans.held.length })}
                </span>
              )}
            </>
          );
        })()}
      {brkLive && brkPending.length > 0 && (
        <span className="text-tertiary" data-plan-receipt-left={brkPending.length}>
          {t("tools.cpRcBreakLeft", {
            at: dayStamp(brkLive.at),
            done: brkLive.done.length,
            planned: brkLive.planned,
            left: brkPending.length,
          })}
        </span>
      )}
      {brkLive && brkPending.length === 0 && brkLive.settled_at ? (
        <span className="text-success" data-plan-receipt-settled={brkLive.settled.length}>
          {t("tools.cpRcBreakSettled", {
            at: dayStamp(brkLive.at),
            n: brkLive.settled.length,
            when: dayStamp(brkLive.settled_at),
          })}
        </span>
      ) : null}
      {onRunLeft && brkFixable.length > 0 && (
        // 只剩固定动作时才给这个出口：目录目标那部分要走复核窗口，不能从这儿绕过去。
        <button
          className="btn-ghost btn-sm"
          onClick={onRunLeft}
          data-plan-receipt-left-run={brkFixable.length}
        >
          {t("tools.cpRcRunLeft", { n: brkFixable.length })}
        </button>
      )}
      {receipt.topup_runs > 0 && (
        // 补做不是「到点跑成」：单列一档，免得「到点跑成 5 次」被补做凑数。
        <span
          className="text-tertiary"
          data-plan-receipt-topup={receipt.topup_runs}
          title={t("tools.cpRcTopupHint")}
        >
          {t("tools.cpRcTopup", {
            n: receipt.topup_runs,
            size: formatBytes(receipt.topup_bytes),
          })}
        </span>
      )}
      {receipt.failed > 0 && (
        <span className="text-danger" data-plan-receipt-failed={receipt.failed}>
          {t("tools.cpRcFailed", { n: receipt.failed })}
        </span>
      )}
      {onGoLog && (
        <button className="btn-ghost btn-sm" onClick={onGoLog} data-plan-receipt-log>
          {t("tools.cpRcLog")}
        </button>
      )}
    </div>
  );
}

/**
 * 上次处置的**回执**：从哪天起在等，第一轮到点跑成了什么。
 *
 * 与上面的 `PlanReceiptLine`（过去 30 天的账）分工：那边回答「这一个月跑成几次」，
 * 这里只回答「我上次改的那一下生效了没有」。没有这一行，按完「按建议改」到下一轮
 * 到点之间是黑的——计划行只会重报「配了没跑」，用户以为按钮没生效又去点一遍。
 *
 * 等待窗口由后端按计划自己的周期算（每天 30 小时 / 每周 174 小时），界面不判。
 */
function PlanWatchLine({
  watch,
  t,
  formatBytes,
  onRun,
  onEdit,
  onOff,
  onGoLog,
}: {
  watch: PlanWatch;
  t: (key: string, vars?: Record<string, unknown>) => string;
  formatBytes: (bytes: number) => string;
  onRun: () => void;
  onEdit: () => void;
  onOff: () => void;
  onGoLog?: () => void;
}) {
  // 语气由后端按回执刻度给，计划页不再自己配色。
  const tone = toneClass(watch.tone);
  // 句子由后端选（`core::say`），计划页只按语言格式化参数——四档各说哪一句
  // 不再是这里的一条三元链。
  const head = sayText(watch.say, t, { date: dayStamp, bytes: formatBytes });

  return (
    <div
      className="flex flex-wrap items-center gap-x-2 gap-y-1 text-caption"
      data-plan-watch={watch.outcome}
      data-plan-watch-action={watch.action}
      data-plan-watch-since={watch.since}
    >
      <span className={tone}>{head}</span>
      {watch.outcome === "fired_fail" && watch.note && (
        <span className="text-tertiary" data-plan-watch-note>
          {t("tools.cpWatchNote", { note: watch.note })}
        </span>
      )}
      {watch.actions.includes("run_now") && (
        <button className="btn-ghost btn-sm" onClick={onRun} data-plan-watch-run>
          {t("tools.cpWatchRun")}
        </button>
      )}
      {watch.actions.includes("edit") && (
        <button className="btn-ghost btn-sm" onClick={onEdit} data-plan-watch-edit>
          {t("tools.cpWatchEdit")}
        </button>
      )}
      {watch.actions.includes("go_log") && onGoLog && (
        <button className="btn-ghost btn-sm" onClick={onGoLog} data-plan-watch-log>
          {t("tools.cpWatchLog")}
        </button>
      )}
      {watch.actions.includes("off") && (
        <button className="btn-ghost btn-sm" onClick={onOff} data-plan-watch-off>
          {t("tools.cpWatchOff")}
        </button>
      )}
    </div>
  );
}

/**
 * 一次计划配置改动的账：改了哪几项、改前每轮清多少、改完跑成什么样。
 *
 * 与上面的处置回执接在同一条线上：回执只说到第一轮「没生效」，这一行接下去说
 * 「后来几轮加起来到底怎么样」；说不认就给一个退回去的出口——包括连弱三轮时
 * 后台已经替你退过的那次（那时只报账，不再给按钮）。
 */
function PlanTrialLine({
  trial,
  t,
  onRevert,
  disabled,
}: {
  trial: PlanTrialOutcome;
  t: (key: string, vars?: Record<string, unknown>) => string;
  onRevert: () => void;
  disabled: boolean;
}) {
  const keys = trial.changed
    .map((key) => t(`tools.cpTrialKey_${key}`))
    .join(t("tools.cpTrialKeyJoin"));
  const tone =
    trial.rolled_back_at > 0
      ? "text-tertiary"
      : trial.verdict === "worse"
        ? "text-warning"
        : trial.verdict === "better"
          ? "text-success"
          : "text-secondary";

  return (
    <div
      className="flex flex-wrap items-center gap-x-2 gap-y-1 text-caption"
      data-plan-trial={trial.verdict}
      data-plan-trial-plan={trial.plan_id}
      data-plan-trial-changed={trial.changed.join(",")}
      data-plan-trial-rolled={trial.rolled_back_at}
    >
      <span className={tone}>
        {trial.rolled_back_at > 0
          ? t("tools.cpTrialRolledBack", {
              runs: trial.rollback_runs,
              size: formatBytes(trial.rollback_bytes),
            })
          : t("tools.cpTrialLine", {
              when: dayStamp(trial.at),
              keys,
              runs: trial.new_runs,
              size: formatBytes(trial.new_bytes),
              before:
                trial.before_runs > 0
                  ? formatBytes(trial.before_avg)
                  : t("tools.cpTrialNoBaseline"),
            })}
      </span>
      {trial.rolled_back_at === 0 && (
        <span className="text-tertiary">{t(`tools.cpTrialVerdict_${trial.verdict}`)}</span>
      )}
      {trial.rolled_back_at === 0 && trial.verdict === "worse" && (
        <button
          className="btn-ghost btn-sm"
          onClick={onRevert}
          disabled={disabled}
          data-plan-trial-revert
        >
          {t("tools.cpTrialRevert")}
        </button>
      )}
    </div>
  );
}

/**
 * 「没清到的那几项」逐项交代：差什么、谁占着、下一步点哪儿。
 *
 * 出口必须按病根给，不能给一个对什么都按下去都一样的「再试一次」：被占用时提权
 * 没有用（另一个进程握着句柄），没权限时问占用者只会拿到空列表——那空列表会被
 * 读成「没人占着」，正好把人支去猜。所以「查是谁占着」这一路只在被占用时走。
 */
function BlockedItems({
  plan,
  disabled,
  onDone,
}: {
  plan: CleanupPlan;
  disabled: boolean;
  onDone: () => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [items, setItems] = useState<BlockedItem[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [lines, setLines] = useState<Record<string, { ok: boolean; text: string }>>({});

  const load = useCallback(async () => {
    try {
      setItems(await cleanupPlanBlockedItems(plan.id));
    } catch {
      setItems([]);
    }
  }, [plan.id]);

  useEffect(() => {
    setOpen(false);
    setItems(null);
    setLines({});
  }, [plan.id]);

  const toggle = async () => {
    if (!open && items === null) await load();
    setOpen((v) => !v);
  };

  /** 先结束占用再重试：这一类的出口，提权对它没有用。 */
  const release = async (item: BlockedItem) => {
    setBusy(item.key);
    try {
      const out = await cleanupPlanReleaseAndRetry(item.key);
      const parts: string[] = [];
      if (out.ended.length > 0) parts.push(t("tools.ftEnded", { list: out.ended.join("、") }));
      if (out.stuck.length > 0) parts.push(t("tools.ftStuck", { list: out.stuck.join("、") }));
      if (out.left.length > 0)
        parts.push(t("tools.ftLeftHolders", { list: out.left.join("、") }));
      parts.push(
        out.ok
          ? t("tools.ftRetryOk", { size: formatBytes(out.freed_bytes) })
          : t("tools.ftRetryFail", { note: out.note }),
      );
      setLines((p) => ({ ...p, [item.key]: { ok: out.ok, text: parts.join(" ") } }));
      await load();
      onDone();
    } catch (err) {
      setLines((p) => ({ ...p, [item.key]: { ok: false, text: String(err) } }));
    } finally {
      setBusy(null);
    }
  };

  const admin = async (item: BlockedItem) => {
    setBusy(item.key);
    try {
      const out = await cleanupPlanRetryKeyAdmin(item.key);
      setLines((p) => ({
        ...p,
        [item.key]: out.elevated
          ? { ok: true, text: t("tools.ftRetryElevated") }
          : { ok: false, text: t("tools.ftRetryDenied") },
      }));
      if (out.elevated) onDone();
    } catch (err) {
      setLines((p) => ({ ...p, [item.key]: { ok: false, text: String(err) } }));
    } finally {
      setBusy(null);
    }
  };

  const nameOf = (key: string) => blockedName(key, t);

  return (
    <div className="mt-2" data-plan-blocked-items={plan.id}>
      <button
        className="btn-ghost btn-sm"
        onClick={() => void toggle()}
        disabled={busy !== null}
        data-plan-blocked-toggle={open ? "1" : "0"}
      >
        {open ? t("tools.cpBlockedHide") : t("tools.cpBlockedShow")}
      </button>
      {open && (
        <div className="mt-1 flex flex-col gap-1">
          {(items ?? []).map((item) => {
            const line = lines[item.key];
            const busyHere = busy === item.key;
            return (
              <div
                key={`${item.side}-${item.key}`}
                className="flex flex-wrap items-baseline gap-x-3 gap-y-1 border-b border-border/60 py-1 last:border-b-0"
                data-plan-blocked-key={item.key}
                data-plan-blocked-cause={item.cause}
                data-plan-blocked-cleared={item.cleared_at}
              >
                <span className="min-w-0 flex-1 truncate text-footnote text-primary">
                  {nameOf(item.key)}
                </span>
                <span
                  className="text-caption text-secondary"
                  data-plan-blocked-label={item.cause}
                  title={item.note}
                >
                  {t(`tools.cpBlockedCause_${item.cause}`)}
                </span>
                <span className="text-caption text-tertiary">
                  {item.cleared_at > 0
                    ? ""
                    : item.cause === "held"
                      ? ""
                      : item.holders.length > 0
                        ? t("tools.cpBlockedHolders", { list: item.holders.join("、") })
                        : item.has_path
                          ? t("tools.ftNoHolders")
                          : t("tools.cpBlockedNoPath")}
                </span>
                <span className="flex items-center gap-2">
                  {item.cleared_at > 0 && (
                    <span className="text-caption text-success" data-plan-blocked-settled={item.key}>
                      {t("tools.cpSettled")}
                    </span>
                  )}
                  {item.cleared_at === 0 && item.cause === "locked" && item.has_path && (
                    <button
                      className="btn btn-secondary btn-sm"
                      data-plan-blocked-release={item.key}
                      disabled={busy !== null || disabled}
                      onClick={() => void release(item)}
                    >
                      {busyHere && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                      {t("tools.cpBlockedRelease")}
                    </button>
                  )}
                  {item.cleared_at === 0 && item.cause === "denied" && (
                    <button
                      className="btn btn-secondary btn-sm"
                      data-plan-blocked-admin={item.key}
                      disabled={busy !== null || disabled}
                      onClick={() => void admin(item)}
                    >
                      {busyHere && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                      {t("tools.cpBlockedAdmin")}
                    </button>
                  )}
                </span>
                {line && (
                  <div
                    className={`w-full text-caption ${line.ok ? "text-success" : "text-warning"}`}
                    data-plan-blocked-result={item.key}
                  >
                    {line.text}
                  </div>
                )}
              </div>
            );
          })}
          {items !== null && items.length === 0 && (
            <div className="text-caption text-tertiary">{t("tools.cpBlockedEmpty")}</div>
          )}
        </div>
      )}
    </div>
  );
}

/** 一项的人话名字。单条清单与跨计划汇总用同一份：两处各译一遍，总有一边先漏。 */
function blockedName(key: string, t: (k: string) => string): string {
  return t(`tools.${JUNK_LABEL[key] ?? "sysJunkUnknown"}`);
}

/**
 * 所有计划「现在还没清掉」的项：一句话在前，逐项在后。
 *
 * 单条计划的清单只能回答「这条计划卡在哪」；计划一多，要不要现在动手就得
 * 一条一条点开才知道。已经补清过的单独说一句（另有 N 项），不撑数也不催。
 */
function BlockedSummaryBar({
  sum,
  onGo,
  onDone,
}: {
  sum: BlockedSummary;
  onGo: (planId: string) => void;
  onDone: () => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [lines, setLines] = useState<Record<string, { ok: boolean; text: string }>>({});
  /** 待确认的那一次批量：先把要结束的进程摊开，用户点头才动手。 */
  const [pending, setPending] = useState<BlockedBatchPlan | null>(null);
  if (sum.total === 0 && sum.settled === 0) return null;

  /**
   * 两档能一处处置：被占用（结束占用）、没权限（一次提权把这一档全带进去）。
   *
   * 没权限那档原来被否掉，理由是「提权一次只能带一项」——那是当时的实现限制，
   * 不是 UAC 的限制。现在一次 UAC 带多项。其余四档没有可执行动作，不摆假出口。
   */
  const batchable = (cause: string) => cause === "locked" || cause === "denied";

  /**
   * 点「一并处置」先问一句「会结束谁」。
   *
   * 结束进程可能弄丢别人没保存的东西。单条处置时用户看得见「占着它的是 chrome.exe」，
   * 批量时只剩一个数字——那就把数字摊回成进程名，用户点头再动。
   */
  const ask = async (cause: string) => {
    // 没权限这一档没有进程要结束：不必多问一步，直接交给提权链路。
    if (cause === "denied") {
      await batch(cause);
      return;
    }
    setBusy(cause);
    setPending(null);
    try {
      const plan = await cleanupPlanBlockedBatchPlan(cause);
      // 没有要结束的进程：不必多问一步，直接处置。
      if (plan.holders.length === 0) {
        setBusy(null);
        await batch(cause);
        return;
      }
      setPending(plan);
    } catch (err) {
      setLines((p) => ({ ...p, [cause]: { ok: false, text: String(err) } }));
    } finally {
      setBusy(null);
    }
  };

  const batch = async (cause: string) => {
    setBusy(cause);
    try {
      const out: BlockedBatch = await cleanupPlanBlockedBatch(cause);
      if (out.elevating) {
        setLines((p) => ({
          ...p,
          [cause]: { ok: true, text: t("tools.cpBatchElevating", { n: out.tried }) },
        }));
        return;
      }
      const parts: string[] = [];
      if (out.ended.length > 0)
        parts.push(t("tools.cpBatchEnded", { list: out.ended.join("、") }));
      parts.push(
        t("tools.cpBatchDone", {
          tried: out.tried,
          ok: out.ok,
          failed: out.failed,
          size: formatBytes(out.freed_bytes),
        }),
      );
      if (out.skipped > 0) parts.push(t("tools.cpBatchSkipped", { n: out.skipped }));
      if (out.more > 0) parts.push(t("tools.cpBatchMore", { n: out.more }));
      setLines((p) => ({
        ...p,
        [cause]: { ok: out.failed === 0 && out.ok > 0, text: parts.join(" ") },
      }));
    } catch (err) {
      setLines((p) => ({ ...p, [cause]: { ok: false, text: String(err) } }));
    } finally {
      setBusy(null);
      onDone();
    }
  };
  return (
    <div
      className="border-b border-border/60 px-4 py-2"
      data-plan-blocked-sum={sum.total}
      data-plan-blocked-sum-plans={sum.plans}
      data-plan-blocked-sum-settled={sum.settled}
    >
      <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
        {sum.total > 0 && (
          <span className="text-caption text-secondary" data-plan-blocked-sum-head>
            {t("tools.cpSumOpen", { n: sum.total })}
          </span>
        )}
        {sum.total > 0 && sum.plans > 1 && (
          <span className="text-caption text-tertiary" data-plan-blocked-sum-plans-line>
            {t("tools.cpSumPlans", { n: sum.plans })}
          </span>
        )}
        {sum.total > 0 &&
          sum.counts
            .filter((c) => c.n > 0)
            .map((c) => (
              <span
                key={c.cause}
                className="inline-flex items-baseline gap-1 text-caption text-tertiary"
                data-plan-blocked-sum-cause={c.cause}
                data-plan-blocked-sum-cause-n={c.n}
              >
                {t(`tools.cpBlockedCause_${c.cause}`)} {c.n}
                {batchable(c.cause) && (
                  <button
                    className="btn-ghost btn-sm"
                    data-plan-blocked-sum-batch={c.cause}
                    disabled={busy !== null}
                    onClick={() => void ask(c.cause)}
                  >
                    {busy === c.cause && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                    {t("tools.cpBatchGo", { n: c.n })}
                  </button>
                )}
              </span>
            ))}
        {sum.settled > 0 && (
          <span className="text-caption text-success" data-plan-blocked-sum-settled-line>
            {t("tools.cpSumSettled", { n: sum.settled })}
          </span>
        )}
        {Object.entries(lines).map(([cause, line]) => (
          <span
            key={`line-${cause}`}
            className={`text-caption ${line.ok ? "text-success" : "text-warning"}`}
            data-plan-blocked-sum-batch-done={cause}
          >
            {line.text}
          </span>
        ))}
        {sum.total > 0 && (
          <button
            className="btn-ghost btn-sm"
            onClick={() => setOpen((v) => !v)}
            data-plan-blocked-sum-toggle={open ? "1" : "0"}
          >
            {open ? t("tools.cpBlockedHide") : t("tools.cpBlockedShow")}
          </button>
        )}
      </div>
      {pending && (
        <div
          className="mt-1 flex flex-wrap items-baseline gap-x-3 gap-y-1 border-t border-border/60 pt-1"
          data-plan-blocked-sum-batch-plan={pending.cause}
        >
          <span className="text-caption text-secondary" data-plan-blocked-sum-batch-items={pending.items}>
            {t("tools.cpBatchPlan", { n: pending.items, list: pending.holders.join("、") })}
          </span>
          {pending.kept.length > 0 && (
            <span className="text-caption text-warning" data-plan-blocked-sum-batch-kept={pending.kept.length}>
              {t("tools.cpBatchKept", { list: pending.kept.join("、") })}
            </span>
          )}
          <button
            className="btn btn-secondary btn-sm"
            data-plan-blocked-sum-batch-confirm={pending.cause}
            disabled={busy !== null}
            onClick={() => {
              const cause = pending.cause;
              setPending(null);
              void batch(cause);
            }}
          >
            {t("tools.cpBatchConfirm")}
          </button>
          <button
            className="btn-ghost btn-sm"
            data-plan-blocked-sum-batch-cancel={pending.cause}
            onClick={() => setPending(null)}
          >
            {t("tools.cpBatchCancel")}
          </button>
        </div>
      )}
      {open && sum.total > 0 && (
        <div className="mt-1 flex flex-col gap-1">
          {sum.rows.map((row) => (
            <div
              key={`${row.plan_id}-${row.key}-${row.cause}`}
              className="flex flex-wrap items-baseline gap-x-3 gap-y-1 border-b border-border/60 py-1 last:border-b-0"
              data-plan-blocked-sum-row={row.key}
              data-plan-blocked-sum-plan={row.plan_id}
              data-plan-blocked-sum-row-cause={row.cause}
            >
              <span className="min-w-0 flex-1 truncate text-footnote text-primary">
                {row.plan_name || row.plan_id} · {blockedName(row.key, t)}
              </span>
              <span className="text-caption text-secondary">
                {t(`tools.cpBlockedCause_${row.cause}`)}
              </span>
              <button
                className="btn-ghost btn-sm"
                onClick={() => onGo(row.plan_id)}
                data-plan-blocked-sum-go={row.plan_id}
              >
                {t("tools.cpSumGo")}
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

/**
 * 上一轮没清到的项分成两类：提权能解决的和必须有人看着的。
 *
 * 两类出口不同，所以不能压成一个数字——「还差 5 项」既可能是差一个管理员，
 * 也可能是差一次人工确认，混着说等于没说。
 */
function leftoverOf(run: CleanupRun | null): {
  admin: string[];
  held: string[];
  total: number;
} {
  const left: JunkLeftover | undefined = run?.leftover;
  const admin = left?.skipped_admin ?? [];
  const held = left?.withheld ?? [];
  // 试运行什么都没打算动，不该在计划行上挂一条「没清到」。
  if (run?.dry_run) return { admin: [], held: [], total: 0 };
  return { admin, held, total: admin.length + held.length };
}

/**
 * 清理计划：按「星期 + 时刻」跑一组清理动作。
 *
 * 规则页管的是阈值（回收站超过 5 GB 就提醒），这里管的是时间（每周一 03:30
 * 清临时文件与缩略图）。计划只复用已有的三个清理模块，自己不实现删除；
 * 每个计划都能先试运行，试运行只统计不删。
 */
export function CleanupPlanView({
  onBack,
  onGoLog,
}: {
  onBack: () => void;
  onGoLog?: () => void;
}) {
  const { t } = useTranslation();
  const [plans, setPlans] = useState<CleanupPlan[] | null>(null);
  const [history, setHistory] = useState<CleanupRun[]>([]);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  /** 这次保存算不算改动：behavior = 建了对照试验；cosmetic = 只换了说法；none = 没变。 */
  const [savedNote, setSavedNote] = useState<{
    kind: "behavior" | "cosmetic" | "none";
    text: string;
  } | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [stats, setStats] = useState<CleanupStats | null>(null);
  /** 手工粘贴的目录路径；大文件页的树是另一条入口，两条都通到同一份 targets。 */
  const [targetInput, setTargetInput] = useState("");
  /** 备好、等确认的目录清理。窗口一过，后端会自己执行。 */
  const [pending, setPending] = useState<CleanupPendingBatch[]>([]);
  /** 每秒走一次的钟，只用来刷倒计时文字。 */
  const [clock, setClock] = useState(() => Date.now());
  /** 系统占用含谨慎档时的手动执行确认：非空就是等用户点头。 */
  const [planConfirm, setPlanConfirm] = useState<{ plan: CleanupPlan; preview: RunNowPreview } | null>(null);
  /** 这一轮的账单：非空就是单子摊开着，等用户核对完再决定跑不跑。 */
  const [sheet, setSheet] = useState<{ plan: CleanupPlan; data: Preflight } | null>(null);
  // 排除规则改动后让清单卡重读：删掉一条规则，预演单与清单必须同时变。
  const [skipTick, setSkipTick] = useState(0);
  /** 目录目标近 90 天的成效：配了计划却一直没回收到东西，要能一眼看见。 */
  const [rollup, setRollup] = useState<Record<string, CleanupFolderHistory>>({});
  /** 每条计划过去 30 天到点跑成了什么：配置说的是预期，这里说的是事实。 */
  const [receipts, setReceipts] = useState<Record<string, PlanReceipt>>({});
  /** 跨计划的「现在还有多少项没清」：单条计划回答不了这个问题。 */
  const [blockedSum, setBlockedSum] = useState<BlockedSummary | null>(null);
  /** 管理员那一份处理完留下的回执：它没法回话，只能靠这份说清成没成。 */
  const [elevReceipt, setElevReceipt] = useState<ElevateReceipt | null>(null);
  /** 待确认的「结束占用」：会结束浏览器 / 编辑器时先停在这里等用户点头。 */
  const [releaseConfirm, setReleaseConfirm] = useState<ManualReleasePlan | null>(null);
  /** 每条处置过的计划：上次改的那一下到底生效了没有。 */
  const [watches, setWatches] = useState<Record<string, PlanWatch>>({});
  const [trials, setTrials] = useState<Record<string, PlanTrialOutcome>>({});
  /** 当前进程有没有管理员权限：决定「补清」是直接点还是先提权重开。 */
  const [elevated, setElevated] = useState(false);

  const load = useCallback(async () => {
    setFailure(null);
    try {
      const [list, runs, aggregate, waiting, folders, receipts, watches, trialRows, blocked] =
        await Promise.all([
        cleanupPlanList(),
        cleanupPlanHistory(),
        cleanupPlanStats(30),
        cleanupPlanPending(),
        cleanupFolderRollup(90).catch(() => [] as CleanupFolderHistory[]),
        cleanupPlanReceipts(30).catch(() => [] as PlanReceipt[]),
        cleanupPlanWatches().catch(() => [] as PlanWatch[]),
        cleanupPlanTrials().catch(() => [] as PlanTrialOutcome[]),
        cleanupPlanBlockedSummary().catch(() => null),
      ]);
      setBlockedSum(blocked);
      setPlans(list);
      setHistory(runs);
      setStats(aggregate);
      setPending(waiting);
      const byPath: Record<string, CleanupFolderHistory> = {};
      for (const row of folders) byPath[folderKey(row.path)] = row;
      setRollup(byPath);
      const byPlan: Record<string, PlanReceipt> = {};
      for (const row of receipts) byPlan[row.plan_id] = row;
      setReceipts(byPlan);
      const watchByPlan: Record<string, PlanWatch> = {};
      for (const row of watches) watchByPlan[row.plan_id] = row;
      setWatches(watchByPlan);
      // 一条计划只挂最近那次改动：更早的已经被更晚的改动作废，摆出来只会让人
      // 以为「改过两次、要退两次」。
      const trialByPlan: Record<string, PlanTrialOutcome> = {};
      for (const row of trialRows) {
        if (!trialByPlan[row.plan_id] || trialByPlan[row.plan_id].at < row.at) {
          trialByPlan[row.plan_id] = row;
        }
      }
      setTrials(trialByPlan);
    } catch (err) {
      setFailure(String(err));
      setPlans([]);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    isElevated()
      .then(setElevated)
      .catch(() => setElevated(false));
  }, []);

  // 回执读到即消费，所以只在进页面时取一次；并进 load() 会在每次动作后自己消失，
  // 用户还没看清就没了。
  useEffect(() => {
    cleanupPlanElevateReceipt()
      .then(setElevReceipt)
      .catch(() => setElevReceipt(null));
  }, []);

  /** 回执上「再试这 N 项」：只重做回执里没成、且还没试满次数的那些键。 */
  const retryElevated = useCallback(async () => {
    if (!elevReceipt) return;
    const keys = elevReceipt.rows
      .filter((r) => !r.ok && r.attempts < ELEV_MANUAL_AFTER)
      .map((r) => r.key);
    if (keys.length === 0) return;
    setBusy("elev:retry");
    setFailure(null);
    try {
      const out = await cleanupPlanElevateRetry(keys);
      const manual = out.manual.length;
      setMessage(
        out.elevating
          ? t("tools.cpElevRetryElevating", { n: out.tried })
          : [
              t("tools.cpElevRetryDone", {
                ok: out.ok,
                fail: out.failed,
                size: formatBytes(out.freed_bytes),
              }),
              // 这一轮里被闸挡下来的项要跟着说一句，不然用户只看到「没成」，
              // 不知道还有几项已经不该再按了。
              manual > 0 ? t("tools.cpElevRetryManual", { n: manual }) : "",
            ]
              .filter(Boolean)
              .join(" "),
      );
      setElevReceipt(null);
      await load();
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  }, [elevReceipt, load, t]);

  /** 真正去结束占用并重试：真结束掉占用者才算换办法，失败史作废。 */
  const releaseNow = useCallback(
    async (key: string) => {
      setBusy(`elev:manual:${key}`);
      setFailure(null);
      try {
        const out = await cleanupPlanManualRelease(key);
        const parts: string[] = [];
        if (out.ended.length > 0)
          parts.push(t("tools.cpBatchEnded", { list: out.ended.join("、") }));
        if (out.stuck.length > 0)
          parts.push(t("tools.ftStuck", { list: out.stuck.join("、") }));
        parts.push(
          out.ok
            ? t("tools.cpElevManualReleasedOk", { size: formatBytes(out.freed_bytes) })
            : t("tools.cpElevManualReleasedFail"),
        );
        setMessage(parts.join(" "));
        setElevReceipt(null);
        await load();
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(null);
      }
    },
    [load, t],
  );

  /** 点「结束占用」时先问一句：会结束浏览器 / 编辑器就先告知，其余直接做。 */
  const askReleaseManual = useCallback(
    async (m: ManualItem) => {
      setFailure(null);
      setReleaseConfirm(null);
      try {
        const plan = await cleanupPlanManualReleasePlan(m.key);
        if (plan.risky.length === 0) {
          await releaseNow(m.key);
          return;
        }
        setReleaseConfirm(plan);
      } catch (err) {
        setFailure(String(err));
      }
    },
    [releaseNow],
  );

  // 倒计时只在有批次时才有意义；没有就停掉，别让页面每秒白跑一次渲染。
  useEffect(() => {
    if (pending.length === 0) return;
    const timer = window.setInterval(() => setClock(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [pending.length]);

  const dayLabel = useCallback(
    (day: DayKey) => t(`tools.cpDay${day[0].toUpperCase()}${day.slice(1)}`),
    [t],
  );

  const actionLabel = useCallback(
    (key: string) =>
      key === "temp_files"
        ? t("tools.cpActTemp")
        : key === "recycle_bin"
          ? t("tools.cpActBin")
          : key === "thumbnail_cache"
            ? t("tools.cpActThumb")
            : key === "wsl_compact"
              ? t("tools.cpActWsl")
              : key === "system_junk"
                ? t("tools.cpActJunk")
                : key === "folder"
                ? t("tools.cpActFolder")
                : key,
    [t],
  );

  const scheduleLabel = useCallback(
    (plan: CleanupPlan) => {
      if (plan.days.length === 0) return t("tools.cpEveryDayAt", { time: plan.time });
      const days = plan.days
        .filter((d): d is DayKey => (DAY_KEYS as readonly string[]).includes(d))
        .map(dayLabel)
        .join(" ");
      return t("tools.cpDaysAt", { days, time: plan.time });
    },
    [dayLabel, t],
  );

  const addTarget = () => {
    const path = targetInput.trim();
    if (!path || !draft) return;
    if (draft.targets.some((item) => item.path.toLowerCase() === path.toLowerCase())) {
      setFailure(t("tools.cpTargetDup"));
      return;
    }
    setDraft({ ...draft, targets: [...draft.targets, { path, older_days: 30 }] });
    setTargetInput("");
    setFailure(null);
  };

  const save = async () => {
    if (!draft) return;    const actions = draft.actions;
    if (
      !actions.temp_files &&
      !actions.recycle_bin &&
      !actions.thumbnail_cache &&
      !actions.system_junk &&
      !actions.wsl_compact &&
      draft.targets.length === 0
    ) {
      setFailure(t("tools.cpNeedAction"));
      return;
    }
    const minMb = Number(draft.minMb.trim() || "0");
    if (!Number.isFinite(minMb) || minMb < 0) {
      setFailure(t("tools.cpMinInvalid"));
      return;
    }
    setBusy("save");
    setFailure(null);
    try {
      const next: CleanupPlan = {
        id: draft.id,
        name: draft.name.trim(),
        time: draft.time,
        days: [...draft.days],
        actions,
        enabled: true,
        last_run: null,
        last_key: 0,
        min_bytes: Math.round(minMb * 1024 * 1024),
        notify: draft.notify,
        dry_run: draft.dryRun,
        targets: draft.targets.map((target) => ({
          path: target.path,
          older_days: target.older_days,
        })),
        review_minutes: Math.max(
          0,
          Math.min(1440, Math.round(Number(draft.reviewMin.trim() || "0")) || 0),
        ),
        junk_scope: draft.junkScope === "safe_careful" ? "safe_careful" : "safe",
        junk_exclude: draft.junkExclude,
      };
      // 改的是老计划才比：新计划没有「改前」，说「只改了名称」是假话。
      const before = draft.id ? (plans ?? []).find((p) => p.id === draft.id) : undefined;
      const keys = before ? await cleanupPlanChangeKeys(before, next) : null;
      const saved = await cleanupPlanSave(next);
      const when = scheduleLabel(saved);
      let note: { kind: "behavior" | "cosmetic" | "none"; text: string };
      if (keys && keys.behavior.length > 0) {
        note = {
          kind: "behavior",
          text: t("tools.cpSavedTrial", { name: saved.name, time: when }),
        };
      } else if (keys && keys.cosmetic.length > 0) {
        const names = keys.cosmetic.map((key) => t(`tools.cpTrialKey_${key}`)).join("、");
        note = {
          kind: "cosmetic",
          text: t("tools.cpSavedCosmetic", { name: saved.name, time: when, keys: names }),
        };
      } else {
        note = { kind: "none", text: t("tools.cpSaved", { name: saved.name, time: when }) };
      }
      setSavedNote(note);
      setMessage(note.text);
      setDraft(null);
      await load();
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  const toggleEnabled = async (plan: CleanupPlan, enabled: boolean) => {
    setBusy(`enable:${plan.id}`);
    try {
      const updated = await cleanupPlanSetEnabled(plan.id, enabled);
      setPlans((prev) => (prev ?? []).map((p) => (p.id === updated.id ? updated : p)));
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  const remove = async (plan: CleanupPlan) => {
    setBusy(`delete:${plan.id}`);
    try {
      await cleanupPlanDelete(plan.id);
      setMessage(t("tools.cpDeleted", { name: plan.name }));
      await load();
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  /**
   * 摊开这一轮的账单。只读读数：不动盘、不建批次、不记台账，也不占一轮。
   *
   * 用 busy 挂上是为了同一时间只出一张单子——两处同时点会把同一份读数取两遍。
   */
  /**
   * 用户在预演单上说「其实要清」：删掉那条规则，并就地重新测算。
   *
   * 删规则一定要立刻重算——单子上还留着旧的「放过 11 个」，用户会以为已经放出来了。
   * 删失败就如实报错：这时单子上的数没变，正是它该显示的样子。
   */
  const fixSkip = async (ruleId: string) => {
    const plan = sheet?.plan;
    try {
      await cleanupSkipRemove(ruleId);
      setSkipTick((n) => n + 1);
      if (plan) {
        const data = await cleanupPlanPreflight(plan.id);
        setSheet({ plan, data });
      }
    } catch (err) {
      setFailure(String(err));
    }
  };

  const openPreflight = async (plan: CleanupPlan) => {
    setFailure(null);
    setBusy(`sheet:${plan.id}`);
    try {
      const data = await cleanupPlanPreflight(plan.id);
      setSheet({ plan, data });
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  const run = async (plan: CleanupPlan, dryRun: boolean) => {
    setFailure(null);
    // 真跑且这条计划勾了系统占用：先把这一档会删的项拿出来看。有谨慎项就弹确认，
    // 点头之后带回去的才是真正执行的范围。试运行只量尺，不动手，不拦。
    if (!dryRun) {
      try {
        const pv = await cleanupPlanRunPreview(plan.id);
        if (pv && pv.cautious.length > 0) {
          setPlanConfirm({ plan, preview: pv });
          return;
        }
      } catch (err) {
        setFailure(String(err));
        return;
      }
    }
    await runConfirmed(plan, dryRun);
  };

  const runConfirmed = async (
    plan: CleanupPlan,
    dryRun: boolean,
    scope?: string,
    exclude?: string[],
  ) => {
    setBusy(`run:${plan.id}:${dryRun ? "dry" : "real"}`);
    setFailure(null);
    try {
      const result = await cleanupPlanRun(plan.id, dryRun, scope, exclude);
      // 手动「立即执行」也要过复核窗口：目录目标那部分会变成一批待确认。
      const staged = !dryRun && result.outcomes.some((o) => o.note.startsWith("等待确认："));
      setMessage(
        staged
          ? t("tools.cpStaged", { name: plan.name })
          : t(dryRun ? "tools.cpDryDone" : "tools.cpRunDone", {
              name: plan.name,
              size: formatBytes(result.freed_bytes),
            }),
      );
      setExpanded(plan.id);
      await load();
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  /**
   * 补做断掉那一轮剩下的固定动作。
   *
   * 范围由后端按台账里那次中断的「计划过 - 已经做完」重算，界面不传范围：手动执行
   * 那条路要过复核窗口，这条只跑计划自己配着的固定动作，谨慎项照旧按下来。
   */
  /**
   * 退回一次计划改动。
   *
   * 不等三轮也不看门槛：用户自己看出来「改完反而清得少」，就点这一下。
   */
  const revertTrial = async (trialId: string) => {
    setFailure(null);
    setBusy(`trial:${trialId}`);
    try {
      await cleanupPlanTrialRevert(trialId);
      await load();
      setMessage(t("tools.cpTrialReverted"));
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  /** 立刻核对一次改动的账：连弱三轮的当场退回去，不必等下一个到点。 */
  const sweepTrials = async () => {
    setFailure(null);
    setMessage(null);
    setBusy("trial:sweep");
    try {
      const rows = await cleanupPlanTrialSweep();
      await load();
      setMessage(
        rows.length > 0
          ? t("tools.cpTrialSwept", { count: rows.length })
          : t("tools.cpTrialSweepNothing"),
      );
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  const runLeft = async (plan: CleanupPlan) => {
    setBusy(`left:${plan.id}`);
    setFailure(null);
    try {
      const result = await cleanupPlanRunLeft(plan.id);
      setMessage(
        t("tools.cpRunLeftDone", {
          name: plan.name,
          size: formatBytes(result.freed_bytes),
        }),
      );
      setExpanded(plan.id);
      await load();
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  /**
   * 以管理员补清「缺管理员」那部分。
   *
   * 未提权时这一步会弹一次 UAC：提权后的新进程带着计划 id 起来自己补完，当前
   * 这份进程随后退出；用户关掉 UAC 就什么都不发生，界面照旧。
   */
  const topupAdmin = async (plan: CleanupPlan) => {
    setBusy(`topup:${plan.id}`);
    setFailure(null);
    try {
      const result = await cleanupPlanTopupAdmin(plan.id);
      if (!result.elevated) {
        setFailure(t("tools.cpLeftoverDenied"));
        return;
      }
      setMessage(t("tools.cpLeftoverStarted", { name: plan.name }));
      await load();
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  const cancelPending = async (batch: CleanupPendingBatch) => {
    setBusy(`pcancel:${batch.id}`);
    setFailure(null);
    try {
      await cleanupPlanPendingCancel(batch.id);
      setMessage(t("tools.cpPendingCancelled", { name: batch.plan_name }));
      await load();
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  const runPendingNow = async (batch: CleanupPendingBatch) => {
    setBusy(`prun:${batch.id}`);
    setFailure(null);
    try {
      const result = await cleanupPlanPendingRun(batch.id);
      setMessage(
        t("tools.cpPendingDone", {
          name: batch.plan_name,
          size: formatBytes(result.freed_bytes),
        }),
      );
      await load();
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  /** 倒计时：`due_at` 是 unix 秒，窗口过了就交给下一轮巡检。 */
  const remaining = (batch: CleanupPendingBatch) => {
    const left = Math.max(0, batch.due_at * 1000 - clock);
    const minutes = Math.floor(left / 60_000);
    const seconds = Math.floor((left % 60_000) / 1000);
    return `${minutes}:${String(seconds).padStart(2, "0")}`;
  };

  const outcomeLine = (run: CleanupRun) => (
    <div className="mt-2 flex flex-col gap-1 border-t border-border pt-2">
      {run.outcomes.map((o) => (
        <div key={o.key} className="flex flex-wrap items-baseline gap-2 text-footnote">
          <span className="w-24 shrink-0 text-secondary">{actionLabel(o.key)}</span>
          <span className="font-mono text-primary">{formatBytes(o.bytes)}</span>
          {o.skipped && <span className="badge">{t("tools.cpGatedTag")}</span>}
          <span className={o.ok ? "text-tertiary" : "text-danger"}>{o.note}</span>
        </div>
      ))}
    </div>
  );

  const listed = plans ?? [];
  const historyShown = useMemo(() => history.slice(0, 8), [history]);

  return (
    <div>
      <DetailHeader
        title={t("tools.cleanupPlan")}
        subtitle={t("tools.cpSubtitle")}
        group={groupOfView("cleanupPlan")}
        onBack={onBack}
        action={
          <div className="flex items-center gap-2">
            <button
              className="btn btn-secondary"
              onClick={() => void load()}
              disabled={busy !== null}
            >
              <RefreshCw className={`h-4 w-4 ${busy === null ? "" : "animate-spin"}`} />
              {t("tools.cpRefresh")}
            </button>
            <button
              className="btn btn-accent"
              onClick={() => {
                setDraft(emptyDraft());
                setMessage(null);
                setFailure(null);
              }}
              disabled={draft !== null}
            >
              {t("tools.cpNew")}
            </button>
            <HelpTip
              text={[t("tools.cpHint"), t("tools.cpHintWsl"), t("tools.cpHintMirror")].join(" ")}
            />
          </div>
        }
      />

      {message && (
        <div
          className="card mb-3 whitespace-pre-wrap break-all border-success/40 text-body text-primary"
          data-plan-save-note={savedNote && message === savedNote.text ? savedNote.kind : undefined}
        >
          {message}
        </div>
      )}

      {/* 到点之前的最后一道门：这一轮要删什么先摊在这里，留窗口可撤销 */}
      {pending.length > 0 && (
        <div className="card mb-3 flex flex-col gap-2 border-warning/40">
          <div className="flex items-center gap-2 text-body text-primary">
            <ShieldCheck className="h-4 w-4 text-warning" />
            <span>{t("tools.cpPendingTitle", { count: pending.length })}</span>
            <HelpTip text={t("tools.cpPendingHint")} />
          </div>
          {pending.map((batch) => {
            const left = batch.due_at * 1000 - clock;
            const expired = left <= 0;
            return (
              <div key={batch.id} className="rounded-lg border border-border px-3 py-2">
                <div className="flex flex-wrap items-center gap-2">
                  {isRuleBatch(batch) && (
                    <span className="badge">{t("tools.cpPendingFromRule")}</span>
                  )}
                  <span className="min-w-0 flex-1 truncate text-body text-primary">
                    {batch.plan_name}
                  </span>
                  <span className="badge">{t("tools.cpPendingFiles", {
                    files: batch.files,
                    size: formatBytes(batch.bytes),
                  })}</span>
                  <span className={`font-mono text-footnote ${expired ? "text-warning" : "text-secondary"}`}>
                    {expired
                      ? t("tools.cpPendingExpired")
                      : t("tools.cpPendingLeft", { time: remaining(batch) })}
                  </span>
                  <button
                    className="btn btn-secondary"
                    onClick={() => void cancelPending(batch)}
                    disabled={busy !== null}
                  >
                    {busy === `pcancel:${batch.id}` && <Loader2 className="h-4 w-4 animate-spin" />}
                    {t("tools.cpPendingCancel")}
                  </button>
                  <ConfirmButton
                    label={t("tools.cpPendingRun")}
                    confirmLabel={t("tools.cpRunNowConfirm")}
                    cancelLabel={t("common.cancel")}
                    className="btn btn-secondary"
                    onConfirm={() => void runPendingNow(batch)}
                    disabled={busy !== null}
                  />
                </div>
                <div className="mt-1 flex flex-col gap-0.5">
                  {batch.targets.map((target) => (
                    <span
                      key={target.path}
                      className="truncate font-mono text-caption text-tertiary"
                    >
                      {target.path} · {target.older_days}
                      {t("tools.cpTargetDaysShort")}
                    </span>
                  ))}
                </div>
              </div>
            );
          })}
        </div>
      )}

      {/* 计划页自己也要有成效读数：不用回仪表盘就知道这堆计划到底省了多少 */}
      {stats && (
        <div className="card mb-3 flex flex-wrap items-center gap-x-6 gap-y-2 text-body text-primary">
          <div>
            <span className="text-secondary">{t("tools.cpStatsFreed")}</span>
            <span className="ml-2 font-mono">
              {formatBytes(stats.freed_bytes)}
            </span>
          </div>
          <div>
            <span className="text-secondary">{t("tools.cpStatsRuns")}</span>
            <span className="ml-2 font-mono">{stats.runs}</span>
          </div>
          {stats.gated > 0 && (
            <div className="text-secondary">
              {t("tools.cpStatsGated", { count: stats.gated })}
            </div>
          )}
          <div className="text-secondary">
            {stats.next_run
              ? t("tools.cpStatsNext", {
                  name: stats.next_run.name,
                  time: new Date(
                    Date.now() + stats.next_run.in_minutes * 60_000,
                  ).toLocaleString(undefined, {
                    weekday: "short",
                    hour: "2-digit",
                    minute: "2-digit",
                  }),
                })
              : t("tools.cpStatsNoNext")}
          </div>
          <div className="text-tertiary text-caption">{t("tools.cpCatchup")}</div>
        </div>
      )}

      {/* 配完计划的下一个念头就是「夜里关着机谁来清」，答案在这张卡里 */}
      <DiskGuardCard plans={listed} />

      {/* 计划真会删什么，也取决于「哪些地方不碰」——排除清单跟计划同一页。 */}
      <CleanupSkipRules refreshKey={skipTick} />

      {failure && (
        <div className="card mb-3 whitespace-pre-wrap break-all border-danger/40 text-body text-primary">
          {failure}
        </div>
      )}

      {draft && (
        <div className="card mb-3">
          <div className="mb-3 text-headline text-primary">
            {draft.id ? t("tools.cpEditTitle") : t("tools.cpNewTitle")}
          </div>

          <div className="mb-3 flex flex-wrap items-end gap-3">
            <label className="flex min-w-[16rem] flex-1 flex-col gap-1">
              <span className="text-footnote text-secondary">{t("tools.cpName")}</span>
              <input
                className="input"
                value={draft.name}
                placeholder={t("tools.cpNamePlaceholder")}
                maxLength={40}
                onChange={(e) => setDraft({ ...draft, name: e.target.value })}
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-footnote text-secondary">{t("tools.cpTime")}</span>
              <input
                className="input w-32"
                type="time"
                value={draft.time}
                onChange={(e) => setDraft({ ...draft, time: e.target.value })}
              />
            </label>
          </div>

          <div className="mb-3 flex flex-col gap-1">
            <span className="text-footnote text-secondary">{t("tools.cpDays")}</span>
            <div className="flex flex-wrap items-center gap-1.5">
              <div className="seg">
                {DAY_KEYS.map((day) => {
                  const on = draft.days.includes(day);
                  return (
                    <button
                      key={day}
                      className={`seg-item ${on ? "seg-item-on" : ""}`}
                      onClick={() =>
                        setDraft({
                          ...draft,
                          days: on
                            ? draft.days.filter((d) => d !== day)
                            : [...draft.days, day],
                        })
                      }
                    >
                      {dayLabel(day)}
                    </button>
                  );
                })}
              </div>
              <span className="ml-1 text-footnote text-tertiary">
                {draft.days.length === 0 ? t("tools.cpDaysEmptyMeans") : ""}
              </span>
            </div>
          </div>

          <div className="mb-3 flex flex-col gap-1">
            <span className="text-footnote text-secondary">{t("tools.cpActions")}</span>
            <div className="flex flex-col gap-1.5">
              {ACTION_KEYS.map((key) => (
                <div key={key} className="flex items-center gap-2">
                  <label className="flex items-center gap-2 text-body text-primary">
                    <input
                      type="checkbox"
                      checked={draft.actions[key]}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          actions: { ...draft.actions, [key]: e.target.checked },
                        })
                      }
                    />
                    <span>{actionLabel(key)}</span>
                  </label>
                  {key === "system_junk" && (
                    <HelpTip text={t("tools.cpActJunkHint")} />
                  )}
                </div>
              ))}
            </div>
            {/* 系统占用勾上就地把「清到哪一档、哪些别动」选清楚：范围只在规则页
                能选、计划拿到就按安全档跑，等于同一台机器上两套尺子。 */}
            {draft.actions.system_junk && (
              <JunkGrantField
                scope={draft.junkScope}
                exclude={draft.junkExclude}
                onScope={(scope) => setDraft({ ...draft, junkScope: scope })}
                onExclude={(exclude) => setDraft({ ...draft, junkExclude: exclude })}
                auto
                busy={busy !== null}
              />
            )}
            {/* 宽范围在计划里只在「在场手动执行」时生效：到点自己跑的那一轮
                只清安全档，谨慎项留着等有人看着再删。这句话必须挨着选择器，
                不能只写在 release notes 里。 */}
            {draft.actions.system_junk && draft.junkScope === "safe_careful" && (
              <p className="mt-2 text-caption text-warning">
                {t("tools.cpJunkUnattended")}
              </p>
            )}
          </div>

          <div className="mb-3 flex flex-col gap-1">
            <span className="text-footnote text-secondary">{t("tools.cpTargets")}</span>
            <div className="flex flex-col gap-1.5">
              {draft.targets.map((target, index) => (
                <div
                  key={target.path}
                  className="flex flex-wrap items-center gap-2 rounded-md border border-border px-2 py-1.5"
                >
                  <span className="min-w-0 flex-1 truncate font-mono text-footnote text-primary">
                    {target.path}
                  </span>
                  <input
                    className="input w-20"
                    inputMode="numeric"
                    value={target.older_days}
                    aria-label={t("tools.cpTargetAge")}
                    onChange={(e) => {
                      const days = Number(e.target.value.replace(/[^\d]/g, ""));
                      setDraft({
                        ...draft,
                        targets: draft.targets.map((item, i) =>
                          i === index
                            ? { ...item, older_days: Number.isFinite(days) ? days : 0 }
                            : item,
                        ),
                      });
                    }}
                  />
                  <span className="text-caption text-tertiary">{t("tools.cpTargetDays")}</span>
                  <button
                    type="button"
                    className="btn-ghost flex h-5 w-5 items-center justify-center rounded-sm"
                    title={t("tools.lfTreeOpen")}
                    aria-label={t("tools.lfTreeOpen")}
                    onClick={() => void largeFilesOpenDir(target.path).catch(() => {})}
                  >
                    <FolderOpen className="h-3 w-3" />
                  </button>
                  <button
                    type="button"
                    className="btn-ghost flex h-5 w-5 items-center justify-center rounded-sm"
                    title={t("tools.cpTargetRemove")}
                    aria-label={t("tools.cpTargetRemove")}
                    onClick={() =>
                      setDraft({
                        ...draft,
                        targets: draft.targets.filter((_, i) => i !== index),
                      })
                    }
                  >
                    <X className="h-3 w-3" />
                  </button>
                </div>
              ))}
            </div>
            <div className="mt-1 flex flex-wrap items-center gap-2">
              <input
                className="input min-w-0 flex-1 font-mono"
                placeholder={t("tools.cpTargetPlaceholder")}
                value={targetInput}
                onChange={(e) => setTargetInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") addTarget();
                }}
              />
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={addTarget}
                  disabled={targetInput.trim().length === 0 || draft.targets.length >= 8}
                >
                  {t("tools.cpTargetAdd")}
                </button>
                <HelpTip text={t("tools.cpTargetHint")} />
              </div>
            </div>
          </div>

          <div className="mb-3 flex flex-wrap items-end gap-3">
            <div className="flex flex-col gap-1">
              <span className="flex items-center gap-1.5 text-footnote text-secondary">
                {t("tools.cpMinBytes")}
                <HelpTip text={t("tools.cpMinHint")} />
              </span>
              <div className="flex items-center gap-2">
                <input
                  className="input w-28"
                  inputMode="numeric"
                  value={draft.minMb}
                  onChange={(e) => setDraft({ ...draft, minMb: e.target.value })}
                  aria-label={t("tools.cpMinBytes")}
                />
                <span className="text-footnote text-tertiary">MB</span>
              </div>
            </div>
            <label className="flex items-center gap-2 pb-1.5 text-body text-primary">
              <input
                type="checkbox"
                checked={draft.dryRun}
                onChange={(e) => setDraft({ ...draft, dryRun: e.target.checked })}
              />
              <span>{t("tools.cpPlanDry")}</span>
            </label>
            <label className="flex items-center gap-2 pb-1.5 text-body text-primary">
              <input
                type="checkbox"
                checked={draft.notify}
                onChange={(e) => setDraft({ ...draft, notify: e.target.checked })}
              />
              <span>{t("tools.cpNotify")}</span>
            </label>
          </div>

          {!draft.dryRun && draft.targets.length > 0 && (
            <div className="mb-3 flex flex-wrap items-end gap-3 rounded-[--radius-sm] border border-border px-3 py-2">
              <div className="flex flex-col gap-1">
                <span className="flex items-center gap-1.5 text-footnote text-secondary">
                  {t("tools.cpReview")}
                  <HelpTip text={t("tools.cpReviewHint")} />
                </span>
                <div className="flex items-center gap-2">
                  <input
                    className="input w-24"
                    inputMode="numeric"
                    value={draft.reviewMin}
                    onChange={(e) => setDraft({ ...draft, reviewMin: e.target.value })}
                    aria-label={t("tools.cpReview")}
                  />
                  <span className="text-footnote text-tertiary">{t("tools.cpReviewUnit")}</span>
                </div>
              </div>
            </div>
          )}

          {!draft.dryRun && (
            <div className="mb-3 rounded-[--radius-sm] border border-warning/40 px-3 py-2 text-footnote text-primary">
              {t("tools.cpPlanRealWarn")}
            </div>
          )}

          <div className="flex items-center gap-2">
            <button className="btn btn-accent" onClick={() => void save()} disabled={busy !== null}>
              {busy === "save" && <Loader2 className="h-4 w-4 animate-spin" />}
              {t("tools.cpSave")}
            </button>
            <button className="btn btn-ghost" onClick={() => setDraft(null)}>
              {t("common.cancel")}
            </button>
          </div>
        </div>
      )}

      <div className="card">
        {elevReceipt && (
          <>
            <div
              className="flex flex-wrap items-center gap-2 border-b border-border/60 px-4 py-2 text-caption"
              data-plan-elevate-receipt={elevReceipt.tried}
            >
              <ShieldCheck className="h-3.5 w-3.5 text-success" />
              <span className="text-secondary" data-plan-elevate-text>
                {t("tools.cpElevDone", {
                  ok: elevReceipt.ok,
                  fail: elevReceipt.failed,
                  size: formatBytes(elevReceipt.freed_bytes),
                })}
              </span>
              <span className="text-tertiary">{stamp(Math.round(elevReceipt.at / 1000))}</span>
              {elevReceipt.rows.some((r) => !r.ok && r.attempts < ELEV_MANUAL_AFTER) && (
                <button
                  className="btn btn-secondary btn-sm"
                  onClick={() => void retryElevated()}
                  disabled={busy !== null}
                  data-plan-elevate-retry
                >
                  {busy === "elev:retry" && <Loader2 className="h-3 w-3 animate-spin" />}
                  {t("tools.cpElevRetry", {
                    n: elevReceipt.rows.filter((r) => !r.ok && r.attempts < ELEV_MANUAL_AFTER)
                      .length,
                  })}
                </button>
              )}
              <button
                className="btn-ghost btn-sm ml-auto"
                onClick={() => setElevReceipt(null)}
                title={t("tools.cpElevDismiss")}
                data-plan-elevate-close
              >
                <X className="h-3 w-3" />
              </button>
            </div>
            {/* 试满次数的项摊开给人看：再按「再试」不会有别的结果，得去看路径和占用者。 */}
            {elevReceipt.manual.length > 0 && (
              <div
                className="border-b border-border/60 px-4 py-2 text-caption"
                data-plan-elevate-manual={elevReceipt.manual.length}
              >
                <div className="flex items-center gap-2 text-warning">
                  <AlertTriangle className="h-3.5 w-3.5" />
                  <span data-plan-elevate-manual-head>
                    {t("tools.cpElevManualHead", { n: elevReceipt.manual.length })}
                  </span>
                </div>
                <ul className="mt-1 space-y-1">
                  {elevReceipt.manual.map((m) => (
                    <li
                      key={m.key}
                      className="flex flex-wrap items-baseline gap-x-3 gap-y-1"
                      data-plan-elevate-manual-row
                    >
                      <span className="break-all font-mono text-tertiary" title={m.path || m.key}>
                        {m.path || m.key}
                      </span>
                      <span className="text-tertiary">
                        {m.holders.length > 0
                          ? t("tools.cpElevManualHolder", { holders: m.holders.join("、") })
                          : t("tools.cpElevManualFree")}
                      </span>
                      <span className="text-tertiary">
                        {t("tools.cpElevManualTried", { n: m.attempts })}
                      </span>
                      {m.can_release ? (
                        <button
                          className="btn btn-secondary btn-sm"
                          onClick={() => void askReleaseManual(m)}
                          disabled={busy !== null}
                          data-plan-elevate-manual-release
                        >
                          {busy === `elev:manual:${m.key}` && (
                            <Loader2 className="h-3 w-3 animate-spin" />
                          )}
                          {t("tools.cpBlockedRelease")}
                        </button>
                      ) : (
                        <span className="text-tertiary" data-plan-elevate-manual-stuck>
                          {t("tools.cpElevManualCantRelease")}
                        </span>
                      )}
                    </li>
                  ))}
                </ul>
                {/* 会结束浏览器 / 编辑器就先问一句：这一步在应用里是唯一可能弄丢别人
                    没保存内容的地方，不能一键就走。 */}
                {releaseConfirm && (
                  <div
                    className="mt-2 flex flex-wrap items-center gap-2 rounded border border-border/60 px-2 py-1"
                    data-plan-elevate-confirm={releaseConfirm.risky.length}
                  >
                    <span className="text-warning" data-plan-elevate-confirm-text>
                      {t("tools.cpElevReleaseConfirm", { list: releaseConfirm.risky.join("、") })}
                    </span>
                    <button
                      className="btn btn-secondary btn-sm"
                      onClick={() => {
                        const key = releaseConfirm.key;
                        setReleaseConfirm(null);
                        void releaseNow(key);
                      }}
                      disabled={busy !== null}
                      data-plan-elevate-confirm-go
                    >
                      {t("tools.cpElevReleaseConfirmGo")}
                    </button>
                    <button
                      className="btn-ghost btn-sm"
                      onClick={() => setReleaseConfirm(null)}
                      data-plan-elevate-confirm-cancel
                    >
                      {t("tools.cpElevReleaseConfirmCancel")}
                    </button>
                  </div>
                )}
              </div>
            )}
          </>
        )}
        {blockedSum && (
          <BlockedSummaryBar
            sum={blockedSum}
            onGo={(planId) => setExpanded(planId)}
            onDone={() => void load()}
          />
        )}
        {Object.keys(trials).length > 0 && (
          <div className="flex flex-wrap items-center gap-2 border-b border-border/60 px-4 py-2 text-caption text-tertiary">
            <span data-plan-trials-head>{t("tools.cpTrialHead")}</span>
            <button
              className="btn-ghost btn-sm"
              onClick={() => void sweepTrials()}
              disabled={busy !== null}
              data-plan-trials-sweep
            >
              {busy === "trial:sweep" && <Loader2 className="h-3 w-3 animate-spin" />}
              {t("tools.cpTrialSweep")}
            </button>
          </div>
        )}
        {plans === null ? (
          <div className="flex items-center gap-2 text-body text-secondary">
            <Loader2 className="h-4 w-4 animate-spin" />
            {t("common.loading")}
          </div>
        ) : listed.length === 0 ? (
          <div className="text-body text-secondary">{t("tools.cpNoPlans")}</div>
        ) : (
          <div className="flex flex-col gap-2">
            {listed.map((plan) => {
              const runBusy = busy?.startsWith(`run:${plan.id}`) ?? false;
              const last = plan.last_run;
              return (
                <div key={plan.id} className="rounded-lg border border-border">
                  <div className="flex flex-wrap items-center gap-3 px-4 py-3 row-hover">
                    <div className="icon-chip text-secondary">
                      <AlarmClock className="h-4 w-4" />
                    </div>
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-body text-primary">{plan.name}</div>
                      <div className="truncate text-footnote text-secondary">
                        {scheduleLabel(plan)}
                      </div>
                      {plan.runs_as && (
                        <div
                          className="truncate text-caption text-tertiary"
                          data-plan-runs-as={plan.runs_as}
                        >
                          {runsAsLine(plan, t, formatBytes)}
                        </div>
                      )}
                      {receipts[plan.id] && (
                        <PlanReceiptLine
                          receipt={receipts[plan.id]}
                          t={t}
                          formatBytes={formatBytes}
                          onTune={() => {
                            setDraft(draftOf(plan));
                            setMessage(null);
                            setFailure(null);
                          }}
                          onGoLog={onGoLog}
                          onRunLeft={() => void runLeft(plan)}
                          onElevate={() => void topupAdmin(plan)}
                        />
                      )}
                      {trials[plan.id] && (
                        <PlanTrialLine
                          trial={trials[plan.id]}
                          t={t}
                          onRevert={() => void revertTrial(trials[plan.id].trial_id)}
                          disabled={busy !== null}
                        />
                      )}
                      {watches[plan.id] && (
                        <PlanWatchLine
                          watch={watches[plan.id]}
                          t={t}
                          formatBytes={formatBytes}
                          onRun={() => void run(plan, false)}
                          onEdit={() => {
                            setDraft(draftOf(plan));
                            setMessage(null);
                            setFailure(null);
                          }}
                          onOff={() => void toggleEnabled(plan, false)}
                          onGoLog={onGoLog}
                        />
                      )}
                      {(plan.targets?.length ?? 0) > 0 && (
                        <div className="truncate font-mono text-caption text-tertiary">
                          {(plan.targets ?? [])
                            .map((target) => {
                              const h = rollup[folderKey(target.path)];
                              const head = `${target.path} · ${target.older_days}${t("tools.cpTargetDaysShort")}`;
                              return h
                                ? `${head}｜${t("tools.cpTargetYield", {
                                    runs: h.runs,
                                    size: formatBytes(h.bytes),
                                  })}`
                                : `${head}｜${t("tools.cpTargetYieldNone")}`;
                            })
                            .join("  ·  ")}
                        </div>
                      )}
                    </div>
                    <div className="flex flex-wrap items-center gap-1">
                      {ACTION_KEYS.filter((k) => plan.actions[k]).map((k) => (
                        <span key={k} className="badge">
                          {actionLabel(k)}
                        </span>
                      ))}
                      {(plan.targets?.length ?? 0) > 0 && (
                        <span className="badge">
                          {t("tools.cpTargetBadge", { count: plan.targets?.length ?? 0 })}
                        </span>
                      )}
                      {!plan.dry_run &&
                        (plan.targets?.length ?? 0) > 0 &&
                        (plan.review_minutes ?? 0) > 0 && (
                          <span className="badge">
                            {t("tools.cpReviewBadge", { minutes: plan.review_minutes })}
                          </span>
                        )}
                      {plan.min_bytes > 0 && (
                        <span className="badge">
                          {t("tools.cpMinBadge", { size: formatBytes(plan.min_bytes) })}
                        </span>
                      )}

                    </div>
                    <Switch
                      checked={plan.enabled}
                      onChange={(next) => void toggleEnabled(plan, next)}
                      disabled={busy !== null}
                      label={plan.name}
                    />
                    <div className="flex items-center gap-2">
                      <button
                        className="btn btn-ghost"
                        onClick={() => setExpanded(expanded === plan.id ? null : plan.id)}
                        disabled={!last}
                      >
                        {last ? t("tools.cpLastRunToggle") : t("tools.cpNeverRun")}
                      </button>
                      <button
                        className="btn btn-ghost"
                        onClick={() => void openPreflight(plan)}
                        disabled={busy !== null || !plan.enabled}
                        data-plan-sheet={plan.id}
                      >
                        {busy === `sheet:${plan.id}` && (
                          <Loader2 className="h-4 w-4 animate-spin" />
                        )}
                        {t("tools.pfOpen")}
                      </button>
                      <button
                        className="btn btn-secondary"
                        onClick={() => void run(plan, true)}
                        disabled={busy !== null || !plan.enabled}
                      >
                        {runBusy && <Loader2 className="h-4 w-4 animate-spin" />}
                        {t("tools.cpDryRun")}
                      </button>
                      <ConfirmButton
                        label={t("tools.cpRunNow")}
                        confirmLabel={t("tools.cpRunNowConfirm")}
                        cancelLabel={t("common.cancel")}
                        className="btn btn-secondary"
                        confirmClassName="btn btn-danger"
                        disabled={busy !== null || !plan.enabled}
                        onConfirm={() => void run(plan, false)}
                      />
                      <button
                        className="btn btn-ghost"
                        onClick={() => {
                          setDraft(draftOf(plan));
                          setMessage(null);
                          setFailure(null);
                        }}
                        disabled={busy !== null}
                      >
                        {t("tools.cpEdit")}
                      </button>
                      <ConfirmButton
                        label={t("tools.cpDelete")}
                        confirmLabel={t("tools.cpDeleteConfirm")}
                        cancelLabel={t("common.cancel")}
                        disabled={busy !== null}
                        onConfirm={() => void remove(plan)}
                      />
                    </div>
                  </div>
                  {expanded === plan.id && last && (
                    <div className="px-4 pb-3">
                      <div className="text-footnote text-secondary">
                        {t("tools.cpLastRun", {
                          at: stamp(last.at),
                          size: formatBytes(last.freed_bytes),
                        })}
                        {last.dry_run ? ` · ${t("tools.cpDryTag")}` : ""}
                        {last.gated ? ` · ${t("tools.cpGatedTag")}` : ""}
                      </div>
                      {last.forecast_ok && !last.gated && (
                        <div
                          className="mt-1 text-footnote text-tertiary"
                          data-plan-forecast={plan.id}
                        >
                          {t(last.dry_run ? "tools.cpForecastDry" : "tools.cpForecast", {
                            expect: formatBytes(last.forecast_bytes ?? 0),
                            real: formatBytes(last.freed_bytes),
                          })}
                          {(last.forecast_blind ?? 0) > 0
                            ? ` · ${t("tools.cpForecastBlind", {
                                count: last.forecast_blind,
                              })}`
                            : ""}
                          {(last.forecast_bytes ?? 0) > last.freed_bytes
                            ? ` · ${t("tools.cpForecastShort", {
                                size: formatBytes(
                                  (last.forecast_bytes ?? 0) - last.freed_bytes,
                                ),
                              })}`
                            : ""}
                        </div>
                      )}
                      {last.gated && last.reason && (
                        <div className="mt-1 text-footnote text-tertiary">{last.reason}</div>
                      )}
                      {outcomeLine(last)}
                    </div>
                  )}
                  {plan.enabled &&
                    plan.actions.system_junk &&
                    (plan.junk_scope ?? "safe") === "safe_careful" && (
                      <div
                        className="px-4 pb-3"
                        data-plan-careful={plan.id}
                      >
                        <div className="flex items-start gap-3">
                          <div className="min-w-0 flex-1 text-footnote text-secondary">
                            {t("tools.cpCarefulHandOnly")}
                          </div>
                          <div className="flex shrink-0 items-center gap-2">
                            <CarefulBatchAction
                              target="system_junk"
                              planId={plan.id}
                              onDone={load}
                            />
                          </div>
                        </div>
                      </div>
                    )}
                  {(() => {
                    const left = leftoverOf(last);
                    if (left.total === 0) return null;
                    const names = [...left.admin, ...left.held].map((id) =>
                      t(`tools.${JUNK_LABEL[id] ?? "sysJunkUnknown"}`),
                    );
                    return (
                      <div
                        className="px-4 pb-3"
                        data-plan-leftover={plan.id}
                        data-plan-leftover-total={left.total}
                      >
                        <div className="flex items-start gap-3">
                          <div className="min-w-0 flex-1">
                            <div className="text-footnote text-warning">
                              {t("tools.cpLeftoverTip", {
                                total: left.total,
                                admin: left.admin.length,
                                held: left.held.length,
                              })}
                            </div>
                            {names.length > 0 && (
                              <div className="mt-1 text-caption text-tertiary">
                                {names.join(" · ")}
                              </div>
                            )}
                            <BlockedItems
                              plan={plan}
                              disabled={busy !== null || !plan.enabled}
                              onDone={load}
                            />
                          </div>
                          <div className="flex shrink-0 items-center gap-2">
                            {left.admin.length > 0 && !elevated && (
                              <button
                                className="btn btn-secondary btn-sm"
                                onClick={() => void topupAdmin(plan)}
                                disabled={busy !== null || !plan.enabled}
                              >
                                {t("tools.cpLeftoverElevate")}
                              </button>
                            )}
                            {left.held.length > 0 || elevated ? (
                              // 谨慎档要人看着才清；只差管理员的那类，提权重开之后
                              // 这里同样是它的出口——不然用户知道该怎么办，却没地方点。
                              <button
                                className="btn btn-secondary btn-sm"
                                onClick={() => void run(plan, false)}
                                disabled={busy !== null || !plan.enabled}
                              >
                                {t("tools.cpLeftoverRun")}
                              </button>
                            ) : null}
                          </div>
                        </div>
                      </div>
                    );
                  })()}
                </div>
              );
            })}
          </div>
        )}
      </div>

      {historyShown.length > 0 && (
        <div className="card mt-3">
          <div className="mb-2 text-headline text-primary">{t("tools.cpHistory")}</div>
          <div className="flex flex-col gap-1">
            {historyShown.map((item) => (
              <div
                key={`${item.at}-${item.dry_run}-${item.freed_bytes}`}
                className="flex flex-wrap items-baseline gap-3 text-footnote"
              >
                <span className="font-mono text-secondary">{stamp(item.at)}</span>
                <span className="text-primary">{formatBytes(item.freed_bytes)}</span>
                <span className="text-tertiary">
                  {item.dry_run
                    ? t("tools.cpDryTag")
                    : item.gated
                      ? t("tools.cpGatedTag")
                      : t("tools.cpRealTag")}
                </span>
                <span className="text-tertiary">
                  {item.outcomes
                    .map((o) => `${actionLabel(o.key)}${o.skipped ? t("tools.cpSkipSuffix") : ""}`)
                    .join(" · ")}
                </span>
                {/* 只写「放过 11 个」，过一周就没人知道那是 .iso 还是自己的备份目录。 */}
                {(item.skips ?? []).length > 0 && (
                  <span className="text-tertiary" data-cp-skips>
                    {t("tools.cpSkipDetail", {
                      list: (item.skips ?? []).map((hit) => `${hit.value}×${hit.files}`).join("、"),
                    })}
                  </span>
                )}
              </div>
            ))}
          </div>
        </div>
      )}
      {planConfirm && (
        <JunkRunConfirmDialog
          preview={planConfirm.preview}
          busy={busy !== null}
          onCancel={() => setPlanConfirm(null)}
          onConfirm={() => {
            const { plan, preview } = planConfirm;
            setPlanConfirm(null);
            void runConfirmed(plan, false, preview.scope, preview.excluded);
          }}
        />
      )}
      {sheet && (
        <PlanPreflightDialog
          sheet={sheet.data}
          busy={busy !== null}
          onCancel={() => setSheet(null)}
          onFixSkip={(ruleId) => void fixSkip(ruleId)}
          onRun={() => {
            const { plan, data } = sheet;
            setSheet(null);
            // 试运行计划按「测算」走，真删计划才走真跑；这一格从后端来，界面不猜。
            void run(plan, data.dry_run);
          }}
        />
      )}
    </div>
  );
}
