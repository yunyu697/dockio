import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Loader2 } from "lucide-react";
import {
  cleanupPlanAdvice,
  cleanupPlanSetEnabled,
  cleanupPlanTune,
  formatBytes,
  type CleanupPlanAdvice,
} from "@/bridge/tauri";
import { actionText } from "@/lib/entryWord";

/**
 * 按台账调整计划：把趋势页的诊断结论变成一次点击。
 *
 * 规矩：这里只摆建议，写回全靠用户点。「去掉空转动作」与「门槛设为 X」都是实测
 * 出来的数字（动作跑过几次、命中几次；门槛候选来自实测轮次的分位数），不是默认值。
 *
 * 而且默认**不展开**：一进体检页就铺一屏「建议你改这改那」，正文从此没人看。
 * 收起时只留一行说清这里有什么，展开与不展开都由用户点。
 */
export function CleanupAdvice({ refreshKey }: { refreshKey: number }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [advice, setAdvice] = useState<CleanupPlanAdvice[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const rows = await cleanupPlanAdvice(8);
      setAdvice(rows);
      setFailure(null);
    } catch (err) {
      setFailure(String(err));
      setAdvice([]);
    }
  }, []);

  // 没展开就不问后端：收起态不该为一次没人看的查询付代价。
  useEffect(() => {
    if (!open) return;
    void load();
  }, [load, refreshKey, open]);

  const actionLabel = (key: string) => actionText(key, t);

  const run = useCallback(
    async (fn: () => Promise<unknown>, done: string) => {
      setBusy(true);
      setFailure(null);
      setMessage(null);
      try {
        await fn();
        await load();
        setMessage(done);
      } catch (err) {
        setFailure(String(err));
      } finally {
        setBusy(false);
      }
    },
    [load],
  );

  const rows = advice ?? [];

  return (
    <div className="card mb-3">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <div className="text-body font-medium text-primary">{t("tools.caTitle")}</div>
          <div className="mt-0.5 text-caption text-tertiary">
            {open ? t("tools.caSubtitle") : t("tools.caCollapsed")}
          </div>
        </div>
        <button
          className="btn btn-secondary btn-sm shrink-0"
          data-advice-toggle={open ? "open" : "closed"}
          aria-expanded={open}
          onClick={() => setOpen((v) => !v)}
        >
          {open ? t("tools.caHide") : t("tools.caShow")}
        </button>
      </div>

      {!open ? null : (
        <>
          {message && (
            <div className="mb-3 mt-3 whitespace-pre-wrap break-all text-footnote text-primary">{message}</div>
          )}
          {failure && (
            <div className="mb-3 mt-3 whitespace-pre-wrap break-all text-footnote text-danger">{failure}</div>
          )}

          {advice === null ? (
            <div className="mt-3 flex items-center gap-2 text-body text-secondary">
              <Loader2 className="h-4 w-4 animate-spin" />
              {t("common.loading")}
            </div>
          ) : rows.length === 0 ? (
            <div className="mt-3 text-body text-secondary">{t("tools.caNoPlans")}</div>
          ) : (
            rows.map((item) => {
          const drops = item.actions.filter((a) => a.drop);
          return (
            <div
              key={item.plan_id}
              className="mb-2 rounded-md border border-border px-3 py-2 last:mb-0"
            >
              <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                <span className="text-body text-primary">{item.plan_name}</span>
                {!item.enabled && <span className="badge">{t("tools.caOff")}</span>}
                {item.dry_run && <span className="badge">{t("tools.caDry")}</span>}
                <span className="text-footnote text-tertiary">
                  {t("tools.caCurrent", {
                    threshold: item.min_bytes > 0 ? formatBytes(item.min_bytes) : t("tools.caNoGate"),
                    rounds: item.rounds,
                  })}
                </span>
              </div>

              {item.rounds > 0 && (
                <div className="mt-1 text-footnote text-secondary">
                  {t("tools.caObserved", {
                    median: formatBytes(item.median_bytes),
                    rounds: item.rounds,
                  })}
                </div>
              )}

              <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
                {item.actions.map((action) => (
                  <span
                    key={action.key}
                    className={`badge ${action.drop ? "text-warning" : ""}`}
                    title={t("tools.caActionHint", {
                      runs: action.runs,
                      hits: action.hits,
                      idle: action.idle_streak,
                    })}
                  >
                    {actionLabel(action.key)} {action.hits}/{action.runs}
                  </span>
                ))}
                {item.actions.length === 0 && (
                  <span className="text-footnote text-tertiary">{t("tools.caNoActions")}</span>
                )}
              </div>

              {item.silent && (
                <div className="mt-2 text-footnote text-warning">{t("tools.caSilent", { rounds: item.rounds })}</div>
              )}

              <div className="mt-2 flex flex-wrap items-center gap-2">
                {drops.length > 0 && (
                  <button
                    className="btn btn-secondary"
                    disabled={busy}
                    onClick={() =>
                      void run(
                        () =>
                          cleanupPlanTune(
                            item.plan_id,
                            drops.map((a) => a.key),
                          ),
                        t("tools.caAppliedDrop", {
                          count: drops.length,
                          names: drops.map((a) => actionLabel(a.key)).join("、"),
                        }),
                      )
                    }
                  >
                    {t("tools.caDrop", { count: drops.length })}
                  </button>
                )}
                {item.options.map((option) => (
                  <button
                    key={option.min_bytes}
                    className="btn btn-ghost"
                    disabled={busy || option.min_bytes === item.min_bytes}
                    onClick={() =>
                      void run(
                        () => cleanupPlanTune(item.plan_id, [], option.min_bytes),
                        t("tools.caAppliedGate", { value: formatBytes(option.min_bytes) }),
                      )
                    }
                  >
                    {t("tools.caGate", {
                      value: formatBytes(option.min_bytes),
                      blocks: option.blocks,
                      rounds: option.rounds,
                    })}
                  </button>
                ))}
                {item.silent && item.enabled && (
                  <button
                    className="btn btn-ghost"
                    disabled={busy}
                    onClick={() =>
                      void run(
                        () => cleanupPlanSetEnabled(item.plan_id, false),
                        t("tools.caAppliedOff"),
                      )
                    }
                  >
                    {t("tools.caTurnOff")}
                  </button>
                )}
              </div>
            </div>
          );
        })
      )}

              <div className="mt-3 text-footnote text-tertiary">{t("tools.caHint")}</div>
        </>
      )}
    </div>
  );
}
