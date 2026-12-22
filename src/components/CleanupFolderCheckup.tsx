import { Fragment, useCallback, useEffect, useState } from "react";
import { FolderSearch, Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import {
  cleanupFolderCheckup,
  cleanupPlanFolderTune,
  formatBytes,
  type CleanupFolderCheckup as CheckupRow,
  type FolderVerdict,
} from "@/bridge/tauri";

function stampDate(unix: number): string {
  if (unix <= 0) return "—";
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** 绿=在回收，黄=回收太弱，红=配了却一次没删到，灰=压根没跑过（还没有证据）。 */
const VERDICT_COLOR: Record<FolderVerdict, string> = {
  ok: "text-success",
  thin: "text-warning",
  silent: "text-danger",
  unused: "text-tertiary",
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

/** 只有被计划盯着的目录才给「处置」入口；规则那侧到规则页改。 */
function inPlans(row: CheckupRow): boolean {
  return row.sources.some((source) => source === "plan" || source === "plan-off");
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
  onGoPlans,
}: {
  days: number;
  refreshKey: number;
  onDrill: (path: string) => void;
  /** 有问题时的出口：去清理计划页改计划。 */
  onGoPlans?: () => void;
}) {
  const { t } = useTranslation();
  const [rows, setRows] = useState<CheckupRow[] | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  // 展开中的处置区（同一时间只开一行，避免多行按钮堆在一起）。
  const [openPath, setOpenPath] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setRows(await cleanupFolderCheckup(days));
      setFailure(null);
    } catch (err) {
      setFailure(String(err));
      setRows([]);
    }
  }, [days]);

  useEffect(() => {
    void load();
  }, [load, refreshKey]);

  const tune = useCallback(
    async (path: string, olderDays: number | null) => {
      setBusy(true);
      setFailure(null);
      setNote(null);
      try {
        const changed = await cleanupPlanFolderTune(path, olderDays);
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

  const bad = rows?.filter((row) => row.verdict !== "ok").length ?? 0;

  return (
    <div className="card mb-3">
      <div className="mb-2 flex items-center gap-2">
        <FolderSearch className="h-4 w-4 text-secondary" />
        <span className="text-subhead text-primary">{t("tools.frTitle")}</span>
        <span className="text-footnote text-tertiary">
          {t("tools.frSubtitle", { days })}
        </span>
        {rows && rows.length > 0 && (
          <span className="ml-auto text-footnote text-tertiary">
            {t("tools.frSummary", { total: rows.length, bad })}
          </span>
        )}
      </div>

      {failure && (
        <div className="whitespace-pre-wrap break-all text-body text-danger">{failure}</div>
      )}

      {rows === null ? (
        <div className="flex items-center gap-2 text-body text-secondary">
          <Loader2 className="h-4 w-4 animate-spin" />
          {t("common.loading")}
        </div>
      ) : rows.length === 0 ? (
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
          {rows.map((row) => (
            <Fragment key={row.path}>
            <div
              className="flex items-center gap-3 rounded-md px-2 py-1.5 text-footnote row-hover"
              title={t(`tools.frHint_${row.verdict}`, {
                days: row.days,
                size: formatBytes(row.bytes),
                avg: row.runs > 0 ? formatBytes(Math.round(row.bytes / row.runs)) : "0 B",
                attempts: row.attempts,
              })}
            >
              <span className="min-w-0 flex-1 truncate text-primary">{row.path}</span>
              <span className="w-20 shrink-0 truncate text-tertiary">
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
                {inPlans(row) && (
                  <button
                    className={`btn-ghost btn-sm ${openPath === row.path ? "text-accent" : ""}`}
                    onClick={() => {
                      setNote(null);
                      setOpenPath(openPath === row.path ? null : row.path);
                    }}
                    title={t("tools.frTuneHint")}
                  >
                    {t("tools.frTune")}
                  </button>
                )}
              </span>
            </div>
            {openPath === row.path && (
              <div className="mb-1 ml-2 rounded-md border border-border px-3 py-2">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="text-footnote text-secondary">
                    {t("tools.frTuneTitle", { path: row.path })}
                  </span>
                  {TUNE_DAYS.map((value) => (
                    <button
                      key={value}
                      className="btn btn-secondary btn-sm"
                      disabled={busy}
                      onClick={() => void tune(row.path, value)}
                    >
                      {t("tools.frTuneDays", { days: value })}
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
                <div className="mt-1 text-caption text-tertiary">{t("tools.frTuneFootnote")}</div>
                {row.dry > 0 && (
                  <div className="mt-1 text-caption text-warning">
                    {t("tools.frTuneDry", { count: row.dry })}
                  </div>
                )}
              </div>
            )}
          </Fragment>
        ))}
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
    </div>
  );
}
