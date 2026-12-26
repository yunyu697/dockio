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
import { PageHeader } from "@/components/PageHeader";
import { ConfirmButton } from "@/components/ConfirmButton";
import { useWindowVisible } from "@/hooks/useWindowVisible";
import {
  queryRecycleBin,
  queryThumbnailCache,
  queryTempFiles,
  scanTempFiles,
  formatBytes,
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

  const refresh = useCallback(async () => {
    setError(null);
    // Load each target on its own so one blocked probe cannot freeze the page.
    await Promise.allSettled([
      queryRecycleBin()
        .then(setBin)
        .catch((e) => setError(String(e))),
      queryThumbnailCache()
        .then(setThumb)
        .catch((e) => setError(String(e))),
    ]);
    numbersAt.current = Date.now();
  }, []);

  // Temp size is a heavy background walk: seed from cache, then refill through a
  // TTL-gated refresh. 窗口不可见（托盘 / `--autostart`）时不起全量走盘——
  // %TEMP% 17.2 万文件，真机上走一遍就是几分钟一个核。
  const visible = useWindowVisible();
  useEffect(() => {
    let cancelled = false;
    void refresh();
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
      queryTempFiles()
        .then((cached) => cached && setTemp(cached))
        .catch(() => {});
    }
    wasRunning.current = running;
  }, [running, refresh]);

  /** 挂载时就有比读数新的回执（清理是在别的页面跑完的）：补一次刷新。 */
  useEffect(() => {
    if (receipt && receipt.finishedAt > numbersAt.current) {
      void refresh();
      queryTempFiles()
        .then((cached) => cached && setTemp(cached))
        .catch(() => {});
    }
  }, [receipt, refresh]);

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
      await refresh();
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

          <div className="card flex items-start gap-3">
            <div className="tile tile-green tile-sm">
              <ShieldCheck className="h-4 w-4" />
            </div>
            <div>
              <div className="text-footnote font-medium text-primary">{t("cleanup.safeTitle")}</div>
              <div className="mt-1 text-footnote text-secondary">{t("cleanup.safeHint")}</div>
            </div>
          </div>

          {/* 上一次运行的账：只有真跑过才出现。没账时整块不出现——一张只有标题和
              「本次启动还没有跑过清理」的空壳卡，比不放更占地方。 */}
          {receipt && (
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
          )}
        </div>

        <div className="card cleanup-summary flex h-fit flex-col self-start">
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
              <div className="mt-6 text-caption text-tertiary">{t("cleanup.reclaimable")}</div>
              <div className="kpi-value mt-1">{formatBytes(reclaimable)}</div>
              <div className="mt-2 text-footnote text-secondary">
                {t("cleanup.selectedCount", { count: selectedCleanable.length })}
              </div>
              <div className="mt-5 space-y-2 border-t border-border pt-4">
                {rows.map((row) => (
                  <div
                    key={row.key}
                    className="flex items-center justify-between gap-3 text-footnote"
                  >
                    <span className="min-w-0 truncate text-secondary" title={t(row.titleKey)}>
                      {t(row.titleKey)}
                    </span>
                    <span
                      className={
                        "shrink-0 " + (selected[row.key] ? "text-primary" : "text-tertiary")
                      }
                    >
                      {row.size === null ? "—" : formatBytes(row.size)}
                    </span>
                  </div>
                ))}
              </div>
              <ConfirmButton
                label={t("cleanup.cleanAll")}
                confirmLabel={t("cleanup.cleanConfirm")}
                cancelLabel={t("common.cancel")}
                onConfirm={() => void startRun(selectedCleanable.map((r) => r.key))}
                disabled={selectedCleanable.length === 0}
                className="btn-accent mt-6 w-full"
              />
              <div className="mt-3 text-center text-caption text-tertiary">
                {t("cleanup.irreversible")}
              </div>
            </>
          )}
        </div>
      </div>

      {/* 回执按「谁在跑」分流：跑到一半离开再回来，看到的是仍在进行，不是已完成。
          跑完的账落在左列的回执卡里，这里只留错误。 */}
      {error && <div className="alert">{error}</div>}
    </div>
  );
}
