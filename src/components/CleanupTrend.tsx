import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Loader2 } from "lucide-react";
import {
  cleanupLogTrend,
  formatBytes,
  type CleanupTrend as Trend,
} from "@/bridge/tauri";
import { actionText } from "@/lib/entryWord";

const WEEK_WINDOWS = [8, 13, 26] as const;

/** 计划色与手动色是同一支主色的两档，不另外引一支颜色。 */
const PLAN_FILL = "var(--color-accent)";
const RULE_FILL = "color-mix(in srgb, var(--color-accent) 72%, transparent)";
const MANUAL_FILL = "color-mix(in srgb, var(--color-accent) 45%, transparent)";
const TRACK = "var(--chart-track)";

function stampDate(unix: number): string {
  if (!unix) return "—";
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function Bar({ parts, max }: { parts: { value: number; fill: string }[]; max: number }) {
  const total = parts.reduce((sum, part) => sum + part.value, 0);
  return (
    <span className="flex h-2.5 min-w-0 flex-1 overflow-hidden rounded-pill" style={{ background: TRACK }}>
      {total > 0 &&
        parts.map((part, index) => (
          <span
            key={index}
            style={{ width: `${(part.value / max) * 100}%`, background: part.fill }}
          />
        ))}
    </span>
  );
}

/**
 * 成效趋势：把流水读成判断。
 *
 * 流水回答「哪次删了多少」，这一块回答「这套设置在你机器上值不值」：
 * 哪几周在真干活、哪个动作一直有东西可清、计划的门槛是不是把多数轮次都挡掉了。
 */
export function CleanupTrend({ refreshKey }: { refreshKey: number }) {
  const { t } = useTranslation();
  const [weeks, setWeeks] = useState<number>(8);
  const [trend, setTrend] = useState<Trend | null>(null);
  const [failure, setFailure] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    setTrend(null);
    setFailure(null);
    cleanupLogTrend(weeks)
      .then((value) => {
        if (alive) setTrend(value);
      })
      .catch((err) => {
        if (alive) setFailure(String(err));
      });
    return () => {
      alive = false;
    };
  }, [weeks, refreshKey]);

  const bucketRows = useMemo(() => (trend ? [...trend.buckets].reverse() : []), [trend]);
  const maxWeek = useMemo(
    () => Math.max(1, ...(trend?.buckets ?? []).map((b) => b.bytes)),
    [trend],
  );
  const totals = useMemo(() => {
    const buckets = trend?.buckets ?? [];
    return {
      bytes: buckets.reduce((sum, b) => sum + b.bytes, 0),
      plan: buckets.reduce((sum, b) => sum + b.plan_bytes, 0),
      rule: buckets.reduce((sum, b) => sum + b.rule_bytes, 0),
      manual: buckets.reduce((sum, b) => sum + b.manual_bytes, 0),
      runs: buckets.reduce((sum, b) => sum + b.runs, 0),
    };
  }, [trend]);
  const staleActions = useMemo(
    () => (trend?.actions ?? []).filter((a) => a.runs >= 3 && a.hit_rate < 50),
    [trend],
  );

  const actionLabel = (key: string) => actionText(key, t);

  if (failure) {
    return (
      <div className="card mb-3 whitespace-pre-wrap break-all border-danger/40 text-body text-primary">
        {failure}
      </div>
    );
  }

  return (
    <>
      <div className="card mb-3">
        <div className="mb-3 flex flex-wrap items-start justify-between gap-2">
          <div>
            <div className="text-body font-medium text-primary">{t("tools.trWeeksTitle")}</div>
            <div className="mt-0.5 text-caption text-tertiary">{t("tools.trWeeksSubtitle")}</div>
          </div>
          <div className="flex items-center gap-1">
            {WEEK_WINDOWS.map((w) => (
              <button
                key={w}
                className={`btn ${weeks === w ? "btn-secondary" : "btn-ghost"}`}
                onClick={() => setWeeks(w)}
              >
                {t("tools.trWeeks", { count: w })}
              </button>
            ))}
          </div>
        </div>

        {!trend ? (
          <div className="flex items-center gap-2 text-body text-secondary">
            <Loader2 className="h-4 w-4 animate-spin" />
            {t("common.loading")}
          </div>
        ) : (
          <>
            <div className="mb-1 flex items-center gap-3 border-b border-border px-2 pb-1.5 text-caption text-tertiary">
              <span className="w-24 shrink-0">{t("tools.trColWeek")}</span>
              <span className="min-w-0 flex-1">{t("tools.trColFreed")}</span>
              <span className="w-20 shrink-0 text-right">{t("tools.trColBytes")}</span>
              <span className="w-14 shrink-0 text-right">{t("tools.trColRuns")}</span>
            </div>
            {bucketRows.map((bucket) => (
              <div
                key={bucket.start_at}
                className="flex items-center gap-3 rounded-md px-2 py-1.5 text-footnote row-hover"
              >
                <span className="w-24 shrink-0 font-mono text-secondary" title={`${bucket.start} ~ ${bucket.end}`}>
                  {bucket.start.slice(5)} ~ {bucket.end.slice(5)}
                </span>
                <Bar
                  max={maxWeek}
                  parts={[
                    { value: bucket.plan_bytes, fill: PLAN_FILL },
                    { value: bucket.rule_bytes, fill: RULE_FILL },
                    { value: bucket.manual_bytes, fill: MANUAL_FILL },
                  ]}
                />
                <span className={`w-20 shrink-0 text-right font-mono ${bucket.bytes > 0 ? "text-primary" : "text-tertiary"}`}>
                  {bucket.bytes > 0 ? formatBytes(bucket.bytes) : "—"}
                </span>
                <span className="w-14 shrink-0 text-right text-tertiary">{bucket.runs}</span>
              </div>
            ))}
            <div className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 text-footnote text-secondary">
              <span>{t("tools.trTotal", { total: formatBytes(totals.bytes) })}</span>
              <span className="flex items-center gap-1.5">
                <span className="inline-block h-2 w-2 rounded-pill" style={{ background: PLAN_FILL }} />
                {t("tools.trPlan", { value: formatBytes(totals.plan) })}
              </span>
              <span className="flex items-center gap-1.5">
                <span className="inline-block h-2 w-2 rounded-pill" style={{ background: RULE_FILL }} />
                {t("tools.trRule", { value: formatBytes(totals.rule) })}
              </span>
              <span className="flex items-center gap-1.5">
                <span className="inline-block h-2 w-2 rounded-pill" style={{ background: MANUAL_FILL }} />
                {t("tools.trManual", { value: formatBytes(totals.manual) })}
              </span>
              <span className="text-tertiary">{t("tools.trRunsTotal", { count: totals.runs })}</span>
            </div>
          </>
        )}
      </div>

      <div className="card mb-3">
        <div className="mb-3">
          <div className="text-body font-medium text-primary">{t("tools.trActionsTitle")}</div>
          <div className="mt-0.5 text-caption text-tertiary">{t("tools.trActionsSubtitle")}</div>
        </div>

        {!trend ? (
          <div className="flex items-center gap-2 text-body text-secondary">
            <Loader2 className="h-4 w-4 animate-spin" />
            {t("common.loading")}
          </div>
        ) : trend.actions.length === 0 ? (
          <div className="text-body text-secondary">{t("tools.trActionsEmpty")}</div>
        ) : (
          <>
            <div className="flex items-center gap-3 border-b border-border px-2 pb-1.5 text-caption text-tertiary">
              <span className="w-40 shrink-0">{t("tools.clColAction")}</span>
              <span className="w-10 shrink-0 text-right">{t("tools.trColRuns")}</span>
              <span className="w-40 shrink-0">{t("tools.trColHit")}</span>
              <span className="w-20 shrink-0 text-right">{t("tools.trColAvg")}</span>
              <span className="w-20 shrink-0 text-right">{t("tools.trColBytes")}</span>
              <span className="w-24 shrink-0">{t("tools.trColTrouble")}</span>
              <span className="min-w-0 flex-1 text-right">{t("tools.trColLast")}</span>
            </div>
            {trend.actions.map((action) => (
              <div
                key={action.key}
                className="flex items-center gap-3 rounded-md px-2 py-1.5 text-footnote row-hover"
              >
                <span
                  className="w-40 shrink-0 truncate text-primary"
                  title={actionLabel(action.key)}
                >
                  {actionLabel(action.key)}
                </span>
                <span className="w-10 shrink-0 text-right font-mono text-secondary">{action.runs}</span>
                <span className="flex w-40 shrink-0 items-center gap-2">
                  <span
                    className="flex h-1.5 min-w-0 flex-1 overflow-hidden rounded-pill"
                    style={{ background: TRACK }}
                  >
                    <span style={{ width: `${action.hit_rate}%`, background: PLAN_FILL }} />
                  </span>
                  <span className="w-9 shrink-0 text-right font-mono text-secondary">{action.hit_rate}%</span>
                  {action.idle_streak >= 3 && (
                    <span className="badge shrink-0 text-warning">
                      {t("tools.trIdle", { count: action.idle_streak })}
                    </span>
                  )}
                </span>
                <span className="w-20 shrink-0 text-right font-mono text-secondary">
                  {action.avg_bytes > 0 ? formatBytes(action.avg_bytes) : "—"}
                </span>
                <span className="w-20 shrink-0 text-right font-mono text-primary">
                  {action.bytes > 0 ? formatBytes(action.bytes) : "—"}
                </span>
                <span className="w-24 shrink-0 text-tertiary">
                  {t("tools.trTrouble", { skipped: action.skipped, failed: action.failed })}
                </span>
                <span className="min-w-0 flex-1 truncate text-right font-mono text-tertiary">
                  {stampDate(action.last_at)}
                </span>
              </div>
            ))}
          </>
        )}

        <div className="mt-3 text-footnote text-tertiary">
          {staleActions.length > 0
            ? t("tools.trActionsStale", {
                count: staleActions.length,
                names: staleActions.map((a) => actionLabel(a.key)).join("、"),
              })
            : t("tools.trActionsHint")}
        </div>
      </div>

      {trend && trend.gates.length > 0 && (
        <div className="card mb-3">
          <div className="mb-3">
            <div className="text-body font-medium text-primary">{t("tools.trGateTitle")}</div>
            <div className="mt-0.5 text-caption text-tertiary">
              {t("tools.trGateSubtitle", { rounds: trend.gates[0].rounds })}
            </div>
          </div>
          {trend.gates.map((gate) => (
            <div key={gate.min_bytes} className="flex items-center gap-3 py-1.5 text-footnote">
              <span className="w-20 shrink-0 font-mono text-primary">{formatBytes(gate.min_bytes)}</span>
              <span className="flex min-w-0 flex-1 items-center gap-2">
                <span
                  className="flex h-1.5 min-w-0 flex-1 overflow-hidden rounded-pill"
                  style={{ background: TRACK }}
                >
                  <span style={{ width: `${gate.blocked_ratio}%`, background: PLAN_FILL }} />
                </span>
                <span className="w-24 shrink-0 text-secondary">
                  {t("tools.trGateBlocked", { blocked: gate.blocked, rounds: gate.rounds })}
                </span>
              </span>
              <span className="w-28 shrink-0 text-right font-mono text-secondary">
                {t("tools.trGateLost", { value: formatBytes(gate.blocked_bytes) })}
              </span>
            </div>
          ))}
          <div className="mt-2 text-footnote text-tertiary">{t("tools.trGateHint")}</div>
        </div>
      )}
    </>
  );
}
