import { Loader2 } from "lucide-react";
import { HelpTip } from "./HelpTip";
import { useTranslation } from "react-i18next";
import { JUNK_LABEL } from "@/lib/junkLabels";
import { formatBytes, type Preflight, type PreflightLine } from "@/bridge/tauri";

/**
 * 计划这一轮的「账单」：动手之前先看清会动什么。
 *
 * 和试运行分工不同——试运行真跑一遍并写台账，这张单子只读现有读数，不占一轮。
 * 所以单子上必须把三件事分开写：会动的、量不准的（读数只能当下限）、这一轮注定
 * 会被跳过的。混成一句「预计释放 X」，就等于把不知道当成了零。
 */
export function PlanPreflightDialog({
  sheet,
  busy,
  onCancel,
  onRun,
  onFixSkip,
}: {
  sheet: Preflight;
  busy: boolean;
  onCancel: () => void;
  onRun: () => void;
  /** 「其实要清」：把这条排除规则删掉，再重新测算一遍。 */
  onFixSkip?: (ruleId: string) => void;
}) {
  const { t } = useTranslation();

  const labelOf = (line: PreflightLine) => {
    if (line.key.startsWith("junk:")) {
      const id = line.key.slice("junk:".length);
      return t(`tools.${JUNK_LABEL[id] ?? "sysJunkUnknown"}`);
    }
    if (line.key.startsWith("folder:")) return line.key.slice("folder:".length);
    switch (line.key) {
      case "temp_files":
        return t("tools.cpActTemp");
      case "recycle_bin":
        return t("tools.cpActBin");
      case "thumbnail_cache":
        return t("tools.cpActThumb");
      case "wsl_compact":
        return t("tools.cpActWsl");
      default:
        return line.key;
    }
  };

  const verdictText =
    sheet.verdict === "gated"
      ? t("tools.pfVerdictGated", {
          size: formatBytes(sheet.total_bytes),
          gate: formatBytes(sheet.gate_bytes),
        })
      : sheet.verdict === "dry"
        ? t("tools.pfVerdictDry")
        : sheet.verdict === "blind"
          ? t("tools.pfVerdictBlind")
          : t("tools.pfVerdictRun", { size: formatBytes(sheet.total_bytes) });

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-6">
      <div
        className="flex max-h-[80vh] w-full max-w-[560px] flex-col rounded-xl border border-border bg-surface p-5"
        data-pf-sheet={sheet.plan_id}
        data-pf-verdict={sheet.verdict}
      >
        <div className="flex items-center gap-1.5 text-[16px] font-semibold leading-6 text-primary">
          <span>{t("tools.pfTitle", { name: sheet.plan_name })}</span>
          <HelpTip text={t("tools.pfHint")} />
        </div>
        <p
          className={`mt-1 text-footnote leading-5 ${
            sheet.verdict === "gated" || sheet.verdict === "blind"
              ? "text-warning"
              : "text-secondary"
          }`}
          data-pf-verdict-line
        >
          {verdictText}
        </p>

        <div className="mt-3 min-h-0 flex-1 overflow-y-auto">
          {sheet.lines.length === 0 ? (
            <div className="text-footnote text-tertiary">{t("tools.pfEmpty")}</div>
          ) : (
            <div className="flex flex-col">
              {sheet.lines.map((line) => (
                <div
                  key={line.key}
                  className="flex flex-wrap items-baseline gap-x-3 gap-y-1 border-b border-border/60 py-2 last:border-b-0"
                  data-pf-line={line.key}
                  data-pf-state={line.state}
                >
                  <span className="min-w-0 flex-1 truncate text-body text-primary">
                    {labelOf(line)}
                  </span>
                  <span className="font-mono text-footnote text-secondary">
                    {line.bytes > 0 ? formatBytes(line.bytes) : "—"}
                    {line.files !== null && line.files > 0
                      ? ` · ${t("tools.pfFiles", { count: line.files })}`
                      : ""}
                  </span>
                  <span
                    className={`text-caption ${
                      line.state === "held"
                        ? "text-tertiary"
                        : line.state === "unknown"
                          ? "text-warning"
                          : line.state === "review"
                            ? "text-secondary"
                            : "text-success"
                    }`}
                  >
                    {t(`tools.pfState_${line.state}`)}
                  </span>
                  {line.skips.length > 0 && <HelpTip text={t("tools.pfSkipsHint")} />}
                  {line.note && (
                    <div className="w-full text-caption text-tertiary">{line.note}</div>
                  )}
                  {/*
                    放过的是谁：只报「放过 11 个」等于让用户相信一个看不见的判断。
                    这里给出规则本身、挡了多少、前几条路径，并留一个「其实要清」。
                  */}
                  {line.skips.length > 0 && (
                    <div className="mt-1 w-full" data-pf-skips={line.key}>
                      {line.skips.map((hit) => (
                        <div
                          key={hit.rule_id}
                          className="flex flex-wrap items-baseline gap-x-2 py-0.5 text-caption"
                          data-pf-skip={hit.rule_id}
                          data-pf-skip-kind={hit.kind}
                        >
                          <span className="text-tertiary">{t(`tools.skKind_${hit.kind}`)}</span>
                          <span
                            className="max-w-[220px] truncate font-mono text-primary"
                            title={hit.value}
                          >
                            {hit.value}
                          </span>
                          <span className="text-secondary">
                            {t("tools.pfSkipSaved", {
                              files: hit.files,
                              size: formatBytes(hit.bytes),
                            })}
                          </span>
                          {hit.samples[0] && (
                            <span
                              className="min-w-0 flex-1 truncate text-tertiary"
                              title={hit.samples.join("\n")}
                            >
                              {hit.samples[0]}
                            </span>
                          )}
                          <button
                            className="btn btn-ghost btn-sm"
                            data-pf-skip-fix={hit.rule_id}
                            disabled={busy}
                            onClick={() => onFixSkip?.(hit.rule_id)}
                          >
                            {t("tools.pfSkipFix")}
                          </button>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              ))}
            </div>
          )}
        </div>

        <div className="mt-3 text-footnote text-secondary" data-pf-total>
          {t("tools.pfSum", { size: formatBytes(sheet.total_bytes) })}
        </div>

        <div className="mt-4 flex items-center justify-end gap-2">
          <button className="btn btn-ghost" onClick={onCancel} disabled={busy}>
            {t("tools.pfClose")}
          </button>
          <button className="btn btn-secondary" onClick={onRun} disabled={busy}>
            {busy && <Loader2 className="h-4 w-4 animate-spin" />}
            {sheet.dry_run ? t("tools.pfDry") : t("tools.pfRun")}
          </button>
        </div>
      </div>
    </div>
  );
}

export default PlanPreflightDialog;
