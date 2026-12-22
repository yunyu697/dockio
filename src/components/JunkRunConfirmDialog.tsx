import { useTranslation } from "react-i18next";
import { formatBytes, type RunNowPreview } from "@/bridge/tauri";
import { JUNK_LABEL } from "@/lib/junkLabels";
import { JUNK_RISK_COLOR } from "@/lib/junkLabels";

interface JunkRunConfirmDialogProps {
  preview: RunNowPreview;
  busy?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}

/**
 * 体检行「现在清一次」在系统占用上的确认。
 *
 * 那个按钮按「最宽启用规则」的范围清，可能带上谨慎项（CBS 日志、Windows.old、
 * 预读取）——删了不可逆。一条红按钮不够：先把会动的项逐个列出来，用户点头再动。
 * 确认后带回去的范围就是这里展示的这份，后端还会再验一遍它不比授权更宽。
 */
export function JunkRunConfirmDialog({
  preview,
  busy,
  onConfirm,
  onCancel,
}: JunkRunConfirmDialogProps) {
  const { t } = useTranslation();
  const cautious = preview.cautious;
  const others = preview.ids.length - cautious.length;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-6">
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("tools.frJunkConfirmTitle")}
        className="w-full max-w-[460px] rounded-xl border border-border bg-surface p-5"
        data-junk-run-confirm=""
      >
        <div className="text-[16px] font-semibold leading-6 text-primary">
          {t("tools.frJunkConfirmTitle")}
        </div>
        <p className="mt-2 text-footnote leading-5 text-secondary">
          {t("tools.frJunkConfirmBody", {
            scope:
              preview.scope === "safe_careful"
                ? t("rules.junkScopeCareful")
                : t("rules.junkScopeSafe"),
            size: formatBytes(preview.bytes),
          })}
        </p>

        <ul className="mt-3 space-y-1">
          {cautious.map((id) => (
            <li key={id} className="flex items-start gap-2 text-footnote">
              <span className={`mt-[2px] shrink-0 ${JUNK_RISK_COLOR.careful ?? "text-warning"}`}>
                ●
              </span>
              <span className="text-primary">{t(JUNK_LABEL[id] ?? "sysJunkUnknown")}</span>
            </li>
          ))}
        </ul>

        {others > 0 && (
          <p className="mt-2 text-caption text-tertiary">
            {t("tools.frJunkConfirmOther", { count: others })}
          </p>
        )}
        {preview.needs_admin > 0 && (
          <p className="mt-2 text-caption text-warning">
            {t("tools.frJunkConfirmAdmin", { count: preview.needs_admin })}
          </p>
        )}
        {preview.unknown > 0 && (
          <p className="mt-1 text-caption text-tertiary">
            {t("tools.frJunkConfirmUnknown", { count: preview.unknown })}
          </p>
        )}

        <div className="mt-4 flex items-center justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onCancel}>
            {t("tools.frJunkConfirmCancel")}
          </button>
          <button
            type="button"
            className="btn btn-danger"
            disabled={busy}
            onClick={onConfirm}
            data-junk-run-submit=""
          >
            {t("tools.frJunkConfirmOk")}
          </button>
        </div>
      </div>
    </div>
  );
}
