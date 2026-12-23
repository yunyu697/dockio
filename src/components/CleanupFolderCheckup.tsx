import { Fragment, useCallback, useEffect, useState } from "react";
import { Activity, FolderSearch, ListChecks, Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import {
  cleanupCheckupSnooze,
  cleanupCheckupSnoozeKind,
  cleanupCheckupUnion,
  cleanupCheckupUnsnooze,
  cleanupCheckupUnsnoozeAll,
  cleanupCheckupUnsnoozeKind,
  cleanupFolderCheckup,
  cleanupFolderHandoff,
  cleanupPlanFolderPreview,
  cleanupPlanFolderTune,
  cleanupPlanRun,
  cleanupPlanSetEnabled,
  cleanupRuleSetEnabled,
  cleanupSchedulerHealth,
  cleanupTargetActionSet,
  cleanupTargetCheckup,
  cleanupTargetEnable,
  cleanupTargetRulesOff,
  cleanupTargetRunNow,
  cleanupTargetRunPreview,
  cleanupTargetThresholdApply,
  cleanupTargetThresholdRelax,
  cleanupTempFiles,
  formatBytes,
  getAutostart,
  setAutostart,
  type CheckupUnionRow,
  type UnionKind,
  type CleanupFolderCheckup as CheckupRow,
  type CleanupTargetCheckup as TargetRow,
  type FolderPreview,
  type FolderVerdict,
  type ReceiptOutcome,
  type RunNowPreview,
  type SchedulerHealth,
  type TargetVerdict,
} from "@/bridge/tauri";
import { useAppStore } from "@/stores/app.store";
import { CarefulBatchAction } from "@/components/CarefulBatchAction";
import { JunkRunConfirmDialog } from "@/components/JunkRunConfirmDialog";

function stampDate(unix: number): string {
  if (unix <= 0) return "—";
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** 精确到分：同一天可能手动清过两回，只报到日就分不清是哪一回。 */
function stampMinute(unix: number): string {
  if (unix <= 0) return "—";
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** 处置到现在过了几天。刚处置当天算 1 天，别显示「已等 0 天」。 */
function daysSince(unix?: number): number {
  if (!unix) return 0;
  return Math.max(1, Math.ceil((Date.now() / 1000 - unix) / 86_400));
}

/** 绿=在回收，黄=回收太弱，红=配了却一次没删到，灰=压根没跑过（还没有证据），
 *  蓝=刚处置完在等它动手（既不是好也不是坏，没有证据）。 */
const VERDICT_COLOR: Record<FolderVerdict | TargetVerdict, string> = {
  ok: "text-success",
  thin: "text-warning",
  silent: "text-danger",
  unused: "text-tertiary",
  pending: "text-accent",
  // 只提醒不是故障，是配置方式——中性色，别用红色吓人。
  notify_only: "text-secondary",
  // 门槛永远越不过：这条规则确实不会响，红色是准确的。
  unreachable: "text-danger",
  // 跑过但每回都被门槛挡下：不是坏，是够不到，橙色比红色更准。
  gated: "text-warning",
  // 规则在盯着、只是没到线：正常状态，用中性色，别吓人。
  watching: "text-tertiary",
  // 后台在跑，但一条都读不到占用：不是「没配」，也不是「没到线」。
  // 橙色——这一档要动手查，但坏的是读取条件，不是配置本身。
  blind: "text-warning",
};

/**
 * 处置回执的颜色。成了用成功色，跑了没删到用提醒色（不是错，是没删到），
 * 到期没动手用危险色——那才是「你按的那一下没生效」。等待期用中性色。
 */
const RECEIPT_COLOR: Record<string, string> = {
  waiting: "text-tertiary",
  pending: "text-tertiary",
  fired_ok: "text-success",
  fired_fail: "text-warning",
  // 量不到不是「没删到」，但它同属要动手的一类，用提醒色而不是危险色。
  blind: "text-warning",
  expired: "text-danger",
};

/** 固定目标的短名。规则页那套名字带「自动」，放体检表里太长。 */const TARGET_LABEL: Record<string, string> = {
  recycle_bin: "tools.frTargetRecycleBin",
  thumbnail_cache: "tools.frTargetThumb",
  temp_files: "tools.frTargetTemp",
  search_index: "tools.frTargetIndex",
  system_junk: "tools.frTargetJunk",
};

/** 来源带上「停用」，因为「配了没跑」十次里有九次是这一处被关掉了。 */
const SOURCE_LABEL: Record<string, string> = {
  rule: "tools.frSourceRule",
  "rule-off": "tools.frSourceRuleOff",
  plan: "tools.frSourcePlan",
  "plan-off": "tools.frSourcePlanOff",
};

/** 处置档位：目录清理本来就有年龄线，能真正命中的常见值是 7 / 14 / 30 天。 */
const TUNE_DAYS = [7, 14, 30] as const;

/** 心跳状态的颜色：在跑=绿，刚起来=中性（还没证据，别吓人），停了=红。 */
const BEAT_COLOR: Record<SchedulerHealth["state"], string> = {
  running: "text-success",
  starting: "text-tertiary",
  stopped: "text-danger",
  unknown: "text-tertiary",
};

const nowSecs = () => Math.floor(Date.now() / 1000);

/** 这处目录被计划盯着。后端按目录键算好 `plan_paths`，短名/长名混写也不会看漏。 */
function inPlans(row: CheckupRow): boolean {
  if (row.plan_paths) return row.plan_paths.length > 0;
  return row.sources.some((source) => source === "plan" || source === "plan-off");
}

/** 这处目录被规则盯着（不论规则开着还是关着）。 */
function inRules(row: CheckupRow): boolean {
  if (row.rule_ids) return row.rule_ids.length > 0;
  return row.sources.some((source) => source === "rule" || source === "rule-off");
}

/**
 * 目录体检。
 *
 * 台账流水回答「某一天发生了什么」，按目录聚合回答「哪个目录回收得多」，
 * 这一块回答最后一个、也是最要紧的问题：「我配上去的这些目录，有没有白配」。
 * 所以它不只列出清过的目录，而是把规则与计划里**配过的**目录全部拉出来逐一判定，
 * 从来没跑过的目录同样占一行——那恰恰是最该被看见的一行。
 */
export function CleanupFolderCheckup({
  days,
  refreshKey,
  onDrill,
  onDrillTarget,
  onGoPlans,
  onGoRule,
  onGoJunk,
}: {
  days: number;
  refreshKey: number;
  onDrill: (path: string) => void;
  /** 「看流水」的出口：按固定目标筛选下面的台账表（键就是目标名本身）。 */
  onDrillTarget?: (target: string) => void;
  /** 有问题时的出口：去清理计划页改计划。 */
  onGoPlans?: () => void;
  /** 规则侧的出口：带着规则 id 跳到规则页，那边定位到具体那条规则。 */
  onGoRule?: (ruleId: string) => void;
  /** 系统占用里有谨慎档被按下时：去工具页按名字清。 */
  onGoJunk?: () => void;
}) {
  const { t } = useTranslation();
  const settings = useAppStore((s) => s.settings);
  const refreshSettings = useAppStore((s) => s.refresh);
  const [rows, setRows] = useState<CheckupRow[] | null>(null);
  /** 固定目标（回收站 / 缩略图 / 临时文件 / 搜索索引）的体检行。 */
  const [targets, setTargets] = useState<TargetRow[]>([]);
  /** 规则与计划的归口行：处置过、还在等结果的那些，与本页目录行同一套结论词。 */
  const [union, setUnion] = useState<CheckupUnionRow[]>([]);
  const [failure, setFailure] = useState<string | null>(null);
  // 展开中的处置区（同一时间只开一行，避免多行按钮堆在一起）。
  const [openPath, setOpenPath] = useState<string | null>(null);
  /** 固定目标展开中的处置区，与目录行各自独立（键是目标名，不会撞路径）。 */
  const [openTarget, setOpenTarget] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // 「先放着」的那几条默认折起来：它们的作用就是把表压短，展开只为了逐条撤销。
  const [showParked, setShowParked] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  /** 试跑结果：点年龄线先看能收到什么，确认之后才真改。 */
  const [preview, setPreview] = useState<FolderPreview | null>(null);
  const [previewing, setPreviewing] = useState(false);
  /** 后台心跳：下面每一行结论都建立在「后台在跑」这个前提上。 */
  const [beat, setBeat] = useState<SchedulerHealth | null>(null);
  /** Dockio 自己的登录项到底有没有登记（读的是真实注册状态，不是偏好）。 */
  const [logon, setLogon] = useState<boolean | null>(null);
  /** 系统占用「现在清一次」的确认：非空就是这一档带谨慎项，得先点头。 */
  const [junkConfirm, setJunkConfirm] = useState<RunNowPreview | null>(null);
  const load = useCallback(async () => {
    try {
      // 目录与固定目标一起取：一张表回答「我配的清理到底哪些在干活」，
      // 只列目录的话回收站/临时文件这些配了白配的目标就看不见。
      // 规则与计划也一起取：它们各自在别的页面，但「我配的这套到底哪处在干活」
      // 只有一个答案，分三页看等于让用户自己去拼。
      const [folderRows, targetRows, health, unionRows] = await Promise.all([
        cleanupFolderCheckup(days),
        cleanupTargetCheckup(days),
        cleanupSchedulerHealth(),
        cleanupCheckupUnion().catch(() => [] as CheckupUnionRow[]),
      ]);
      setRows(folderRows);
      setTargets(targetRows);
      setBeat(health);
      setUnion(unionRows);
      setFailure(null);
    } catch (err) {
      setFailure(String(err));
      setRows([]);
      setTargets([]);
      setUnion([]);
    }
  }, [days]);

  // 登录项只在停摆时才需要：在跑的机器上问一次也是白问，不问。
  useEffect(() => {
    if (beat?.state !== "stopped" || logon !== null) return;
    let alive = true;
    getAutostart()
      .then((state) => {
        if (alive) setLogon(state.enabled);
      })
      .catch(() => {
        if (alive) setLogon(null);
      });
    return () => {
      alive = false;
    };
  }, [beat?.state, logon]);

  /** 停摆的正解通常不是「去看设置」，而是「别让它在登录时不启动」。 */  const enableLogon = useCallback(async () => {
    setBusy(true);
    setFailure(null);
    setNote(null);
    try {
      await setAutostart(true);
      setLogon(true);
      setNote(t("tools.frBeatAutoDone"));
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(false);
    }
  }, [t]);

  /** 秒数说成人话：秒 / 分钟 / 小时 / 天四档就够，别在状态行里堆小数。 */
  const span = useCallback(
    (secs: number) => {
      const s = Math.max(0, Math.round(secs));
      if (s < 60) return t("tools.frSpanSec", { count: s });
      if (s < 5400) return t("tools.frSpanMin", { count: Math.round(s / 60) });
      if (s < 172_800) return t("tools.frSpanHour", { count: Math.round(s / 3600) });
      return t("tools.frSpanDay", { count: Math.round(s / 86_400) });
    },
    [t],
  );

  useEffect(() => {
    void load();
  }, [load, refreshKey]);

  /** 这处目录对应的目录规则；没有就返回 null（可能刚被删掉）。 */
  const ruleOf = useCallback(
    (row: CheckupRow) => {
      const ids = row.rule_ids ?? [];
      return (
        (settings?.rules ?? []).find(
          (rule) => rule.target === "folder" && ids.includes(rule.id),
        ) ?? null
      );
    },
    [settings],
  );

  const tune = useCallback(
    async (path: string, olderDays: number | null) => {
      setBusy(true);
      setFailure(null);
      setNote(null);
      try {
        const changed = await cleanupPlanFolderTune(path, olderDays);
        setPreview(null);
        await load();
        setNote(
          changed === 0
            ? t("tools.frTunedNone")
            : olderDays === null
              ? t("tools.frTunedRemove", { count: changed })
              : t("tools.frTunedDays", { count: changed, days: olderDays }),
        );
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, t],
  );

  /** 试跑：只读一遍目录，回答「这条年龄线现在能收到多少」。 */
  const runPreview = useCallback(async (path: string, days: number) => {
    setPreviewing(true);
    setFailure(null);
    setNote(null);
    setPreview(null);
    try {
      setPreview(await cleanupPlanFolderPreview(path, days));
    } catch (err) {
      setFailure(String(err));
    } finally {
      setPreviewing(false);
    }
  }, []);

  const enableRule = useCallback(
    async (id: string) => {
      setBusy(true);
      setFailure(null);
      setNote(null);
      try {
        const changed = await cleanupRuleSetEnabled(id, true);
        // 设置缓存是别的入口写的，这里必须回读，否则开关还显示停用。
        await Promise.all([load(), refreshSettings()]);
        setNote(changed ? t("tools.frRuleEnabled") : t("tools.frRuleAlready"));
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, refreshSettings, t],
  );

  /**
   * 固定目标：把这个目标下的规则整组打开。
   *
   * 一个目标往往挂着不止一条规则，让用户对着「3 条规则 · 0 启用」去规则页一条条点，
   * 正是这一版要消掉的零碎活。只动开关，阈值与动作原样——阈值还没被验证过。
   */
  const enableTarget = useCallback(
    async (target: string) => {
      setBusy(true);
      setFailure(null);
      setNote(null);
      try {
        const changed = await cleanupTargetEnable(target);
        await Promise.all([load(), refreshSettings()]);
        setNote(
          changed > 0
            ? t("tools.frTargetEnabled", { count: changed })
            : t("tools.frTargetAlready"),
        );
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, refreshSettings, t],
  );

  /** 固定目标：把动作改成自动执行。目标没有后台动作时后端会拒，这里只显示那句话。 */
  const setTargetAuto = useCallback(
    async (target: string) => {
      setBusy(true);
      setFailure(null);
      setNote(null);
      try {
        const changed = await cleanupTargetActionSet(target, "auto_execute");
        await Promise.all([load(), refreshSettings()]);
        setNote(
          changed > 0
            ? t("tools.frTargetAutoDone", { count: changed })
            : t("tools.frTargetAlready"),
        );
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, refreshSettings, t],
  );

  /**
   * 固定目标：现在手动清一次。只有「后台根本不会动手、但确实有清理命令」的目标
   * 会拿到这个按钮（临时文件）。这是真删——所以走红色按钮，跟别的删除动作一致。
   */
  const runTargetNow = useCallback(
    async (target: string) => {
      if (target !== "temp_files") return;
      setBusy(true);
      setFailure(null);
      setNote(null);
      try {
        const res = await cleanupTempFiles();
        await load();
        setNote(
          t("tools.frTargetRunDone", {
            count: res.removed_count,
            size: formatBytes(res.freed_bytes),
          }),
        );
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, t],
  );

  /**
   * 回执行「现在跑一次」：不等调度周期，当场真清一次。
   *
   * 回执刚说完「N 天没动手」，再让用户等一个周期去验证同一件事，等于把
   * 「到底行不行」又推后一天。跑完流水就多一条，回执当场结案。
   */
  /**
   * 系统占用的「现在清一次」先过一道预览：这一档里有谨慎项（CBS 日志、
   * Windows.old、预读取）就摆清单让人点头。返回 true 表示已经拦下、等确认。
   *
   * 别的目标一个动作对一个目录，删多删少用户心里有数，不拦。
   */
  const junkConfirmGate = useCallback(async (target: string): Promise<boolean> => {
    if (target !== "system_junk") return false;
    try {
      const pv = await cleanupTargetRunPreview(target);
      if (pv && pv.cautious.length > 0) {
        setJunkConfirm(pv);
        return true;
      }
    } catch (err) {
      setFailure(String(err));
      return true;
    }
    return false;
  }, []);

  const runReceiptNow = useCallback(
    async (target: string, scope?: string, exclude?: string[]) => {
      // 带了范围说明用户已经在弹窗里点过头，不再拦第二次。
      if (scope === undefined && (await junkConfirmGate(target))) return;
      setBusy(true);
      setFailure(null);
      setNote(null);
      try {
        const res = await cleanupTargetRunNow(target, scope, exclude);
        await load();
        setNote(
          t("tools.frReceiptRan", {
            count: res.removed,
            size: formatBytes(res.freed),
            locked: res.locked > 0 ? t("tools.frReceiptRanLocked", { count: res.locked }) : "",
          }),
        );
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, t, junkConfirmGate],
  );

  /**
   * 回执行「降门槛」：把门槛压到当前占用之下。
   *
   * 后端返回 null 是结论而不是失败——占用本来就是空的、或者门槛早就在占用之下，
   * 这两种情况降门槛没用，实话实说比给一个假成功强。
   */
  const relaxReceipt = useCallback(
    async (target: string) => {
      setBusy(true);
      setFailure(null);
      setNote(null);
      try {
        const res = await cleanupTargetThresholdRelax(target);
        await Promise.all([load(), refreshSettings()]);
        setNote(
          res
            ? t("tools.frReceiptLowered", {
                from: formatBytes(res.from),
                to: formatBytes(res.to),
                count: res.rules,
              })
            : t("tools.frReceiptLowerNone"),
        );
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, refreshSettings, t],
  );

  /**
   * 「用建议门槛」：按这台机器的实际水位把门槛定下来（占用 + 20%）。
   *
   * 这是「配了却永远不响」的正解——默认门槛是按理想机器拍的，回收站常年 1.5 GB
   * 的机器永远越不过 2 GB。数字由后端算，界面只负责显示与派发。
   */
  const applySuggest = useCallback(
    async (target: string) => {
      setBusy(true);
      setFailure(null);
      setNote(null);
      try {
        const res = await cleanupTargetThresholdApply(target);
        await Promise.all([load(), refreshSettings()]);
        setNote(
          res
            ? t("tools.frSuggestDone", {
                from: formatBytes(res.from),
                to: formatBytes(res.to),
                count: res.rules,
              })
            : t("tools.frSuggestNone"),
        );
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, refreshSettings, t],
  );

  /** 回执行「关掉这条」：判定已经给出结论，停用规则并撤守候，这行不再报。 */
  const turnOffTarget = useCallback(    async (target: string) => {
      setBusy(true);
      setFailure(null);
      setNote(null);
      try {
        const changed = await cleanupTargetRulesOff(target);
        await Promise.all([load(), refreshSettings()]);
        setNote(t("tools.frReceiptOffDone", { count: changed }));
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, refreshSettings, t],
  );

  // 「待处理」只算真有问题的那几档：固定目标里的「只提醒」是配置方式，
  // 不是故障，算进去会让每一台机器都挂着一条红字。刚处置完的「待观察」同理——
  // 用户刚按过按钮，再给他数一条问题，就是自己制造的一条假待办。
  const bad =
    (rows?.filter((row) => row.verdict !== "ok" && row.verdict !== "pending").length ?? 0) +
    targets.filter((row) =>
      // 门槛两档（够不着 / 一直被挡）是真要动手的一类，必须计入；
      // 「在等越线」是正常状态，和「只提醒」「待观察」一样不计数。
      ["unused", "silent", "thin", "unreachable", "gated", "blind"].includes(row.verdict),
    ).length;
  const total = (rows?.length ?? 0) + targets.length;

  /**
   * 归口：把一处目录的配置收到一边。
   *
   * 规则和计划同时盯一处时，先到点的那个备了批，另一个被闸门挡下——用户看到的
   * 是「这条规则一次都没跑」。两个都可能是他要的，所以这里只做二选一，不替他挑。
   */
  const handoff = useCallback(
    async (path: string, keep: "rule" | "plan") => {
      setBusy(true);
      setFailure(null);
      setNote(null);
      setPreview(null);
      try {
        const done = await cleanupFolderHandoff(path, keep);
        setOpenPath(null);
        // 规则开关和计划都在别的入口写，这里必须回读，否则界面还是旧状态。
        await Promise.all([load(), refreshSettings()]);
        setNote(
          t("tools.frHandoffDone", {
            rules: done.rules_disabled,
            plans: done.plans_tuned,
          }),
        );
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, refreshSettings, t],
  );

  /** 归口行「现在跑一次」：只有计划族会给这个出口，跑的是它自己的到点逻辑。 */
  const unionRun = useCallback(
    async (row: CheckupUnionRow) => {
      setBusy(true);
      setNote(null);
      try {
        const run = await cleanupPlanRun(row.id, false);
        setNote(
          t("tools.unRan", {
            name: row.label,
            size: formatBytes(run.freed_bytes ?? 0),
          }),
        );
        await load();
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, t],
  );

  /** 归口行「先放着」：认领这一刻的结论，到点或结论变了自动回来。 */
  const unionSnooze = useCallback(
    async (row: CheckupUnionRow) => {
      setBusy(true);
      setNote(null);
      try {
        const until = await cleanupCheckupSnooze(row.kind, row.id);
        await load();
        setNote(t("tools.unSnoozeDone", { name: row.label, when: stampDate(until) }));
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, t],
  );

  /** 一族一起先放着：十几行一条条点，等于逼用户放弃这个出口。 */
  const unionSnoozeKind = useCallback(
    async (kind: UnionKind) => {
      setBusy(true);
      setNote(null);
      try {
        const count = await cleanupCheckupSnoozeKind(kind);
        await load();
        setNote(t("tools.unFamilyDone", { count }));
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, t],
  );

  /** 单行撤销：误点一下不该只能等它自己到期。 */
  const unionBack = useCallback(
    async (row: CheckupUnionRow) => {
      setBusy(true);
      setNote(null);
      try {
        await cleanupCheckupUnsnooze(row.kind, row.id);
        await load();
        setNote(t("tools.unBackDone", { name: row.label }));
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, t],
  );

  /** 一族一起回来：族级收起一次压十几条，撤销不能只给一条条点。 */
  const unionBackKind = useCallback(
    async (kind: UnionKind) => {
      setBusy(true);
      setNote(null);
      try {
        const count = await cleanupCheckupUnsnoozeKind(kind);
        await load();
        setNote(t("tools.unFamilyBackDone", { count }));
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, t],
  );

  /** 让被放着的行全部回来：认得太多就等于把这张表关掉了，得留一个总闸。 */
  const unionUnsnoozeAll = useCallback(async () => {
    setBusy(true);
    setNote(null);
    try {
      const count = await cleanupCheckupUnsnoozeAll();
      await load();
      setNote(t("tools.unUnsnoozeAllDone", { count }));
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(false);
    }
  }, [load, t]);

  /** 归口行「关掉」：就地停用，不跳页——这一行的结论已经说完，剩的只是别再让它动。 */
  const unionOff = useCallback(
    async (row: CheckupUnionRow) => {
      setBusy(true);
      setNote(null);
      try {
        if (row.kind === "rule") {
          await cleanupRuleSetEnabled(row.id, false);
        } else {
          await cleanupPlanSetEnabled(row.id, false);
        }
        await refreshSettings();
        await load();
        setNote(t("tools.unOffDone", { name: row.label }));
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load, refreshSettings, t],
  );

  // 「先放着」的行不隐藏掉结论，只是先收起来；数出来让人知道自己藏过几条。
  const openRows = union.filter((row) => !row.snoozed);
  const parked = union.filter((row) => row.snoozed);
  const parkedRows = parked.length;
  // 族级收起只在同族还剩多条时出现：一条也摆个「一起先放着」纯属噪声。
  const families = (["rule", "plan"] as const)
    .map((kind) => ({ kind, count: openRows.filter((row) => row.kind === kind).length }))
    .filter((item) => item.count >= 2);

  return (
    <div className="card mb-3">
      <div className="mb-2 flex items-center gap-2">
        <FolderSearch className="h-4 w-4 text-secondary" />
        <span className="text-subhead text-primary">{t("tools.frTitle")}</span>
        <span className="text-footnote text-tertiary">
          {t("tools.frSubtitle", { days })}
        </span>
        {rows && total > 0 && (
          <span className="ml-auto text-footnote text-tertiary">
            {t("tools.frSummary", { total, bad })}
          </span>
        )}
      </div>

      {failure && (
        <div className="whitespace-pre-wrap break-all text-body text-danger">{failure}</div>
      )}

      {/* 前提先摆出来：下面每一行的「没跑过」都假定后台在跑。后台停着的时候，
          逐行结论全都是废的，所以先把这一条讲清楚，再谈配置。 */}
      {beat && (
        <div className="mb-2 rounded-md border border-border bg-inset px-3 py-2">
          <div className="flex flex-wrap items-center gap-2">
            <Activity className={`h-3.5 w-3.5 shrink-0 ${BEAT_COLOR[beat.state]}`} />
            <span className={`text-footnote ${BEAT_COLOR[beat.state]}`}>
              {beat.state === "running" &&
                t("tools.frBeatRunning", {
                  lapse: span(beat.interval_secs),
                  ago: span(Math.max(0, nowSecs() - beat.last_pass)),
                })}
              {beat.state === "starting" &&
                t("tools.frBeatStarting", { lapse: span(beat.interval_secs) })}
              {beat.state === "stopped" &&
                t("tools.frBeatStopped", { down: span(beat.down_secs) })}
              {beat.state === "unknown" && t("tools.frBeatUnknown")}
            </span>
            {beat.passes > 0 && (
              <span className="ml-auto font-mono text-caption text-tertiary">
                {t("tools.frBeatPasses", { count: beat.passes })}
              </span>
            )}
          </div>
          {beat.state === "stopped" && logon === false && (
            <div className="mt-1.5 flex flex-wrap items-center gap-2">
              <span className="text-caption text-tertiary">{t("tools.frBeatAutoHint")}</span>
              <button
                className="btn btn-secondary btn-sm ml-auto"
                disabled={busy}
                onClick={() => void enableLogon()}
              >
                {t("tools.frBeatAutoOn")}
              </button>
            </div>
          )}
        </div>
      )}

      {rows === null ? (
        <div className="flex items-center gap-2 text-body text-secondary">
          <Loader2 className="h-4 w-4 animate-spin" />
          {t("common.loading")}
        </div>
      ) : total === 0 ? (
        <div className="text-body text-secondary">{t("tools.frEmpty", { days })}</div>
      ) : (
        <>
          <div className="flex items-center gap-3 border-b border-border px-2 pb-1.5 text-caption text-tertiary">
            <span className="min-w-0 flex-1">{t("tools.frColPath")}</span>
            <span className="w-20 shrink-0">{t("tools.frColSource")}</span>
            <span className="w-20 shrink-0">{t("tools.frColVerdict")}</span>
            <span className="w-12 shrink-0 text-right">{t("tools.frColRuns")}</span>
            <span className="w-20 shrink-0 text-right">{t("tools.frColBytes")}</span>
            <span className="w-20 shrink-0 text-right">{t("tools.frColAvg")}</span>
            <span className="w-24 shrink-0 text-right">{t("tools.frColLast")}</span>
            <span className="w-28 shrink-0" />
          </div>
          {rows.map((row) => {
            const hasPlan = inPlans(row);
            const hasRule = inRules(row);
            const rule = hasRule ? ruleOf(row) : null;
            return (
              <Fragment key={row.path}>
                <div
                  className="flex items-center gap-3 rounded-md px-2 py-1.5 text-footnote row-hover"
                  title={t(`tools.frHint_${row.verdict}`, {
                    days: row.days,
                    size: formatBytes(row.bytes),
                    avg: row.runs > 0 ? formatBytes(Math.round(row.bytes / row.runs)) : "0 B",
                    attempts: row.attempts,
                    when: row.since ? stampDate(row.since) : "—",
                  })}
                >
                  <span className="min-w-0 flex-1 truncate text-primary">{row.path}</span>
                  <span
                    className={`w-20 shrink-0 truncate ${row.conflict ? "text-warning" : "text-tertiary"}`}
                    title={row.conflict ? t("tools.frConflictBadge") : undefined}
                  >
                    {row.sources
                      .map((source) =>
                        SOURCE_LABEL[source] ? t(SOURCE_LABEL[source]) : source,
                      )
                      .join(" + ")}
                  </span>
                  <span className={`w-20 shrink-0 text-footnote ${VERDICT_COLOR[row.verdict]}`}>
                    {t(`tools.frVerdict_${row.verdict}`)}
                  </span>
                  <span className="w-12 shrink-0 text-right font-mono text-secondary">
                    {row.runs}
                    {row.attempts > row.runs && (
                      <span className="text-tertiary">/{row.attempts}</span>
                    )}
                  </span>
                  <span className="w-20 shrink-0 text-right font-mono text-primary">
                    {formatBytes(row.bytes)}
                  </span>
                  <span className="w-20 shrink-0 text-right font-mono text-tertiary">
                    {row.runs > 0 ? formatBytes(Math.round(row.bytes / row.runs)) : "—"}
                  </span>
                  <span className="w-24 shrink-0 text-right font-mono text-secondary">
                    {stampDate(row.last_at)}
                  </span>
                  <span className="flex w-28 shrink-0 items-center justify-end gap-1">
                    <button
                      className="btn-ghost btn-sm"
                      onClick={() => onDrill(row.path)}
                      title={t("tools.frDrillHint")}
                    >
                      {t("tools.frDrill")}
                    </button>
                    {(hasPlan || hasRule) && (
                      <button
                        className={`btn-ghost btn-sm ${openPath === row.path ? "text-accent" : ""}`}
                        onClick={() => {
                          setNote(null);
                          setPreview(null);
                          setOpenPath(openPath === row.path ? null : row.path);
                        }}
                        title={t("tools.frTuneHint")}
                      >
                        {t("tools.frTune")}
                      </button>
                    )}
                  </span>
                </div>
                {row.outcome ? (
                  <div
                    className={`pb-1.5 pl-2 text-caption ${RECEIPT_COLOR[row.outcome as ReceiptOutcome] ?? "text-tertiary"}`}
                  >
                    {t(`tools.frReceipt_${row.outcome}`, {
                      when: row.since ? stampDate(row.since) : "—",
                      at: row.first_after ? stampDate(row.first_after) : "—",
                      age: daysSince(row.since),
                      size: formatBytes(row.first_bytes ?? 0),
                    })}
                  </div>
                ) : null}
                {openPath === row.path && (
                  <div className="mb-1 ml-2 space-y-1.5 rounded-md border border-border px-3 py-2">
                    <div className="text-footnote text-secondary">
                      {t("tools.frTuneTitle", { path: row.path })}
                    </div>
                    {row.conflict && (
                      <div className="space-y-1.5 rounded-md bg-inset px-2 py-1.5">
                        <div className="text-footnote text-warning">
                          {t("tools.frConflictTitle")}
                        </div>
                        <div className="text-caption text-tertiary">
                          {t("tools.frConflictBody")}
                        </div>
                        <div className="flex flex-wrap items-center gap-2">
                          <button
                            className="btn btn-secondary btn-sm"
                            disabled={busy}
                            onClick={() => void handoff(row.path, "rule")}
                            title={t("tools.frKeepRuleHint")}
                          >
                            {t("tools.frKeepRule")}
                          </button>
                          <button
                            className="btn btn-secondary btn-sm"
                            disabled={busy}
                            onClick={() => void handoff(row.path, "plan")}
                            title={t("tools.frKeepPlanHint")}
                          >
                            {t("tools.frKeepPlan")}
                          </button>
                        </div>
                      </div>
                    )}
                    {hasPlan && (
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="w-8 shrink-0 text-caption text-tertiary">
                          {t("tools.frSourcePlan")}
                        </span>
                        {TUNE_DAYS.map((value) => (
                          <button
                            key={value}
                            className="btn btn-secondary btn-sm"
                            disabled={busy || previewing}
                            onClick={() => void runPreview(row.path, value)}
                          >
                            {t("tools.frPreviewDays", { days: value })}
                          </button>
                        ))}
                        <button
                          className="btn btn-danger btn-sm"
                          disabled={busy}
                          onClick={() => void tune(row.path, null)}
                        >
                          {t("tools.frTuneRemove")}
                        </button>
                      </div>
                    )}
                    {hasPlan && (
                      <div className="text-caption text-tertiary">{t("tools.frTuneFootnote")}</div>
                    )}
                    {hasPlan && row.dry > 0 && (
                      <div className="text-caption text-warning">
                        {t("tools.frTuneDry", { count: row.dry })}
                      </div>
                    )}
                    {hasRule && (
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="w-8 shrink-0 text-caption text-tertiary">
                          {t("tools.frSourceRule")}
                        </span>
                        {onGoRule && rule && (
                          <button
                            className="btn btn-secondary btn-sm"
                            disabled={busy}
                            onClick={() => onGoRule(rule.id)}
                          >
                            {t("tools.frGoRule")}
                          </button>
                        )}
                        {rule && !rule.enabled && (
                          <button
                            className="btn btn-accent btn-sm"
                            disabled={busy}
                            onClick={() => void enableRule(rule.id)}
                          >
                            {t("tools.frEnableRule")}
                          </button>
                        )}
                        {rule && (
                          <button
                            className="btn btn-secondary btn-sm"
                            disabled={busy || previewing}
                            onClick={() => void runPreview(row.path, rule.older_days ?? 30)}
                          >
                            {t("tools.frRulePreview", { days: rule.older_days ?? 30 })}
                          </button>
                        )}
                        {!rule && (
                          <span className="text-caption text-tertiary">
                            {t("tools.frRuleMissing")}
                          </span>
                        )}
                      </div>
                    )}
                    {previewing && (
                      <div className="flex items-center gap-1.5 text-caption text-tertiary">
                        <Loader2 className="h-3 w-3 animate-spin" />
                        {t("tools.frPreviewing")}
                      </div>
                    )}
                    {preview && preview.path === row.path && (
                      <div className="rounded-md bg-inset px-2 py-1.5" title={preview.note}>
                        <div
                          className={`text-footnote ${preview.files > 0 ? "text-primary" : "text-secondary"}`}
                        >
                          {preview.files > 0
                            ? t("tools.frPreviewHit", {
                                days: preview.older_days,
                                files: preview.files,
                                size: formatBytes(preview.bytes),
                              })
                            : t("tools.frPreviewEmpty", { days: preview.older_days })}
                        </div>
                        <div className="mt-1 flex items-center gap-2">
                          {preview.files > 0 && (
                            <button
                              className="btn btn-accent btn-sm"
                              disabled={busy}
                              onClick={() => void tune(row.path, preview.older_days)}
                            >
                              {t("tools.frPreviewApply", { days: preview.older_days })}
                            </button>
                          )}
                          <button
                            className="btn-ghost btn-sm"
                            onClick={() => setPreview(null)}
                          >
                            {t("tools.frPreviewCancel")}
                          </button>
                        </div>
                      </div>
                    )}
                  </div>
                )}
              </Fragment>
            );
          })}
          {/* 固定目标：回收站 / 缩略图 / 临时文件 / 搜索索引。
              只提醒的目标也占一行——用户配完以为会自动清，不写出来就永远等不到。 */}
          {targets.map((row) => {
            // 后端算好的处置按钮；空数组说明这一行配置没问题，没什么可点的。
            const actions = row.actions ?? [];
            const open = openTarget === row.target;
            return (
              <Fragment key={`target:${row.target}`}>
                <div
                  className="flex items-center gap-3 rounded-md px-2 py-1.5 text-footnote row-hover"
                  title={t(`tools.frHint_${row.verdict}`, {
                    days: row.days,
                    size: formatBytes(row.bytes),
                    avg: row.runs > 0 ? formatBytes(Math.round(row.bytes / row.runs)) : "0 B",
                    attempts: row.attempts,
                    when: row.since ? stampDate(row.since) : "—",
                    // 门槛两档的说明要说「现在多少、门槛多少」：这两个数在手边，
                    // 不能让用户自己去规则页翻。
                    used: formatBytes(Math.max(0, row.used_bytes ?? 0)),
                    now: row.threshold == null ? "—" : formatBytes(row.threshold),
                    // 「读不到」这一档必须说清后台确实在评估，否则用户会以为没在跑。
                    seen: row.eval_seen ?? 0,
                    at: row.eval_last ? stampMinute(row.eval_last) : "—",
                  })}
                >
                  <span className="flex min-w-0 flex-1 items-center gap-2">
                    <span className="truncate text-primary">
                      {t(TARGET_LABEL[row.target] ?? row.target)}
                    </span>
                    <span className="shrink-0 text-caption text-tertiary">
                      {t("tools.frTargetRules", { rules: row.rules, on: row.enabled })}
                    </span>
                  </span>
                  <span className="w-20 shrink-0 truncate text-tertiary">
                    {t("tools.frSourceRule")}
                  </span>
                  <span className={`w-20 shrink-0 text-footnote ${VERDICT_COLOR[row.verdict]}`}>
                    {t(`tools.frVerdict_${row.verdict}`)}
                  </span>
                  <span className="w-12 shrink-0 text-right font-mono text-secondary">
                    {row.runs}
                    {row.attempts > row.runs && (
                      <span className="text-tertiary">/{row.attempts}</span>
                    )}
                  </span>
                  <span className="w-20 shrink-0 text-right font-mono text-primary">
                    {formatBytes(row.bytes)}
                  </span>
                  <span className="w-20 shrink-0 text-right font-mono text-tertiary">
                    {row.runs > 0 ? formatBytes(Math.round(row.bytes / row.runs)) : "—"}
                  </span>
                  <span className="w-24 shrink-0 text-right font-mono text-secondary">
                    {stampDate(row.last_at)}
                  </span>
                  <span className="flex w-28 shrink-0 items-center justify-end gap-1">
                    {actions.length > 0 && (
                      <button
                        className={`btn-ghost btn-sm ${open ? "text-accent" : ""}`}
                        onClick={() => {
                          setNote(null);
                          setOpenTarget(open ? null : row.target);
                        }}
                        title={t("tools.frTargetFixHint")}
                      >
                        {t("tools.frFix")}
                      </button>
                    )}
                    {onGoRule && row.rule_ids && row.rule_ids.length > 0 && (
                      <button
                        className="btn-ghost btn-sm"
                        onClick={() => onGoRule(row.rule_ids?.[0] ?? "")}
                      >
                        {t("tools.frGoRule")}
                      </button>
                    )}
                  </span>
                </div>
                {row.outcome ? (
                  <div className="flex items-center gap-2 pb-1.5 pl-2 text-caption">
                    <span
                      className={`min-w-0 flex-1 ${RECEIPT_COLOR[row.outcome as ReceiptOutcome] ?? "text-tertiary"}`}
                    >
                      {t(`tools.frReceipt_${row.outcome}`, {
                        when: row.since ? stampDate(row.since) : "—",
                        at: row.first_after ? stampDate(row.first_after) : "—",
                        age: daysSince(row.since),
                        size: formatBytes(row.first_bytes ?? 0),
                      })}
                    </span>
                    {/* 回执只说成没成，出口还得给：知道「没删到」却无处可点，
                        用户只能自己去规则页猜一个门槛数字。 */}
                    {(row.receipt_actions ?? []).length > 0 && (
                      <span className="flex shrink-0 items-center gap-1">
                        {row.receipt_actions?.includes("run_now") && (
                          <button
                            className="btn btn-secondary btn-sm"
                            disabled={busy}
                            onClick={() => void runReceiptNow(row.target)}
                          >
                            {t("tools.frReceiptRun")}
                          </button>
                        )}
                        {row.receipt_actions?.includes("tune") && (
                          <button
                            className="btn btn-secondary btn-sm"
                            disabled={busy}
                            onClick={() => void relaxReceipt(row.target)}
                          >
                            {t("tools.frReceiptLower")}
                          </button>
                        )}
                        {row.receipt_actions?.includes("off") && (
                          <button
                            className="btn-ghost btn-sm text-danger"
                            disabled={busy}
                            onClick={() => void turnOffTarget(row.target)}
                          >
                            {t("tools.frReceiptOff")}
                          </button>
                        )}
                      </span>
                    )}
                  </div>
                ) : null}
                {open && (
                  <div className="mb-1 ml-2 space-y-1.5 rounded-md border border-border px-3 py-2">
                    <div className="text-footnote text-secondary">
                      {t("tools.frTargetFixTitle", {
                        target: t(TARGET_LABEL[row.target] ?? row.target),
                      })}
                    </div>
                    <div className="text-caption text-tertiary">
                      {t(`tools.frHint_${row.verdict}`, {
                        days: row.days,
                        size: formatBytes(row.bytes),
                        avg: row.runs > 0 ? formatBytes(Math.round(row.bytes / row.runs)) : "0 B",
                        attempts: row.attempts,
                        used: formatBytes(row.used_bytes ?? 0),
                        now: formatBytes(row.threshold ?? 0),
                        seen: row.eval_seen ?? 0,
                        at: row.eval_last ? stampMinute(row.eval_last) : "—",
                      })}
                    </div>
                    {/* 后台到底看没看这条配置：这句话此前没有一处写出来，于是
                        「规则坏了」和「后台还没轮到」在界面上长得一模一样。 */}
                    <div
                      className="text-caption text-tertiary"
                      data-target-eval={row.eval_last ?? 0}
                      data-target-eval-seen={row.eval_seen ?? 0}
                    >
                      {(row.eval_last ?? 0) > 0
                        ? t("tools.frEvalLast", {
                            at: stampMinute(row.eval_last ?? 0),
                            seen: row.eval_seen ?? 0,
                          })
                        : t("tools.frEvalNever")}
                    </div>
                    {/* 「占多少」和「这一轮会清多少」是两个数。只报占用，用户会把
                        「有 460 MB 却只自动清 13 MB」看成规则偷懒；所以把按下的那块
                        单独摆出来，并在同处给出口。 */}
                    {(row.held_bytes ?? 0) > 0 && (
                      <div className="flex flex-wrap items-center gap-2">
                        <span
                          className="text-caption text-warning"
                          data-target-held={row.held_bytes}
                        >
                          {t("tools.frTargetHeld", {
                            wide: formatBytes((row.used_bytes ?? 0) + (row.held_bytes ?? 0)),
                            held: formatBytes(row.held_bytes ?? 0),
                            auto: formatBytes(row.used_bytes ?? 0),
                          })}
                        </span>
                        {onGoJunk && (
                          <button className="btn-ghost btn-sm" onClick={onGoJunk}>
                            {t("tools.frTargetHeldGo")}
                          </button>
                        )}
                      </div>
                    )}
                    {/* 主出口：一次把这一批清掉，删什么、能腾多少先说清，
                        与规则页共用同一个组件——两处各写一套迟早对不上。 */}
                    <CarefulBatchAction target={row.target} onDone={load} />
                    {/* 出口给了就得回来说这一下去哪了：只说「还剩多少」，
                        用户清完回来分不清「清掉了」和「本来就没那么多」。 */}
                    {(row.held_bytes ?? 0) > 0 || (row.held_cleared_at ?? 0) > 0 ? (
                      <div
                        className="text-caption text-tertiary"
                        data-held-cleared={row.held_cleared_at ?? 0}
                      >
                        {(row.held_cleared_at ?? 0) > 0
                          ? t("tools.frHeldCleared", {
                              at: stampMinute(row.held_cleared_at ?? 0),
                              size: formatBytes(row.held_cleared_bytes ?? 0),
                              count: row.held_cleared_items ?? 0,
                            })
                          : t("tools.frHeldNeverCleared")}
                      </div>
                    ) : null}
                    <div className="flex flex-wrap items-center gap-2">
                      {actions.includes("enable") && (
                        <button
                          className="btn btn-accent btn-sm"
                          disabled={busy}
                          onClick={() => void enableTarget(row.target)}
                        >
                          {t("tools.frTargetEnable", { count: row.rules })}
                        </button>
                      )}
                      {actions.includes("auto") && (
                        <button
                          className="btn btn-accent btn-sm"
                          disabled={busy}
                          onClick={() => void setTargetAuto(row.target)}
                        >
                          {t("tools.frTargetAuto", { count: row.rules })}
                        </button>
                      )}
                      {actions.includes("run_now") && (
                        <button
                          className="btn btn-danger btn-sm"
                          disabled={busy}
                          onClick={() => void runTargetNow(row.target)}
                          title={t("tools.frTargetRunHint")}
                        >
                          {t("tools.frTargetRun")}
                        </button>
                      )}
                      {actions.includes("tune") && (row.suggested_bytes ?? 0) > 0 && (
                        <button
                          className="btn btn-accent btn-sm"
                          disabled={busy}
                          onClick={() => void applySuggest(row.target)}
                          title={t("tools.frSuggestHint", {
                            used: formatBytes(row.used_bytes ?? 0),
                            occupied: formatBytes(
                              (row.used_bytes ?? 0) + (row.held_bytes ?? 0),
                            ),
                            now: formatBytes(row.threshold ?? 0),
                          })}
                        >
                          {t("tools.frSuggest", {
                            size: formatBytes(row.suggested_bytes ?? 0),
                          })}
                        </button>
                      )}
                      {actions.includes("off") && (
                        <button
                          className="btn-ghost btn-sm text-danger"
                          disabled={busy}
                          onClick={() => void turnOffTarget(row.target)}
                        >
                          {t("tools.frTargetOff")}
                        </button>
                      )}
                      {actions.includes("go_log") && onDrillTarget && (
                        <button
                          className="btn btn-secondary btn-sm"
                          onClick={() => onDrillTarget(row.target)}
                        >
                          {t("tools.frDrill")}
                        </button>
                      )}
                      {onGoRule && row.rule_ids && row.rule_ids.length > 0 && (
                        <button
                          className="btn btn-secondary btn-sm"
                          onClick={() => onGoRule(row.rule_ids?.[0] ?? "")}
                        >
                          {t("tools.frGoRule")}
                        </button>
                      )}
                    </div>
                    {/* 门槛够不着是一条**事实**，和「配没配、开没开」正交：默认门槛按理想机器拍的，
                        这条线一旦越不过，前面的按钮点得再对也不会响。所以它自己带一条建议线。
                        verdict 已经是 unreachable 时上面按钮组里已经有了，别重复。 */}
                    {!actions.includes("tune") && (row.suggested_bytes ?? 0) > 0 && (
                      <div className="flex flex-wrap items-center gap-2 border-t border-border pt-1.5">
                        <span className="min-w-0 flex-1 text-caption text-tertiary">
                          {t("tools.frSuggestHint", {
                            used: formatBytes(row.used_bytes ?? 0),
                            occupied: formatBytes(
                              (row.used_bytes ?? 0) + (row.held_bytes ?? 0),
                            ),
                            now: formatBytes(row.threshold ?? 0),
                          })}
                        </span>
                        <button
                          className="btn btn-secondary btn-sm"
                          disabled={busy}
                          onClick={() => void applySuggest(row.target)}
                        >
                          {t("tools.frSuggest", {
                            size: formatBytes(row.suggested_bytes ?? 0),
                          })}
                        </button>
                      </div>
                    )}
                  </div>
                )}
              </Fragment>
            );
          })}
          {note && <div className="mt-2 text-footnote text-success">{note}</div>}
          {bad > 0 && onGoPlans && (
            <div className="mt-2 flex items-center gap-2 border-t border-border px-2 pt-2">
              <span className="text-footnote text-tertiary">
                {t("tools.frFixHint", { bad })}
              </span>
              <button className="btn btn-secondary btn-sm ml-auto" onClick={onGoPlans}>
                {t("tools.frGoPlans")}
              </button>
            </div>
          )}
        </>
      )}
      {/* 规则与计划：这两族的结论原本只在各自页面，体检页只认目录与固定目标。
          放在这里是为了让「哪几处配了白配」一个屏幕说得完。顺序由后端给。 */}
      {union.length > 0 && (
        <div className="mt-3 border-t border-border pt-2">
          <div className="mb-1.5 flex flex-wrap items-center gap-2">
            <ListChecks className="h-4 w-4 text-secondary" />
            <span className="text-subhead text-primary">{t("tools.unTitle")}</span>
            <span className="text-footnote text-tertiary">{t("tools.unSubtitle")}</span>
            <span className="ml-auto text-footnote text-tertiary">
              {t("tools.unSummary", { count: union.length })}
            </span>
            {parkedRows > 0 && (
              <button
                className="btn-ghost btn-sm"
                disabled={busy}
                onClick={() => void unionUnsnoozeAll()}
              >
                {t("tools.unSnoozeAll", { count: parkedRows })}
              </button>
            )}
          </div>
          {families.length > 0 && (
            <div className="mb-1 flex flex-wrap items-center gap-1.5">
              {families.map(({ kind, count }) => (
                <button
                  key={kind}
                  className="btn-ghost btn-sm"
                  disabled={busy}
                  onClick={() => void unionSnoozeKind(kind)}
                >
                  {t("tools.unFamily", {
                    kind: t(kind === "rule" ? "tools.unKindRule" : "tools.unKindPlan"),
                    count,
                  })}
                </button>
              ))}
            </div>
          )}
          {openRows.map((row) => (
            <div
              key={`${row.kind}:${row.id}`}
              className="border-t border-border py-2 first:border-t-0"
            >
              <div className="flex flex-wrap items-baseline gap-2">
                <span className="badge">
                  {row.kind === "rule" ? t("tools.unKindRule") : t("tools.unKindPlan")}
                </span>
                <span
                  className="min-w-0 flex-1 truncate text-body text-primary"
                  title={row.label}
                >
                  {row.kind === "rule"
                    ? t(TARGET_LABEL[row.target] ?? row.target, { defaultValue: row.label })
                    : row.label}
                </span>
                {!row.enabled && (
                  <span className="text-caption text-tertiary">{t("tools.unDisabled")}</span>
                )}
                <span className={`text-footnote ${RECEIPT_COLOR[row.outcome] ?? "text-tertiary"}`}>
                  {t(`tools.unOut_${row.outcome || "none"}`)}
                </span>
              </div>
              <div className="mt-1 flex flex-wrap items-center gap-2 text-caption text-tertiary">
                {row.since > 0 && <span>{t("tools.unSince", { when: stampDate(row.since) })}</span>}
                {row.bytes > 0 && (
                  <span>{t("tools.unFreed", { size: formatBytes(row.bytes) })}</span>
                )}
                {row.verdict && <span>{t("tools.unVerdict", { verdict: row.verdict })}</span>}
                {row.note && (
                  <span className="min-w-0 truncate" title={row.note}>
                    {row.note}
                  </span>
                )}
                <div className="ml-auto flex flex-wrap gap-1.5">
                  {row.actions.includes("run_now") && (
                    <button
                      className="btn btn-secondary btn-sm"
                      disabled={busy}
                      onClick={() => void unionRun(row)}
                    >
                      {t("tools.frReceiptRun")}
                    </button>
                  )}
                  {row.actions.includes("tune") && (
                    <button
                      className="btn btn-secondary btn-sm"
                      disabled={busy || !onGoRule}
                      onClick={() => onGoRule?.(row.id)}
                    >
                      {t("tools.unTune")}
                    </button>
                  )}
                  {row.actions.includes("edit") && (
                    <button
                      className="btn btn-secondary btn-sm"
                      disabled={busy}
                      onClick={() =>
                        row.kind === "rule" ? onGoRule?.(row.id) : onGoPlans?.()
                      }
                    >
                      {t("tools.unEdit")}
                    </button>
                  )}
                  {row.actions.includes("go_log") && (
                    <button
                      className="btn-ghost btn-sm"
                      disabled={busy}
                      onClick={() =>
                        row.kind === "rule" ? onGoRule?.(row.id) : onGoPlans?.()
                      }
                    >
                      {t("tools.unLog")}
                    </button>
                  )}
                  {row.actions.includes("off") && (
                    <button
                      className="btn-ghost btn-sm text-danger"
                      disabled={busy}
                      onClick={() => void unionOff(row)}
                    >
                      {t("tools.frReceiptOff")}
                    </button>
                  )}
                  {/* 认领不是隐藏：到点回来，结论一变也回来。 */}
                  <button
                    className="btn-ghost btn-sm"
                    disabled={busy}
                    onClick={() => void unionSnooze(row)}
                  >
                    {t("tools.unSnooze")}
                  </button>
                </div>
              </div>
            </div>
          ))}
          {parkedRows > 0 && (
            <div className="mt-1 border-t border-border pt-1.5">
              <button
                className="btn-ghost btn-sm"
                onClick={() => setShowParked((v) => !v)}
              >
                {showParked
                  ? t("tools.unParkedHide")
                  : t("tools.unParkedToggle", { count: parkedRows })}
              </button>
              {showParked &&
                (["rule", "plan"] as const)
                  .filter((kind) => parked.filter((row) => row.kind === kind).length >= 2)
                  .map((kind) => (
                    <button
                      key={`back:${kind}`}
                      className="btn-ghost btn-sm ml-1.5"
                      disabled={busy}
                      onClick={() => void unionBackKind(kind)}
                    >
                      {t("tools.unFamilyBack", {
                        kind: t(kind === "rule" ? "tools.unKindRule" : "tools.unKindPlan"),
                      })}
                    </button>
                  ))}
              {showParked &&
                parked.map((row) => (
                  <div
                    key={`parked:${row.kind}:${row.id}`}
                    className="flex flex-wrap items-baseline gap-2 py-1 opacity-70"
                  >
                    <span className="badge">
                      {row.kind === "rule" ? t("tools.unKindRule") : t("tools.unKindPlan")}
                    </span>
                    <span
                      className="min-w-0 flex-1 truncate text-caption text-secondary"
                      title={row.label}
                    >
                      {row.label}
                    </span>
                    <span className="text-caption text-tertiary">
                      {t(`tools.unOut_${row.outcome || "none"}`)}
                      {row.snooze_until > 0 &&
                        ` · ${t("tools.unParkedUntil", { when: stampDate(row.snooze_until) })}`}
                    </span>
                    <button
                      className="btn-ghost btn-sm"
                      disabled={busy}
                      onClick={() => void unionBack(row)}
                    >
                      {t("tools.unBack")}
                    </button>
                  </div>
                ))}
            </div>
          )}
        </div>
      )}
      {junkConfirm && (
        <JunkRunConfirmDialog
          preview={junkConfirm}
          busy={busy}
          onCancel={() => setJunkConfirm(null)}
          onConfirm={() => {
            const pv = junkConfirm;
            setJunkConfirm(null);
            void runReceiptNow(pv.target, pv.scope, pv.excluded);
          }}
        />
      )}
    </div>
  );
}
