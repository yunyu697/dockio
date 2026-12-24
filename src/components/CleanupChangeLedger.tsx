import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Loader2, Undo2 } from "lucide-react";
import {
  cleanupChangeRevert,
  cleanupChangeRows,
  cleanupChangeSweep,
  formatBytes,
  type ChangeRow,
} from "@/bridge/tauri";

/** 只到天：`MM-DD`。改动账看的是「哪一天改的」，不要时分。 */
function dayStamp(unix: number): string {
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/**
 * 改动账：把「改完认没认」收在一处。
 *
 * 规则页与计划页各自都有自己那一行回执，但它们回答的是「这条规则/这条计划」；
 * 用户真正会问的是「我最近改过些什么、哪一处还不如改前」。三处分开看就得两边翻，
 * 所以这里合成一张：同样的结论词、同样一个退回出口、一个「全部核对」。
 */
export function CleanupChangeLedger() {
  const { t } = useTranslation();
  const [rows, setRows] = useState<ChangeRow[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setRows(await cleanupChangeRows());
    } catch (err) {
      setFailure(String(err));
      setRows([]);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const sweep = async () => {
    setBusy("sweep");
    setFailure(null);
    setNote(null);
    try {
      const done = await cleanupChangeSweep();
      await load();
      setNote(done.length > 0 ? t("tools.ledSwept", { n: done.length }) : t("tools.ledSweepNothing"));
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  const revert = async (row: ChangeRow) => {
    setBusy(`${row.scope}:${row.id}`);
    setFailure(null);
    setNote(null);
    try {
      await cleanupChangeRevert(row.scope, row.id);
      await load();
      setNote(t("tools.ledReverted"));
    } catch (err) {
      setFailure(String(err));
    } finally {
      setBusy(null);
    }
  };

  const line = (row: ChangeRow) => {
    if (row.rolled_back_at > 0) {
      return t("tools.ledRolled", {
        runs: row.rollback_runs,
        size: formatBytes(row.rollback_bytes),
      });
    }
    if (row.scope === "skip") {
      return t("tools.ledLine_skip", {
        when: dayStamp(row.at),
        before: row.before_text,
        runs: row.runs,
        size: formatBytes(row.bytes),
        was: formatBytes(row.before_bytes),
      });
    }
    const keys = row.changed
      .map((key) => t(`tools.cpTrialKey_${key}`))
      .join(t("tools.cpTrialKeyJoin"));
    return t("tools.ledLine_plan", {
      when: dayStamp(row.at),
      keys,
      runs: row.runs,
      size: formatBytes(row.bytes),
      before:
        row.before_runs > 0
          ? formatBytes(Math.round(row.before_bytes / row.before_runs))
          : t("tools.cpTrialNoBaseline"),
    });
  };

  const tone = (row: ChangeRow) =>
    row.rolled_back_at > 0
      ? "text-tertiary"
      : row.verdict === "worse"
        ? "text-warning"
        : row.verdict === "better"
          ? "text-success"
          : "text-secondary";

  return (
    <div className="card mb-3" data-change-ledger={rows?.length ?? -1}>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <span className="text-body text-primary">{t("tools.ledTitle")}</span>
        <span className="min-w-0 flex-1 text-caption text-tertiary">{t("tools.ledSub")}</span>
        <button
          className="btn btn-ghost btn-sm"
          onClick={() => void sweep()}
          disabled={busy !== null}
          data-change-sweep
        >
          {busy === "sweep" && <Loader2 className="h-3 w-3 animate-spin" />}
          {t("tools.ledSweep")}
        </button>
      </div>

      {rows === null ? (
        <div className="mt-2 flex items-center gap-2 text-caption text-secondary">
          <Loader2 className="h-3 w-3 animate-spin" />
          {t("common.loading")}
        </div>
      ) : rows.length === 0 ? (
        <div className="mt-2 text-caption text-tertiary" data-change-empty>
          {t("tools.ledEmpty")}
        </div>
      ) : (
        <div className="mt-1 flex flex-col">
          {rows.map((row) => (
            <div
              key={`${row.scope}:${row.id}`}
              className="flex flex-wrap items-center gap-x-2 gap-y-1 border-b border-border/60 py-2 text-caption last:border-b-0"
              data-change-row={`${row.scope}:${row.id}`}
              data-change-verdict={row.verdict}
              data-change-rolled={row.rolled_back_at}
            >
              <span className="badge">{t(`tools.ledScope_${row.scope}`)}</span>
              <span
                className="min-w-0 max-w-[16rem] truncate font-mono text-primary"
                title={row.subject}
              >
                {row.subject}
              </span>
              <span className={`min-w-0 flex-1 ${tone(row)}`}>{line(row)}</span>
              {row.rolled_back_at === 0 && (
                <span className="text-tertiary">{t(`tools.cpTrialVerdict_${row.verdict}`)}</span>
              )}
              {row.can_revert && (
                <button
                  className="btn btn-ghost btn-sm"
                  onClick={() => void revert(row)}
                  disabled={busy !== null}
                  data-change-revert={`${row.scope}:${row.id}`}
                >
                  <Undo2 className="h-3 w-3" />
                  {t("tools.cpTrialRevert")}
                </button>
              )}
              {!row.live && row.rolled_back_at === 0 && (
                <span className="text-tertiary" data-change-gone>
                  {t("tools.ledGone")}
                </span>
              )}
            </div>
          ))}
        </div>
      )}

      {note && <div className="mt-2 text-caption text-success">{note}</div>}
      {failure && (
        <div className="mt-2 break-all text-caption text-danger" data-change-failure>
          {failure}
        </div>
      )}
    </div>
  );
}
