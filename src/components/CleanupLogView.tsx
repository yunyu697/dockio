import { useCallback, useEffect, useMemo, useState } from "react";
import { ArrowLeft, Download, Loader2, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { PageHeader } from "@/components/PageHeader";
import { CleanupChangeLedger } from "@/components/CleanupChangeLedger";
import { CleanupTrend } from "@/components/CleanupTrend";
import { CleanupAdvice } from "@/components/CleanupAdvice";
import { CleanupFolderCheckup } from "@/components/CleanupFolderCheckup";
import { CleanupFailureTally } from "@/components/CleanupFailureTally";
import { CleanupReconcile } from "@/components/CleanupReconcile";
import {
  cleanupLogExport,
  cleanupLogList,
  cleanupLogSummary,
  formatBytes,
  type CleanupLogEntry,
  type CleanupLogSummary,
} from "@/bridge/tauri";
import { SOURCE_KEYS, actionText, entrySourceText, entryStateText } from "@/lib/entryWord";

const ACTION_KEYS = [
  "temp_files",
  "recycle_bin",
  "thumbnail_cache",
  "system_junk",
  "wsl_compact",
  "folder",
] as const;
const WINDOWS = [7, 30, 90] as const;

// 全部 + 后端那套来源闭集。以前这里是手抄的一份数组：`cancelled` 加进闭集后
// 这里没跟上，撤销的流水只能在「全部」里当来源不明看。现在只在一处定义（`SOURCE_KEYS`）。
type SourceFilter = "all" | (typeof SOURCE_KEYS)[number];
const SOURCE_FILTERS: SourceFilter[] = ["all", ...SOURCE_KEYS.filter((key) => key !== "unknown")];

function stamp(unix: number): string {
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(
    d.getHours(),
  )}:${pad(d.getMinutes())}`;
}

/**
 * 清理台账：计划到点跑的、工具页手动点的，所有真实动作都在这一页。
 *
 * 计划页只回答「这条计划下次什么时候跑」，成效卡只回答「最近回收了多少」；
 * 真出事要复盘「哪一天、哪个动作、清掉了哪些、为什么失败」，只能翻这本账。
 */
export function CleanupLogView({
  onBack,
  onGoPlans,
  onGoRule,
  onGoJunk,
}: {
  onBack: () => void;
  /** 体检发现问题时的出口：跳到清理计划页去改计划。 */
  onGoPlans?: () => void;
  /** 规则侧的出口：带着规则 id 跳到规则页定位那条规则。 */
  onGoRule?: (ruleId: string) => void;
  /** 系统占用有谨慎档被按下时的出口：去工具页按名字清。 */
  onGoJunk?: () => void;
}) {
  const { t } = useTranslation();
  const [days, setDays] = useState<number>(30);
  const [source, setSource] = useState<SourceFilter>("all");
  const [action, setAction] = useState<string>("all");
  const [entries, setEntries] = useState<CleanupLogEntry[] | null>(null);
  const [summary, setSummary] = useState<CleanupLogSummary | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  // 趋势块自己取数，靠这个计数跟着刷新按钮一起重来。
  const [tick, setTick] = useState(0);

  const load = useCallback(async () => {
    setBusy(true);
    setFailure(null);
    try {
      const [rows, aggregate] = await Promise.all([
        cleanupLogList(days, source, action),
        cleanupLogSummary(days),
      ]);
      setEntries(rows);
      setSummary(aggregate);
      setTick((value) => value + 1);
    } catch (err) {
      setFailure(String(err));
      setEntries([]);
    } finally {
      setBusy(false);
    }
  }, [days, source, action]);

  useEffect(() => {
    void load();
  }, [load]);

  const exportCsv = useCallback(async () => {
    setFailure(null);
    setMessage(null);
    setBusy(true);
    try {
      const path = await cleanupLogExport(days);
      if (path) {
        setMessage(t("tools.clExported", { path }));
      }
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(false);
    }
  }, [days, t]);

  // 动作键怎么读、来源叫什么、这一条算不算失败，都不在这页定（`@/lib/entryWord`）。
  const actionLabel = useCallback((key: string) => actionText(key, t), [t]);

  const rows = entries ?? [];
  const totals = useMemo(
    () => ({
      plan: summary ? summary.plan_entries : 0,
      rule: summary ? summary.rule_entries : 0,
      manual: summary ? summary.manual_entries : 0,
    }),
    [summary],
  );

  return (
    <div>
      <PageHeader
        title={t("tools.cleanupLog")}
        subtitle={t("tools.clSubtitle")}
        action={
          <div className="flex items-center gap-2">
            <button className="btn btn-ghost" onClick={onBack}>
              <ArrowLeft className="h-4 w-4" />
              {t("tools.cpBack")}
            </button>
            <button className="btn btn-secondary" onClick={() => void load()} disabled={busy}>
              <RefreshCw className={`h-4 w-4 ${busy ? "animate-spin" : ""}`} />
              {t("tools.cpRefresh")}
            </button>
            <button
              className="btn btn-secondary"
              onClick={() => void exportCsv()}
              disabled={busy || rows.length === 0}
            >
              {busy ? <Loader2 className="h-4 w-4 animate-spin" /> : <Download className="h-4 w-4" />}
              {t("tools.clExport")}
            </button>
          </div>
        }
      />

      <CleanupChangeLedger />

      {message && (
        <div className="card mb-3 whitespace-pre-wrap break-all border-success/40 text-body text-primary">
          {message}
        </div>
      )}
      {failure && (
        <div className="card mb-3 whitespace-pre-wrap break-all border-danger/40 text-body text-primary">
          {failure}
        </div>
      )}

      {summary && (
        <div className="card mb-3 flex flex-wrap items-center gap-x-6 gap-y-2 text-body text-primary">
          <div>
            <span className="text-secondary">{t("tools.clTotalFreed")}</span>
            <span className="ml-2 font-mono">{formatBytes(summary.bytes)}</span>
          </div>
          <div>
            <span className="text-secondary">{t("tools.clTotalRuns")}</span>
            <span className="ml-2 font-mono">{summary.entries}</span>
          </div>
          <div className="text-secondary">
            {t("tools.clSplit", { plan: totals.plan, rule: totals.rule, manual: totals.manual })}
          </div>
          {summary.dry > 0 && (
            <div className="text-secondary">{t("tools.clDryCount", { count: summary.dry })}</div>
          )}
          {summary.skipped > 0 && (
            <div className="text-secondary">
              {t("tools.clSkipCount", { count: summary.skipped })}
            </div>
          )}
          {summary.failed > 0 && (
            <div className="text-secondary">{t("tools.clFailCount", { count: summary.failed })}</div>
          )}
          {/* 中断不是失败：这一轮开始过，只是没等到收尾。单列一格，别并进失败数。 */}
          {summary.interrupted_runs > 0 && (
            <div className="text-warning">
              {t("tools.clInterruptedCount", { count: summary.interrupted_runs })}
            </div>
          )}
        </div>
      )}

      <CleanupReconcile days={days} tick={tick} />
      {/* 重试成功会新增一条流水：整页（含摘要与趋势）跟着重取，别让两张卡互相打架。 */}
      <CleanupFailureTally days={days} tick={tick} onChanged={() => void load()} />

      <CleanupTrend refreshKey={tick} />
      <CleanupFolderCheckup
        days={days}
        refreshKey={tick}
        onDrill={(path) => setAction(`folder:${path}`)}
        onDrillTarget={(target) => setAction(target)}
        onGoPlans={onGoPlans}
        onGoRule={onGoRule}
        onGoJunk={onGoJunk}
      />
      <CleanupAdvice refreshKey={tick} />

      <div className="card">
        <div className="mb-3 flex flex-wrap items-center gap-3">
          <div className="flex items-center gap-1">
            {WINDOWS.map((w) => (
              <button
                key={w}
                className={`btn ${days === w ? "btn-secondary" : "btn-ghost"}`}
                onClick={() => setDays(w)}
                disabled={busy}
              >
                {t("tools.clDays", { count: w })}
              </button>
            ))}
          </div>
          <div className="flex items-center gap-1">
            {SOURCE_FILTERS.map((s) => (
              <button
                key={s}
                className={`btn ${source === s ? "btn-secondary" : "btn-ghost"}`}
                onClick={() => setSource(s)}
                disabled={busy}
              >
                {t(`tools.clSource_${s}`)}
              </button>
            ))}
          </div>
          <label className="flex items-center gap-2 text-footnote text-secondary">
            {t("tools.clActionFilter")}
            <select
              className="input w-40"
              value={action}
              onChange={(e) => setAction(e.target.value)}
              disabled={busy}
            >
              <option value="all">{t("tools.clActionAll")}</option>
              {ACTION_KEYS.map((key) => (
                <option key={key} value={key}>
                  {actionLabel(key)}
                </option>
              ))}
              {/* 从「按目录看」点进来的单个目录：下拉里得有一项接得住这个值，
                  否则 select 会显示空选项，看起来像筛选失效。 */}
              {action !== "all" && !ACTION_KEYS.some((key) => key === action) && (
                <option value={action}>{actionLabel(action)}</option>
              )}
            </select>
          </label>
          {action !== "all" && !ACTION_KEYS.some((key) => key === action) && (
            <button className="btn-ghost btn-sm" onClick={() => setAction("all")} disabled={busy}>
              {t("tools.frDrillClear")}
            </button>
          )}
        </div>

        {entries === null ? (
          <div className="flex items-center gap-2 text-body text-secondary">
            <Loader2 className="h-4 w-4 animate-spin" />
            {t("common.loading")}
          </div>
        ) : rows.length === 0 ? (
          <div className="text-body text-secondary">{t("tools.clEmpty")}</div>
        ) : (
          <div className="flex flex-col">
            <div className="flex items-center gap-3 border-b border-border px-2 pb-1.5 text-caption text-tertiary">
              <span className="w-32 shrink-0">{t("tools.clColTime")}</span>
              <span className="w-14 shrink-0">{t("tools.clColSource")}</span>
              <span className="w-24 shrink-0">{t("tools.clColAction")}</span>
              <span className="w-24 shrink-0 text-right">{t("tools.clColBytes")}</span>
              <span className="w-16 shrink-0">{t("tools.clColState")}</span>
              <span className="min-w-0 flex-1">{t("tools.clColNote")}</span>
            </div>
            {rows.map((row, index) => {
              // 四级优先（跳过 > 试运行 > 成功 > 失败）由后端 `core::entry_word` 定，
              // 这里不再自己排一遍序。
              const state = entryStateText(row, t);
              return (
                <div
                  key={`${row.at}-${row.key}-${index}`}
                  className="flex items-center gap-3 rounded-md px-2 py-1.5 text-footnote row-hover"
                >
                  <span className="w-32 shrink-0 font-mono text-secondary">{stamp(row.at)}</span>
                  <span className="w-14 shrink-0">
                    <span className="badge">{entrySourceText(row, t)}</span>
                  </span>
                  <span
                    className="w-40 shrink-0 truncate text-primary"
                    title={actionLabel(row.key)}
                  >
                    {actionLabel(row.key)}
                  </span>
                  <span className="w-24 shrink-0 text-right font-mono text-primary">
                    {formatBytes(row.bytes)}
                  </span>
                  <span
                    className={`w-16 shrink-0 ${row.ok || row.dry_run || row.skipped ? "text-secondary" : "text-danger"}`}
                  >
                    {state}
                  </span>
                  <span className="min-w-0 flex-1 truncate text-tertiary" title={row.note}>
                    {row.note || (row.plan_name ? row.plan_name : "—")}
                  </span>
                </div>
              );
            })}
          </div>
        )}

        <div className="mt-3 text-footnote text-tertiary">{t("tools.clHint")}</div>
      </div>
    </div>
  );
}
