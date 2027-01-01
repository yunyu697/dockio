import { useEffect, useState } from "react";
import { HelpTip } from "./HelpTip";
import { useTranslation } from "react-i18next";
import { cleanupLogReconcile, formatBytes, type ReconcileDeck } from "@/bridge/tauri";
import { actionText, sourceText } from "@/lib/entryWord";

function stamp(unix: number): string {
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/**
 * 一轮一轮的对账：预演说多少、实收多少、差额落到哪一项上。
 *
 * 台账本身是按动作一行一行的，人翻不出「这一轮整体对不对」；计划页那一行只讲
 * 一条计划的最近一次。这一块补的是整本账：有预演的轮次排在一起，短了的必须
 * 能指出是哪几项跳过/失败，指不出来的单独点名——那才是真正要人看的那几轮。
 */
export function CleanupReconcile({
  days,
  tick,
  onGoPlans,
}: {
  days: number;
  tick: number;
  /** 对账为空时给一个出去的口子：去计划页看这条计划到底跑没跑过。 */
  onGoPlans?: () => void;
}) {
  const { t } = useTranslation();
  const [deck, setDeck] = useState<ReconcileDeck | null>(null);

  useEffect(() => {
    let alive = true;
    void cleanupLogReconcile(days)
      .then((data) => {
        if (alive) setDeck(data);
      })
      .catch(() => {
        // 对账失败不该盖掉整本账：这只是一块补充视图。
        if (alive) setDeck({ rounds: [], uncovered: 0 });
      });
    return () => {
      alive = false;
    };
  }, [days, tick]);

  if (deck === null) return null;

  const rounds = deck.rounds;
  const asked = rounds.filter((round) => round.ask).length;

  return (
    <div className="card mb-3" data-cl-reconcile={rounds.length}>
      <div className="flex flex-wrap items-baseline gap-x-4 gap-y-1">
        <div className="flex items-center gap-1.5 text-headline text-primary">
          <span>{t("tools.crTitle")}</span>
          <HelpTip text={t("tools.crHint")} />
        </div>
        <div className="text-footnote text-tertiary">
          {t("tools.crCount", { count: rounds.length })}
        </div>
        {asked > 0 && (
          <div className="text-footnote text-warning" data-cl-ask={asked}>
            {t("tools.crAskCount", { count: asked })}
          </div>
        )}
      </div>
      {rounds.length === 0 ? (
        // 空着的时候要说清「为什么还没有」并且给出下一步：对账为空要么是计划没跑过，
        // 要么是还没到点，两种都只有一条出路——去计划页看一眼。
        <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-2">
          <div className="text-footnote text-tertiary">{t("tools.crEmpty")}</div>
          {onGoPlans && (
            <button type="button" className="btn btn-sm btn-secondary" onClick={onGoPlans}>
              {t("tools.crGoPlans")}
            </button>
          )}
        </div>
      ) : (
        <>
          <div className="mt-2 flex flex-col">
            {rounds.slice(0, 12).map((round) => (
              <div
                key={`${round.at}-${round.plan_id}-${round.source_key}`}
                className={`flex flex-wrap items-baseline gap-x-3 gap-y-1 border-b border-border/60 py-2 last:border-b-0 ${
                  round.ask ? "text-warning" : ""
                }`}
                data-cl-round={round.plan_id}
                data-cl-verdict={round.verdict}
                data-cl-round-ask={round.ask ? "1" : "0"}
              >
                <span className="font-mono text-footnote text-secondary">{stamp(round.at)}</span>
                <span className="min-w-0 flex-1 truncate text-body text-primary">
                  {round.plan_name || sourceText(round.source_key, t)}
                </span>
                <span className="font-mono text-footnote text-primary">
                  {t(round.dry_run ? "tools.cpForecastDry" : "tools.cpForecast", {
                    expect: formatBytes(round.forecast_bytes),
                    real: formatBytes(round.freed_bytes),
                  })}
                </span>
                <span
                  className={`text-caption ${
                    round.ask
                      ? "text-warning"
                      : round.verdict === "short"
                        ? "text-warning"
                        : round.verdict === "even" || round.verdict === "over"
                          ? "text-success"
                          : "text-tertiary"
                  }`}
                >
                  {round.verdict === "short"
                    ? t("tools.crShort", { size: formatBytes(round.delta) })
                    : round.verdict === "over"
                      ? t("tools.crOver", { size: formatBytes(-round.delta) })
                      : round.verdict === "gated"
                        ? t("tools.crGated")
                        : round.verdict === "dry"
                          ? t("tools.crDry")
                          : t("tools.crEven")}
                </span>
                {round.forecast_blind > 0 && (
                  <span className="text-caption text-tertiary">
                    {t("tools.cpForecastBlind", { count: round.forecast_blind })}
                  </span>
                )}
                {(round.skipped.length > 0 || round.failed.length > 0) && (
                  <div className="w-full text-caption text-tertiary">
                    {round.skipped.length > 0 &&
                      t("tools.crSkipped", {
                        keys: round.skipped.map((key) => actionText(key, t)).join("、"),
                      })}
                    {round.skipped.length > 0 && round.failed.length > 0 ? " · " : ""}
                    {round.failed.length > 0 &&
                      t("tools.crFailed", {
                        keys: round.failed.map((key) => actionText(key, t)).join("、"),
                      })}
                  </div>
                )}
                {round.ask && (
                  <div className="w-full text-caption text-warning">{t("tools.crAsk")}</div>
                )}
              </div>
            ))}
          </div>
          {deck.uncovered > 0 && (
            <div className="mt-1 text-caption text-tertiary" data-cl-uncovered={deck.uncovered}>
              {t("tools.crUncovered", { count: deck.uncovered })}
            </div>
          )}
        </>
      )}
    </div>
  );
}

export default CleanupReconcile;
