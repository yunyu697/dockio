import { useCallback, useEffect, useState } from "react";
import { FolderSearch, Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cleanupFolderRollup, formatBytes, type CleanupFolderHistory } from "@/bridge/tauri";

function stampDate(unix: number): string {
  if (unix <= 0) return "—";
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/**
 * 按目录看的清理成效。
 *
 * 台账流水是一条条动作，回答「某一天发生了什么」；这一块回答另一个问题：
 * 「我配的那几个目录，到底哪个在真回收、哪个配了白配」。所以按目录聚合、
 * 回收多的排前面，并且能一键跳到该目录自己的流水。
 */
export function CleanupFolderRollup({
  days,
  refreshKey,
  onDrill,
}: {
  days: number;
  refreshKey: number;
  onDrill: (path: string) => void;
}) {
  const { t } = useTranslation();
  const [rows, setRows] = useState<CleanupFolderHistory[] | null>(null);
  const [failure, setFailure] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setRows(await cleanupFolderRollup(days));
      setFailure(null);
    } catch (err) {
      setFailure(String(err));
      setRows([]);
    }
  }, [days]);

  useEffect(() => {
    void load();
  }, [load, refreshKey]);

  return (
    <div className="card mb-3">
      <div className="mb-2 flex items-center gap-2">
        <FolderSearch className="h-4 w-4 text-secondary" />
        <span className="text-subhead text-primary">{t("tools.frTitle")}</span>
        <span className="text-footnote text-tertiary">
          {t("tools.frSubtitle", { days })}
        </span>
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
            <span className="w-12 shrink-0 text-right">{t("tools.frColRuns")}</span>
            <span className="w-20 shrink-0 text-right">{t("tools.frColBytes")}</span>
            <span className="w-20 shrink-0 text-right">{t("tools.frColAvg")}</span>
            <span className="w-24 shrink-0 text-right">{t("tools.frColLast")}</span>
            <span className="w-16 shrink-0" />
          </div>
          {rows.map((row) => (
            <div
              key={row.path}
              className="flex items-center gap-3 rounded-md px-2 py-1.5 text-footnote row-hover"
            >
              <span className="min-w-0 flex-1 truncate text-primary" title={row.path}>
                {row.path}
              </span>
              <span className="w-12 shrink-0 text-right font-mono text-secondary">
                {row.runs}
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
              <span className="w-16 shrink-0 text-right">
                <button
                  className="btn-ghost btn-sm"
                  onClick={() => onDrill(row.path)}
                  title={t("tools.frDrillHint")}
                >
                  {t("tools.frDrill")}
                </button>
              </span>
            </div>
          ))}
        </>
      )}
    </div>
  );
}
