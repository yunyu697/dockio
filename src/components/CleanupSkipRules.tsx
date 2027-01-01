import { useCallback, useEffect, useState } from "react";
import { HelpTip } from "./HelpTip";
import { useTranslation } from "react-i18next";
import { Plus, Trash2 } from "lucide-react";
import {
  cleanupSkipAdd,
  cleanupSkipAudit,
  cleanupSkipList,
  cleanupSkipNarrow,
  cleanupSkipNarrowReceipts,
  cleanupSkipNarrowRollback,
  cleanupSkipNarrowState,
  cleanupSkipNarrowSweep,
  cleanupSkipRemove,
  formatBytes,
  type NarrowOutcome,
  type NarrowReceipt,
  type SkipAudit,
  type SkipAuditRow,
  type SkipNarrow,
  type SkipRule,
} from "@/bridge/tauri";

const KINDS = ["folder", "ext", "name"] as const;

/** 审计窗口固定 7 天：一周够看出「这条规则是不是写宽了」，也不会把上个月的事搬出来吓人。 */
const AUDIT_DAYS = 7;

/**
 * 排除清单：有些东西清了会立刻长回来，有些清了就是错的。
 *
 * 运维里最贵的一次教训不是「删错了」，是「删错了还在按计划反复删」。规则放在计划页
 * 而不是台账里：它约束的是计划执行，台账只是暴露问题的地方。
 *
 * 只约束目录目标——固定动作（临时目录、回收站、缩略图、WSL、系统占用）没有「这一块」
 * 的边界，硬开一个开关等于把整个动作关掉，那不是排除。
 *
 * 每条规则都带上「最近 7 天实际放过了多少」：写宽了的规则不会自己喊，只能靠流水说话。
 * 量线与结论（`stale` / `active` / `idle`）都由后端算；能说出更窄的一条时（`narrow`），
 * 这里给一个「改成这样」的出口——一次点击换掉规则，不让人自己去拼路径。
 */
export function CleanupSkipRules({ refreshKey = 0 }: { refreshKey?: number }) {
  const { t } = useTranslation();
  const [rules, setRules] = useState<SkipRule[] | null>(null);
  const [audit, setAudit] = useState<SkipAudit | null>(null);
  const [narrows, setNarrows] = useState<NarrowOutcome[]>([]);
  // 自动退回的回执：换窄之后连宽几轮的，后端已经自己退回去了，这里只报账。
  const [receipts, setReceipts] = useState<NarrowReceipt[]>([]);
  const [kind, setKind] = useState<(typeof KINDS)[number]>("folder");
  const [value, setValue] = useState("");
  const [note, setNote] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const [list, aud, trials, rolled] = await Promise.all([
        cleanupSkipList(),
        cleanupSkipAudit(AUDIT_DAYS),
        cleanupSkipNarrowState(),
        cleanupSkipNarrowReceipts(),
      ]);
      setRules(list);
      setAudit(aud);
      setNarrows(trials);
      setReceipts(rolled);
    } catch (err) {
      setNote(String(err));
      setRules([]);
      setAudit(null);
      setNarrows([]);
      setReceipts([]);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load, refreshKey]);

  const add = async () => {
    setNote(null);
    try {
      await cleanupSkipAdd(kind, value, "");
      setValue("");
      await load();
      setNote(t("tools.skAdded"));
    } catch (err) {
      setNote(String(err));
    }
  };

  const remove = async (id: string) => {
    setNote(null);
    try {
      await cleanupSkipRemove(id);
      await load();
    } catch (err) {
      setNote(String(err));
    }
  };

  /** 按建议换成更窄的一条：后端一次做完「加新的 + 删旧的 + 记账」。 */
  const applyNarrow = async (rule: SkipRule, narrow: SkipNarrow) => {
    setNote(null);
    try {
      await cleanupSkipNarrow(rule.id, narrow.kind, narrow.value);
      await load();
      setNote(t("tools.skNarrowDone", { value: narrow.value }));
    } catch (err) {
      setNote(String(err));
    }
  };

  /** 换窄之后反而更糟：撤掉新规则、把旧规则加回来。 */
  const rollback = async (trialId: string, oldValue: string) => {
    setNote(null);
    try {
      await cleanupSkipNarrowRollback(trialId);
      await load();
      setNote(t("tools.skNarrowRolledBack", { value: oldValue }));
    } catch (err) {
      setNote(String(err));
    }
  };

  /** 现在核对一次：跑过几轮之后不必等下一个到点，当场判、当场退。 */
  const sweep = async () => {
    setNote(null);
    try {
      const done = await cleanupSkipNarrowSweep();
      await load();
      setNote(
        done.length > 0
          ? t("tools.skRollbackSwept", { n: done.length })
          : t("tools.skRollbackNothing"),
      );
    } catch (err) {
      setNote(String(err));
    }
  };

  const outcomeOf = (ruleId: string): NarrowOutcome | undefined =>
    narrows.find((row) => row.new_rule_id === ruleId && row.active);

  const auditOf = (id: string): SkipAuditRow | undefined =>
    audit?.rows.find((row) => row.rule_id === id);

  // 该被问一句的排前面：写宽了的那条不该藏在列表底部。
  const ordered: SkipRule[] = rules
    ? audit
      ? [...rules].sort((a, b) => {
          const rank = (id: string) => {
            const idx = audit.rows.findIndex((row) => row.rule_id === id);
            return idx < 0 ? audit.rows.length : idx;
          };
          return rank(a.id) - rank(b.id);
        })
      : rules
    : [];

  return (
    <div className="card mb-3" data-skips={rules?.length ?? 0}>
      <div className="flex flex-wrap items-baseline gap-x-4 gap-y-1">
        <div className="flex items-center gap-1.5 text-headline text-primary">
          <span>{t("tools.skTitle")}</span>
          <HelpTip text={t("tools.skHint")} />
        </div>
      </div>

      {audit && audit.rows.length > 0 && (
        <div
          className={`mt-1 text-footnote ${audit.stale > 0 ? "text-warning" : "text-secondary"}`}
          data-skips-audit-summary={audit.stale}
        >
          {audit.files > 0
            ? t("tools.skAuditSummary", {
                days: audit.days,
                count: audit.rows.length,
                files: audit.files,
                size: formatBytes(audit.bytes),
                stale: audit.stale,
                limit: formatBytes(audit.limit_bytes),
              })
            : t("tools.skAuditNone", { days: audit.days })}
        </div>
      )}

      {(receipts.length > 0 || narrows.length > 0) && (
        <div className="mt-2 flex flex-col gap-1" data-skips-rollbacks={receipts.length}>
          <div className="flex items-center gap-2">
            <span className="text-caption text-tertiary">{t("tools.skRollbackTitle")}</span>
            <button className="btn btn-ghost btn-sm" data-skips-sweep onClick={() => void sweep()}>
              {t("tools.skRollbackSweep")}
            </button>
          </div>
          {receipts.length === 0 && (
            <div className="text-caption text-tertiary" data-skips-rollback-armed>
              {t("tools.skRollbackArmed")}
            </div>
          )}
          {receipts.slice(0, 5).map((row) => (
            <div
              key={row.trial_id}
              className="text-caption text-secondary"
              data-skip-rollback={row.trial_id}
              data-skip-rollback-runs={row.runs}
            >
              {t("tools.skRollbackLine", {
                value: row.old_value,
                narrow: `${row.new_kind} ${row.new_value}`,
                before: formatBytes(row.old_bytes),
                after: formatBytes(row.new_bytes),
                runs: row.runs,
              })}
              {row.handover ? ` · ${t("tools.skRollbackHandover")}` : ""}
            </div>
          ))}
        </div>
      )}

      {rules && rules.length > 0 && (
        <div className="mt-2 flex flex-col">
          {ordered.map((rule) => {
            const hit = auditOf(rule.id);
            const done = outcomeOf(rule.id);
            return (
              <div
                key={rule.id}
                className="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-border/60 py-2 last:border-b-0"
                data-skip={rule.id}
                data-skip-kind={rule.kind}
                data-skip-audit={hit?.verdict ?? "unknown"}
              >
                <span className="text-caption text-secondary">{t(`tools.skKind_${rule.kind}`)}</span>
                <span className="min-w-0 flex-1 truncate font-mono text-body text-primary" title={rule.value}>
                  {rule.value}
                </span>
                {hit && (hit.verdict === "stale" || hit.verdict === "active") && (
                  <span className={`text-caption ${hit.verdict === "stale" ? "text-warning" : "text-tertiary"}`}>
                    {hit.verdict === "stale" ? t("tools.skVerdict_stale") : t("tools.skVerdict_active")}
                    {" · "}
                    {t("tools.skAuditRow", {
                      days: audit?.days ?? AUDIT_DAYS,
                      files: hit.files,
                      size: formatBytes(hit.bytes),
                      runs: hit.runs,
                    })}
                  </span>
                )}
                {hit && hit.verdict === "idle" && (
                  <span className="text-caption text-tertiary">
                    {t("tools.skAuditIdle", { days: audit?.days ?? AUDIT_DAYS })}
                  </span>
                )}
                <button
                  className="btn btn-ghost btn-sm"
                  data-skip-remove={rule.id}
                  onClick={() => void remove(rule.id)}
                >
                  <Trash2 className="h-4 w-4" />
                  {t("tools.skRemove")}
                </button>
                {hit?.narrow && (
                  <div
                    className="flex w-full flex-wrap items-center gap-2"
                    data-skip-narrow={`${hit.narrow.kind}:${hit.narrow.value}`}
                  >
                    <span className="text-caption text-warning">
                      {t("tools.skNarrowHint", {
                        kind: t(`tools.skKind_${hit.narrow.kind}`),
                        value: hit.narrow.value,
                        why: t(`tools.skNarrowWhy_${hit.narrow.why}`),
                      })}
                    </span>
                    <button
                      className="btn btn-secondary btn-sm"
                      data-skip-narrow-apply={hit.narrow.value}
                      onClick={() => void applyNarrow(rule, hit.narrow!)}
                    >
                      {t("tools.skNarrowApply")}
                    </button>
                  </div>
                )}
                {done && (
                  <div
                    className="flex w-full flex-wrap items-center gap-2"
                    data-skip-narrow-result={done.verdict}
                  >
                    <span
                      className={`text-caption ${
                        done.verdict === "worse"
                          ? "text-danger"
                          : done.verdict === "better"
                            ? "text-success"
                            : "text-tertiary"
                      }`}
                    >
                      {t(`tools.skNarrowNow_${done.verdict}`, {
                        before: formatBytes(done.old_bytes),
                        after: formatBytes(done.new_bytes),
                        runs: done.runs,
                        freed: formatBytes(done.freed_bytes),
                      })}
                    </span>
                    {done.verdict === "worse" && (
                      <button
                        className="btn btn-secondary btn-sm"
                        data-skip-narrow-rollback={done.trial_id}
                        onClick={() => void rollback(done.trial_id, done.old_value)}
                      >
                        {t("tools.skNarrowRollback")}
                      </button>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
      {rules && rules.length === 0 && (
        <div className="mt-2 text-footnote text-tertiary" data-skips-empty>
          {t("tools.skEmpty")}
        </div>
      )}

      <div className="mt-3 flex flex-wrap items-center gap-2">
        <select
          className="input"
          value={kind}
          data-skip-kind-select
          onChange={(e) => setKind(e.target.value as (typeof KINDS)[number])}
        >
          {KINDS.map((k) => (
            <option key={k} value={k}>
              {t(`tools.skKind_${k}`)}
            </option>
          ))}
        </select>
        <input
          className="input min-w-0 flex-1"
          data-skip-value
          value={value}
          placeholder={t(`tools.skPlaceholder_${kind}`)}
          onChange={(e) => setValue(e.target.value)}
        />
        <button className="btn btn-secondary" data-skip-add onClick={() => void add()} disabled={!value.trim()}>
          <Plus className="h-4 w-4" />
          {t("tools.skAdd")}
        </button>
      </div>
      {note && (
        <div className="mt-2 text-caption text-warning" data-skip-note>
          {note}
        </div>
      )}
    </div>
  );
}

export default CleanupSkipRules;
