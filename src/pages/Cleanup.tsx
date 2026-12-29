import { useCallback, useEffect, useRef, useState } from "react";
import {
  Trash2,
  ImageIcon,
  FolderX,
  RefreshCw,
  Sparkles,
  ShieldCheck,
  Check,
  History,
  type LucideIcon,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router-dom";
import { PageHeader } from "@/components/PageHeader";
import { ConfirmButton } from "@/components/ConfirmButton";
import { useWindowVisible } from "@/hooks/useWindowVisible";
import {
  queryRecycleBin,
  queryThumbnailCache,
  queryTempFiles,
  scanTempFiles,
  formatBytes,
  cleanupLogLastClears,
  cleanupLogSummary,
  type CleanupLastClear,
  type CleanupLogSummary,
  type RecycleBinInfo,
  type ThumbnailCacheInfo,
  type TempFilesInfo,
} from "@/bridge/tauri";
import {
  bindCleanupProgress,
  useCleanupStore,
  type CleanupKey,
  type CleanupStep,
} from "@/stores/cleanup.store";

interface CleanupRow {
  key: CleanupKey;
  titleKey: string;
  descKey: string;
  icon: LucideIcon;
  tone: string;
  size: number | null;
  count: number | null;
  cleanable: boolean;
}

/**
 * 账卡要列的项，顺序与后端 `CLEAR_KEYS` 一致。
 *
 * 清理页三项能在本页重来（`here`），系统占用 / WSL 压缩是工具页的活（`view`）：
 * 后者的去处常驻在行里（`scopeKey` 那一行的右端），不给假按钮——清理页调不动它们的
 * 提权与确认流程，但「去哪能真做这件事」不必等失败才给。
 */
interface LedgerItem {
  key: string;
  labelKey: string;
  here?: CleanupKey;
  view?: "systemJunk" | "wsl";
  /** 这一项管什么范围：只有工具页两项有（本页三项的名字自己就说完了）。 */
  scopeKey?: string;
}

const LEDGER_ITEMS: LedgerItem[] = [
  { key: "recycle_bin", labelKey: "cleanup.recycleBin", here: "recycleBin" },
  { key: "thumbnail_cache", labelKey: "cleanup.thumbnail", here: "thumbnail" },
  { key: "temp_files", labelKey: "cleanup.temp", here: "temp" },
  {
    key: "system_junk",
    labelKey: "cleanup.ledgerSystemJunk",
    view: "systemJunk",
    scopeKey: "cleanup.scopeSystemJunk",
  },
  {
    key: "wsl_compact",
    labelKey: "cleanup.ledgerWsl",
    view: "wsl",
    scopeKey: "cleanup.scopeWsl",
  },
];

function fmtSpan(ms: number): string {
  const total = Math.max(0, Math.round(ms / 1000));
  const m = Math.floor(total / 60);
  const s = total % 60;
  return m > 0 ? `${m}:${String(s).padStart(2, "0")}` : `${s}s`;
}

/** 百分比：只有知道总量的项才给，拿不到就返回 null（界面画不确定态）。 */
function stepPercent(step: CleanupStep): number | null {
  if (step.total <= 0) return null;
  return Math.min(100, Math.round((step.done / step.total) * 100));
}

/**
 * 剩余时间按**本项**速率推：`已删 / 已用` 得到每秒处理量，再乘剩余件数。
 *
 * 前置条件写在签名里：件数太少时速率不稳（前 3 个文件可能刚好都很大），
 * 这时候与其给一个跳来跳去的「还要 8 分钟」，不如老实说「估算中」。
 */
function stepEtaMs(step: CleanupStep, now: number): number | null {
  if (step.startedAt === null || step.total <= 0 || step.done < 20) return null;
  const elapsed = now - step.startedAt;
  if (elapsed <= 0) return null;
  const rate = step.done / elapsed;
  if (!Number.isFinite(rate) || rate <= 0) return null;
  return Math.round((step.total - step.done) / rate);
}

export function Cleanup() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const [bin, setBin] = useState<RecycleBinInfo | null>(null);
  const [thumb, setThumb] = useState<ThumbnailCacheInfo | null>(null);
  const [temp, setTemp] = useState<TempFilesInfo | null>(null);
  const [selected, setSelected] = useState<Record<CleanupKey, boolean>>({
    recycleBin: true,
    thumbnail: true,
    temp: false,
  });
  const [scanning, setScanning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** 台账里各项「上次清理」：回执只活在本进程，重启后要靠它认得出来。 */
  const [lastClears, setLastClears] = useState<CleanupLastClear[]>([]);
  /** 近 30 天手动清理的次数与总量：概览卡用，页面上没有第二处说这件事。 */
  const [manualTally, setManualTally] = useState<CleanupLogSummary | null>(null);

  // 运行态在 store 里：页面卸载再挂回来，这里读到的仍是同一趟清理。
  const running = useCleanupStore((s) => s.running);
  const steps = useCleanupStore((s) => s.steps);
  const receipt = useCleanupStore((s) => s.receipt);
  const startRun = useCleanupStore((s) => s.start);

  useEffect(() => {
    bindCleanupProgress();
  }, []);

  /** 上一次把数字量进来的时刻：用它判断「回执比读数新」，决定要不要补一次刷新。 */
  const numbersAt = useRef(0);

  /** 最近一次拿到的回收站读数：effect 里靠它判断「这数是不是刚量过」。 */
  const binRef = useRef<RecycleBinInfo | null>(null);

  /**
   * `force = false` 读的是缓存（后端按卷缓存五分钟、按快照缓存六小时）。
   * 缓存本身没错——真机上 E: 有八千项时全盘问一遍要几十秒——错的是拿旧数字
   * 冒充「现在就是这么多」：六小时前量到 0，用户自己删了文件进回收站，卡片
   * 仍然写 0 项。所以进页面先用缓存把数字摆出来，再在后台真量一次覆盖它，
   * 并且把「统计于什么时候」写在数字旁边。
   */
  const refresh = useCallback(async (force = false) => {
    setError(null);
    // Load each target on its own so one blocked probe cannot freeze the page.
    await Promise.allSettled([
      queryRecycleBin(force)
        .then((info) => {
          binRef.current = info;
          setBin(info);
        })
        .catch((e) => setError(String(e))),
      queryThumbnailCache()
        .then(setThumb)
        .catch((e) => setError(String(e))),
    ]);
    numbersAt.current = Date.now();
  }, []);

  /**
   * 账上的事实：各项上次清成什么样、近 30 天手动清了几次。
   *
   * 这两件与「现在有多少」分开取：账是磁盘读，量是逐项目录走盘，谁慢都不该
   * 拖住另一个。取不到就保持空——空着等于「不知道」，不拿 0 冒充。
   */
  const loadLedger = useCallback(async () => {
    await Promise.allSettled([
      cleanupLogLastClears()
        .then(setLastClears)
        .catch(() => {}),
      cleanupLogSummary(30)
        .then(setManualTally)
        .catch(() => {}),
    ]);
  }, []);

  // Temp size is a heavy background walk: seed from cache, then refill through a
  // TTL-gated refresh. 窗口不可见（托盘 / `--autostart`）时不起全量走盘——
  // %TEMP% 17.2 万文件，真机上走一遍就是几分钟一个核。
  const visible = useWindowVisible();
  useEffect(() => {
    let cancelled = false;

    /**
     * 先把缓存里的数字摆上屏（快，但可能是六小时前的），确认它不是刚量的，
     * 再在后台真量一次把它顶掉。中途离开页面就不再覆盖。
     */
    const seedThenMeasure = async () => {
      await refresh();
      if (cancelled) return;
      const at = binRef.current?.measured_at ?? 0;
      if (Date.now() / 1000 - at < 60) return;
      await refresh(true);
    };
    void seedThenMeasure();

    void loadLedger();
    queryTempFiles()
      .then((cached) => {
        if (!cancelled && cached) setTemp(cached);
      })
      .catch(() => {});
    if (visible) {
      scanTempFiles(false)
        .then((info) => {
          if (!cancelled && info) setTemp(info);
        })
        .catch(() => {});
    }
    return () => {
      cancelled = true;
    };
  }, [refresh, visible]);

  /** 一趟清理跑完（含在别的页面跑完、切回来才看到）：数字必须重取。 */
  const wasRunning = useRef(running);
  useEffect(() => {
    if (wasRunning.current && !running) {
      void refresh();
      // 这一趟刚落的账必须一并重取：不取的话，回执说「清了」而账上还是上一次。
      void loadLedger();
      queryTempFiles()
        .then((cached) => cached && setTemp(cached))
        .catch(() => {});
    }
    wasRunning.current = running;
  }, [running, refresh, loadLedger]);

  /** 挂载时就有比读数新的回执（清理是在别的页面跑完的）：补一次刷新。 */
  useEffect(() => {
    if (receipt && receipt.finishedAt > numbersAt.current) {
      void refresh();
      void loadLedger();
      queryTempFiles()
        .then((cached) => cached && setTemp(cached))
        .catch(() => {});
    }
  }, [receipt, refresh, loadLedger]);

  /** 运行中的秒针：剩余时间与「已用」都要走，但只在跑的时候起定时器。 */
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!running) return;
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [running]);

  /** 用户按「重新统计」= 明确要最新数字，这里才允许真走一遍 %TEMP%。 */
  const recount = async () => {
    setScanning(true);
    setError(null);
    try {
      // 按钮叫「重新统计」就得真量：回收站也要跳过缓存问一次系统，
      // 否则用户按了按钮，看到的还是六小时前的快照。
      await refresh(true);
      await loadLedger();
      const info = await scanTempFiles(true);
      if (info) setTemp(info);
    } catch (e) {
      setError(String(e));
    } finally {
      setScanning(false);
    }
  };

  const rows: CleanupRow[] = [
    {
      key: "recycleBin",
      titleKey: "cleanup.recycleBin",
      descKey: "cleanup.recycleBinDesc",
      icon: Trash2,
      tone: "teal",
      size: bin?.size_bytes ?? null,
      count: bin?.item_count ?? null,
      cleanable: true,
    },
    {
      key: "thumbnail",
      titleKey: "cleanup.thumbnail",
      descKey: "cleanup.thumbnailDesc",
      icon: ImageIcon,
      tone: "violet",
      size: thumb?.size_bytes ?? null,
      count: thumb?.file_count ?? null,
      cleanable: true,
    },
    {
      key: "temp",
      titleKey: "cleanup.temp",
      descKey: "cleanup.tempDesc",
      icon: FolderX,
      tone: "orange",
      size: temp?.size_bytes ?? null,
      count: temp?.file_count ?? null,
      cleanable: true,
    },
  ];

  const titleOf = (key: CleanupKey) =>
    t(key === "recycleBin" ? "cleanup.recycleBin" : key === "thumbnail" ? "cleanup.thumbnail" : "cleanup.temp");

  const selectedCleanable = rows.filter((r) => r.cleanable && selected[r.key]);
  const reclaimable = selectedCleanable.reduce((sum, r) => sum + (r.size ?? 0), 0);

  // 摊分：分母取当前清单里各项之和，而不是概览的「预计可释放」——后者是另一处
  // 口径（可能含没列出来的项），拿它当分母会出现三张卡加起来不到 100% 的怪账。
  const rowsTotal = rows.reduce((sum, r) => sum + (r.size ?? 0), 0);
  const shareOf = (size: number | null) =>
    size === null || rowsTotal <= 0 ? null : size / rowsTotal;
  /** 占比读数：真有量但不足 1% 时写「<1」，别把 7 MB 说成 0%。 */
  const shareText = (share: number) => {
    const pct = Math.round(share * 100);
    return pct === 0 && share > 0 ? "<1" : String(pct);
  };

  const toggle = (key: CleanupKey) => setSelected((s) => ({ ...s, [key]: !s[key] }));

  /** 账上的时刻 → 「今天 14:32 / 昨天 / 3 天前 / 2026-12-02」。今天之内才报时分。 */
  const agoText = (at: number) => {
    const ms = at * 1000;
    const then = new Date(ms);
    const days = Math.floor((Date.now() - ms) / 86_400_000);
    if (days <= 0) {
      return t("cleanup.agoToday", {
        time: then.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }),
      });
    }
    if (days === 1) return t("cleanup.agoYesterday");
    if (days < 30) return t("cleanup.agoDays", { days });
    return then.toLocaleDateString();
  };

  /** 这一次是谁动手的：账上存的是后端动作名，界面只认这三档。 */
  const sourceWord = (source: string) => {
    if (source === "plan" || source === "topup") return t("cleanup.fromPlan");
    if (source === "rule") return t("cleanup.fromRule");
    return t("cleanup.fromManual");
  };

  /**
   * 每一项的账行：五项都列，没清过的写「从未清理」。
   *
   * 五项都列而不是只列清过的，是因为「缩略图从没清过」本身就是用户要看的信息——
   * 只列有记录的，会让人以为这一项根本不存在。
   */
  const ledgerRows = LEDGER_ITEMS.map((item) => ({
    item,
    found: lastClears.find((c) => c.key === item.key),
  }));
  const hasLedger = ledgerRows.some((l) => l.found);

  // 回执句子：store 只给 key 与参数（它不知道当前语言），句子在这里逐条列清。
  // 「被排除规则放过」必须是独立一句——用户自己配的规则没删，和「删干净了」不是一回事。
  const receiptSentence = (r: { noticeKey: string; noticeParams: Record<string, string | number> }) => {
    switch (r.noticeKey) {
      case "cleanup.partialFail":
        return t("cleanup.partialFail", r.noticeParams);
      case "cleanup.ruleSkipped":
        return t("cleanup.ruleSkipped", r.noticeParams);
      case "cleanup.tempPartial":
        return t("cleanup.tempPartial", r.noticeParams);
      default:
        return t("cleanup.done");
    }
  };

  const currentIndex = steps.findIndex((s) => s.status === "running");
  const current = currentIndex >= 0 ? steps[currentIndex] : null;
  const currentEta = current ? stepEtaMs(current, now) : null;
  const currentPct = current ? stepPercent(current) : null;

  return (
    <div className="page">
      <PageHeader
        title={t("cleanup.title")}
        subtitle={t("cleanup.subtitle")}
        action={
          <button className="btn btn-secondary" onClick={recount} disabled={scanning || running}>
            <RefreshCw className={`h-4 w-4 ${scanning ? "animate-spin" : ""}`} />
            {t("cleanup.scan")}
          </button>
        }
      />

      <div className="grid grid-cols-3 items-start gap-4">
        <div className="col-span-2 flex flex-col gap-4">
          {rows.map(({ key, titleKey, descKey, icon: Icon, tone, size, count, cleanable }) => {
            const step = steps.find((s) => s.key === key);
            return (
              <button
                key={key}
                type="button"
                onClick={() => cleanable && !running && toggle(key)}
                className={`card card-interactive flex min-h-[84px] w-full items-center gap-4 text-left ${
                  selected[key] ? "border-accent-line" : ""
                }`}
              >
                <div className={`tile tile-${tone}`}>
                  <Icon className="h-6 w-6" />
                </div>
                <div className="min-w-0 flex-1">
                  <div className="text-subhead font-medium text-primary">{t(titleKey)}</div>
                  <div className="mt-1 text-footnote text-secondary">{t(descKey)}</div>
                  {/* 数字是何时的，和数字同一张卡：缓存能到六小时，不说时刻，
                      「0 项」看起来就像「现在没有东西」，而不是「六小时前量到零」。 */}
                  {key === "recycleBin" && bin && bin.measured_at > 0 && (
                    <div
                      className="mt-1 text-caption text-tertiary"
                      data-bin-measured-at={bin.measured_at}
                    >
                      {t("cleanup.statAt", { ago: agoText(bin.measured_at) })}
                    </div>
                  )}
                  {!cleanable && (
                    <div className="mt-1 text-caption text-tertiary">
                      {t("cleanup.notSupported")}
                    </div>
                  )}
                  {step?.status === "running" && (
                    <div
                      className="mt-1.5 flex items-center gap-1.5 text-caption text-accent"
                      data-step-running={key}
                    >
                      <RefreshCw className="h-3 w-3 animate-spin" />
                      {step.label || t("cleanup.stepRunning")}
                    </div>
                  )}
                  {step?.status === "done" && (
                    <div className="mt-1.5 text-caption text-success" data-step-done={key}>
                      {t("cleanup.stepDone")}
                      {step.done > 0 && ` · ${t("cleanup.removedCount", { count: step.done })}`}
                    </div>
                  )}
                  {step?.status === "failed" && (
                    <div className="mt-1.5 text-caption text-danger" data-step-failed={key}>
                      {t("cleanup.stepFailed")}
                    </div>
                  )}
                </div>
                <div className="shrink-0 text-right">
                  <div className="text-title-3 text-primary">
                    {size === null ? "—" : formatBytes(size)}
                  </div>
                  <div className="mt-0.5 text-caption text-tertiary">
                    {count !== null ? `${count} ${t("common.items")}` : t("common.loading")}
                  </div>
                  {/* 一个 21.7 GB 不带参照，看不出它是「大头」还是「零头」。 */}
                  {shareOf(size) !== null && (
                    <div className="mt-1 flex items-center justify-end gap-1.5">
                      <span
                        className="h-1 w-14 overflow-hidden rounded-full bg-[color:var(--color-border-strong)]"
                        aria-hidden="true"
                      >
                        <span
                          className="block h-full rounded-full bg-accent"
                          style={{ width: `${Math.min(100, (shareOf(size) ?? 0) * 100)}%` }}
                        />
                      </span>
                      <span className="text-caption text-tertiary" data-cleanup-share={key}>
                        {t("cleanup.share", { pct: shareText(shareOf(size) ?? 0) })}
                      </span>
                    </div>
                  )}
                </div>
                <span
                  className={`ml-2 flex h-5 w-5 shrink-0 items-center justify-center rounded-sm border ${
                    selected[key]
                      ? "border-accent bg-accent text-on-accent"
                      : "border-border-strong bg-transparent"
                  }`}
                >
                  {selected[key] && <Check className="h-3.5 w-3.5" strokeWidth={3} />}
                </span>
              </button>
            );
          })}

          {/* 上一次运行的账。两种来源、一处出口：
              ①本进程刚跑完 → 详细回执（耗时、逐项件数与释放、失败点名）；
              ②重启过了 → 台账版（只给三件事：什么时候、谁动手的、腾了多少）。
              两者都没有才整块不出现，不留空壳卡。
              位置在「只清理可安全删除的内容」之前：那句是恒定说明，这块是会变的事实；
              1024×700 下按「三卡 → 账 → 提示」排，账正好落在首屏，不用滚动才看得到。 */}
          {receipt ? (
            <div className="card" data-cleanup-receipt="1">
              <div className="flex items-center justify-between gap-3">
                <div className="flex items-center gap-2.5">
                  <div className="tile tile-teal tile-sm">
                    <History className="h-4 w-4" />
                  </div>
                  <span className="text-callout font-medium text-primary">
                    {t("cleanup.receiptTitle")}
                  </span>
                </div>
                <span className="shrink-0 text-caption text-tertiary">
                  {new Date(receipt.finishedAt).toLocaleTimeString([], {
                    hour: "2-digit",
                    minute: "2-digit",
                  })}
                </span>
              </div>

              <div className="mt-2 text-footnote text-secondary">
                {receiptSentence(receipt)}
                {` · ${t("cleanup.receiptSpan", { span: fmtSpan(receipt.elapsedMs) })}`}
              </div>
              <div className="mt-3 space-y-1.5 border-t border-border pt-3">
                {steps.map((step) => (
                  <div
                    key={step.key}
                    className="flex items-center justify-between gap-3 text-footnote"
                    data-receipt-step={step.status}
                  >
                    <span className="flex min-w-0 items-center gap-1.5">
                      <span
                        className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                          step.status === "failed" ? "bg-danger" : "bg-success"
                        }`}
                      />
                      <span className="truncate text-secondary">{titleOf(step.key)}</span>
                    </span>
                    <span className="shrink-0 text-caption text-tertiary">
                      {step.status === "failed"
                        ? t("cleanup.stepFailed")
                        : `${t("cleanup.removedCount", { count: step.done })}${
                            step.freedBytes > 0 ? ` · ${formatBytes(step.freedBytes)}` : ""
                          }`}
                    </span>
                  </div>
                ))}
              </div>
              {receipt.failedKeys.length > 0 && (
                <div
                  className="mt-2 text-caption text-danger"
                  data-cleanup-failed={receipt.failedKeys.length}
                >
                  {t("cleanup.partialFailHint", {
                    names: receipt.failedKeys.map((k) => titleOf(k)).join("、"),
                  })}
                </div>
              )}
            </div>
          ) : null}

          <div className="card flex items-start gap-3">
            <div className="tile tile-green tile-sm">
              <ShieldCheck className="h-4 w-4" />
            </div>
            <div>
              <div className="text-footnote font-medium text-primary">{t("cleanup.safeTitle")}</div>
              <div className="mt-1 text-footnote text-secondary">{t("cleanup.safeHint")}</div>
            </div>
          </div>
        </div>

        {/* 右栏：上面是「现在能腾多少」，下面是「上次清了什么」——都是关于结果的卡，
            放同一列；左栏只放动手的三张卡与那条安全说明。
            4.1.0 时账卡长在左栏末尾，1024×700 里第五行要滚出来，右栏却空着半屏。 */}
        <div className="flex flex-col gap-4">
        <div className="card cleanup-summary flex flex-col">
          <div className="flex items-center gap-2.5">
            <div className="tile tile-blue tile-sm">
              {running ? (
                <RefreshCw className="h-4 w-4 animate-spin" />
              ) : (
                <Sparkles className="h-4 w-4" />
              )}
            </div>
            {/* 标题与明细行都要能装下长名字（词条会随语言变长、用户目录名更长）：
                名称 truncate + title 给全文，右侧读数 shrink-0 不被挤走。 */}
            <span
              className="min-w-0 truncate text-callout font-medium text-primary"
              title={running ? t("cleanup.runningTitle") : t("cleanup.summaryTitle")}
            >
              {running ? t("cleanup.runningTitle") : t("cleanup.summaryTitle")}
            </span>
            {running && steps.length > 0 && (
              <span className="ml-auto shrink-0 text-caption text-tertiary" data-step-index="1">
                {t("cleanup.stepOf", {
                  index: (currentIndex >= 0 ? currentIndex : steps.length) + 1,
                  total: steps.length,
                })}
              </span>
            )}
          </div>

          {running ? (
            <div className="mt-5" data-cleanup-running="1">
              <div className="text-footnote text-primary" data-running-label="1">
                {current ? titleOf(current.key) : t("cleanup.finishing")}
              </div>
              <div
                className="mt-1 min-h-[16px] truncate text-caption text-tertiary"
                title={current?.label ?? ""}
                data-running-path={current?.label ? "1" : "0"}
              >
                {current?.label || t("cleanup.preparing")}
              </div>

              <div className="progress-track mt-3">
                <div
                  className={`progress-fill ${currentPct === null ? "progress-fill-wait" : ""}`}
                  style={currentPct === null ? undefined : { width: `${currentPct}%` }}
                  data-progress={currentPct === null ? "wait" : String(currentPct)}
                />
              </div>

              <div className="mt-2 flex items-center justify-between gap-3 text-caption text-tertiary">
                <span className="min-w-0 truncate">
                  {current && current.done > 0
                    ? t("cleanup.removedCount", { count: current.done })
                    : t("cleanup.preparing")}
                  {current && current.freedBytes > 0 && (
                    <> · {t("cleanup.freedSoFar", { size: formatBytes(current.freedBytes) })}</>
                  )}
                </span>
                <span className="shrink-0" data-eta={currentEta === null ? "wait" : String(currentEta)}>
                  {currentEta === null
                    ? t("cleanup.etaPending")
                    : t("cleanup.etaLeft", { time: fmtSpan(currentEta) })}
                </span>
              </div>

              <div className="mt-4 space-y-1.5 border-t border-border pt-3">
                {steps.map((step, index) => (
                  <div
                    key={step.key}
                    className="flex items-center gap-2 text-footnote"
                    data-step-status={step.status}
                  >
                    <span
                      className={`flex h-4 w-4 shrink-0 items-center justify-center rounded-full ${
                        step.status === "done"
                          ? "bg-success/20 text-success"
                          : step.status === "running"
                            ? "bg-accent-soft text-accent"
                            : step.status === "failed"
                              ? "bg-danger/20 text-danger"
                              : "bg-surface-hover text-tertiary"
                      }`}
                    >
                      {step.status === "done" ? (
                        <Check className="h-2.5 w-2.5" strokeWidth={3} />
                      ) : step.status === "running" ? (
                        <RefreshCw className="h-2.5 w-2.5 animate-spin" />
                      ) : (
                        <span className="text-[9px] leading-none">{index + 1}</span>
                      )}
                    </span>
                    <span
                      className={`min-w-0 flex-1 truncate ${
                        step.status === "pending" ? "text-tertiary" : "text-secondary"
                      }`}
                    >
                      {titleOf(step.key)}
                    </span>
                    <span className="shrink-0 text-caption text-tertiary">
                      {step.status === "pending"
                        ? t("cleanup.stepPending")
                        : step.status === "running"
                          ? currentPct === null
                            ? t("cleanup.stepRunning")
                            : `${currentPct}%`
                          : step.status === "done"
                            ? t("cleanup.stepDone")
                            : t("cleanup.stepFailed")}
                    </span>
                  </div>
                ))}
              </div>

              <div className="mt-4 text-center text-caption text-tertiary">
                {t("cleanup.keepRunning")}
              </div>
            </div>
          ) : (
            <>
              <div className="mt-4 text-caption text-tertiary">{t("cleanup.reclaimable")}</div>
              <div className="kpi-value mt-1">{formatBytes(reclaimable)}</div>
              <div className="mt-1.5 text-footnote text-secondary">
                {t("cleanup.selectedCount", { count: selectedCleanable.length })}
              </div>
              {/* 「近 30 天清了几次」是账卡那边的事，挂在账卡标题行右端（同一屏只说一处）：
                  留在这里会把它撑高 60 px，1024×700 里账卡就被挤到首屏外。 */}
              <ConfirmButton
                label={t("cleanup.cleanAll")}
                confirmLabel={t("cleanup.cleanConfirm")}
                cancelLabel={t("common.cancel")}
                onConfirm={() => void startRun(selectedCleanable.map((r) => r.key))}
                disabled={selectedCleanable.length === 0}
                className="btn-accent mt-5 w-full"
              />
              <div className="mt-3 text-center text-caption text-tertiary">
                {t("cleanup.irreversible")}
              </div>
            </>
          )}
        </div>
          {!receipt && hasLedger && (
            <div className="card" data-cleanup-ledger="1">
              <div className="flex items-center gap-2.5">
                <div className="tile tile-teal tile-sm">
                  <History className="h-4 w-4" />
                </div>
                <span className="text-callout font-medium text-primary">
                  {t("cleanup.receiptTitle")}
                </span>
                <span className="rounded-sm border border-border px-1.5 py-0.5 text-[10px] leading-none text-tertiary">
                  {t("cleanup.ledgerTag")}
                </span>
                {/* 近 30 天的合计挂在这张卡的标题行：它说的是同一批账，跟逐项行共用一屏。 */}
                {manualTally && manualTally.manual_entries > 0 && (
                  <span
                    className="ml-auto min-w-0 shrink-0 truncate text-caption text-tertiary"
                    data-cleanup-manual="1"
                    title={t("cleanup.recentManual")}
                  >
                    {t("cleanup.recentManualValue", {
                      count: manualTally.manual_entries,
                      size: formatBytes(manualTally.manual_bytes),
                    })}
                  </span>
                )}
              </div>
              <div className="mt-2.5 space-y-2 border-t border-border pt-2.5">
                {ledgerRows.map(({ item, found }) => (
                  <div key={item.key} data-ledger-item={found ? (found.ok ? "ok" : "failed") : "never"}>
                    <div className="flex items-center justify-between gap-3 text-footnote">
                      <span className="flex min-w-0 items-center gap-1.5">
                        <span
                          className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                            !found ? "bg-border-strong" : found.ok ? "bg-success" : "bg-danger"
                          }`}
                        />
                        <span className="min-w-0 truncate text-secondary" title={t(item.labelKey)}>
                          {t(item.labelKey)}
                        </span>
                      </span>
                      <span className="shrink-0 text-caption text-tertiary">
                        {found
                          ? `${agoText(found.at)} · ${sourceWord(found.source)} · ${
                              found.ok ? formatBytes(found.bytes) : t("cleanup.notDone")
                            }`
                          : t("cleanup.neverCleared")}
                      </span>
                    </div>
                    {/* 工具页两项在这里只有「时间 · 读数」，说不出它管什么、也不说有路可走：
                        范围摘要给第一次看的人一句交代，去处常驻在行尾——共用一个条件，
                        免得摘要说了一套、入口又只在失败时才长出来。 */}
                    {item.scopeKey && (
                      <div
                        className="mt-1 flex items-center justify-between gap-3 pl-3"
                        data-ledger-scope={item.key}
                      >
                        <span className="min-w-0 truncate text-caption text-tertiary" title={t(item.scopeKey)}>
                          {t(item.scopeKey)}
                        </span>
                        <button
                          className="shrink-0 text-caption text-accent underline-offset-2 hover:underline"
                          onClick={() => navigate("/tools", { state: { view: item.view } })}
                        >
                          {t("cleanup.goTools")} ›
                        </button>
                      </div>
                    )}
                    {/* 没做成的项给一条当场能走的路：本页做得了的（清理页三项）就地重来。
                        工具页两项不必在这里再挂按钮——去处已经常驻在上一行，这里只补一句。 */}
                    {found && !found.ok && item.here && (
                      <div className="mt-1.5 flex items-center gap-2 pl-3">
                        <ConfirmButton
                          label={running ? t("cleanup.retryRunning") : t("cleanup.retry")}
                          confirmLabel={t("cleanup.retryConfirm")}
                          cancelLabel={t("common.cancel")}
                          onConfirm={() => void startRun([item.here as CleanupKey])}
                          disabled={running}
                          className="btn-sm btn-secondary"
                        />
                        <span className="min-w-0 truncate text-caption text-tertiary">
                          {t("cleanup.retryHint")}
                        </span>
                      </div>
                    )}
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>
      </div>

      {/* 回执按「谁在跑」分流：跑到一半离开再回来，看到的是仍在进行，不是已完成。
          跑完的账落在左列的回执卡里，这里只留错误。 */}
      {error && <div className="alert">{error}</div>}
    </div>
  );
}
