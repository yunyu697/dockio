import { useCallback, useEffect, useState } from "react";
import { HelpTip } from "./HelpTip";
import { useTranslation } from "react-i18next";
import { ChevronDown, Loader2, Undo2 } from "lucide-react";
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
 *
 * 一行一句结论不够看「为什么」时，就地展开每一轮：哪一天、这一轮多少、算不算弱。
 * 弱是逐轮判的，所以时间轴末尾的连弱数才是退回的依据——把它摆出来，
 * 而不是只给一个「不如改前」的结论词让用户猜。
 */
export function CleanupChangeLedger() {
  const { t } = useTranslation();
  const [rows, setRows] = useState<ChangeRow[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [open, setOpen] = useState<string[]>([]);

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

  const toggle = (id: string) =>
    setOpen((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));

  /** 退回到谁手上：自动（连弱到门槛）还是用户自己按的。 */
  const byWhom = (row: ChangeRow) =>
    row.rollback_by === "auto"
      ? t("tools.ledByAuto")
      : row.rollback_by === "manual"
        ? t("tools.ledByManual")
        : null;

  const line = (row: ChangeRow) => {
    if (row.rolled_back_at > 0) {
      const head = t("tools.ledRolled", {
        runs: row.rollback_runs,
        size: formatBytes(row.rollback_bytes),
      });
      const by = byWhom(row);
      return by ? `${head} · ${by}` : head;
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

  /** 时间轴：最近几轮逐轮摆，末尾连弱与退回者说清楚是怎么退的。 */
  const timeline = (row: ChangeRow) => {
    const hidden = row.rounds_total - row.rounds.length;
    const by = byWhom(row);
    return (
      <div
        className="ml-2 mb-2 flex flex-col gap-1 border-l border-border/60 pl-3 text-caption"
        data-change-rounds={`${row.scope}:${row.id}`}
        data-change-rounds-total={row.rounds_total}
      >
        {hidden > 0 && (
          <span className="text-tertiary" data-change-rounds-more={hidden}>
            {t("tools.ledRoundsMore", { n: hidden })}
          </span>
        )}
        {row.rounds.map((r) => (
          <span
            key={`${r.at}:${r.bytes}`}
            className="flex flex-wrap items-center gap-x-2 gap-y-1"
            data-change-round={`${dayStamp(r.at)}:${r.bytes}`}
            data-change-round-weak={r.weak ? "1" : "0"}
            data-change-round-idle={r.idle ? "1" : "0"}
            data-change-round-blocked={r.blocked}
            data-change-round-failed={r.failed}
            data-change-round-planned={r.planned}
          >
            <span className="w-12 font-mono text-tertiary">{dayStamp(r.at)}</span>
            <span className="tabular-nums text-secondary">{formatBytes(r.bytes)}</span>
            {r.planned > 0 && (
              <span className="text-tertiary">{t("tools.ledPlanned", { size: formatBytes(r.planned) })}</span>
            )}
            {r.weak && <span className="badge text-warning">{t("tools.ledWeak")}</span>}
            {r.idle && <span className="badge text-tertiary">{t("tools.ledIdleRound")}</span>}
            {r.blocked > 0 && (
              <span className="badge text-tertiary">{t("tools.ledBlockedRound", { n: r.blocked })}</span>
            )}
            {r.failed > 0 && (
              <span className="badge text-danger">{t("tools.ledFailedRound", { n: r.failed })}</span>
            )}
          </span>
        ))}
        {(row.weak_streak > 0 || by) && (
          <span
            className={row.weak_streak > 0 ? "text-warning" : "text-tertiary"}
            data-change-tail={row.weak_streak}
          >
            {row.weak_streak > 0 && t("tools.ledTailWeak", { n: row.weak_streak })}
            {row.weak_streak > 0 && by ? " · " : ""}
            {by}
          </span>
        )}
      </div>
    );
  };

  return (
    <div className="card mb-3" data-change-ledger={rows?.length ?? -1}>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <span className="flex items-center gap-1.5 text-body text-primary">
          {t("tools.ledTitle")}
          <HelpTip text={t("tools.ledSub")} />
        </span>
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
          {rows.map((row) => {
            const id = `${row.scope}:${row.id}`;
            const shown = open.includes(id);
            return (
              <div key={id} className="border-b border-border/60 last:border-b-0">
                <div
                  className="flex flex-wrap items-center gap-x-2 gap-y-1 py-2 text-caption"
                  data-change-row={id}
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
                    <span className="text-tertiary">
                      {t(`tools.cpTrialVerdict_${row.verdict}`)}
                      {row.verdict === "pending" && row.unvoted > 0 && (
                        <span data-change-waiting={row.unvoted}>
                          {" · "}
                          {t("tools.ledWaiting", { n: row.unvoted })}
                        </span>
                      )}
                    </span>
                  )}
                  {row.rounds_total > 0 && (
                    <button
                      className="btn btn-ghost btn-sm"
                      onClick={() => toggle(id)}
                      data-change-timeline={`${id}:${shown ? "open" : "shut"}`}
                    >
                      <ChevronDown
                        className={`h-3 w-3 transition-transform ${shown ? "rotate-180" : ""}`}
                      />
                      {shown ? t("tools.ledTimelineHide") : t("tools.ledTimeline")}
                    </button>
                  )}
                  {row.can_revert && (
                    <button
                      className="btn btn-ghost btn-sm"
                      onClick={() => void revert(row)}
                      disabled={busy !== null}
                      data-change-revert={id}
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
                {shown && timeline(row)}
              </div>
            );
          })}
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
