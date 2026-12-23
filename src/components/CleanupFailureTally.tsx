import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { cleanupLogFailures, type FailureTally } from "@/bridge/tauri";
import { actionText } from "@/lib/entryWord";

function stamp(unix: number): string {
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/**
 * 「删不掉的」：最近这些天按项聚合的失败清单。
 *
 * 对账卡回答「这一轮对不对」，这一块回答「这台机器一直在漏什么」。逐行动作永远
 * 拼不出「最近三十天谁最常删不掉」，而这一格正是权限、文件被占用这类系统性问题
 * 唯一会自己浮上来的地方。
 */
export function CleanupFailureTally({ days, tick }: { days: number; tick: number }) {
  const { t } = useTranslation();
  const [tally, setTally] = useState<FailureTally | null>(null);

  useEffect(() => {
    let alive = true;
    void cleanupLogFailures(days)
      .then((data) => {
        if (alive) setTally(data);
      })
      .catch(() => {
        if (alive) setTally({ rows: [], total: 0, items: 0 });
      });
    return () => {
      alive = false;
    };
  }, [days, tick]);

  if (tally === null || tally.total === 0) {
    return (
      <div className="card mb-3" data-cl-failures="0">
        <div className="text-headline text-primary">{t("tools.ftTitle")}</div>
        <div className="mt-2 text-footnote text-tertiary">{t("tools.ftEmpty")}</div>
      </div>
    );
  }

  return (
    <div className="card mb-3" data-cl-failures={tally.total}>
      <div className="flex flex-wrap items-baseline gap-x-4 gap-y-1">
        <div className="text-headline text-primary">{t("tools.ftTitle")}</div>
        <div className="text-footnote text-tertiary">
          {t("tools.ftSummary", { days, items: tally.items, total: tally.total })}
        </div>
      </div>
      <div className="mt-2 flex flex-col">
        {tally.rows.map((row) => (
          <div
            key={row.key}
            className="flex flex-wrap items-baseline gap-x-3 gap-y-1 border-b border-border/60 py-2 last:border-b-0"
            data-cl-failure={row.key}
          >
            <span className="min-w-0 flex-1 truncate text-body text-primary">
              {actionText(row.key, t)}
            </span>
            <span className="font-mono text-footnote text-warning">
              {t("tools.ftCount", { count: row.count })}
            </span>
            <span className="font-mono text-footnote text-secondary">{stamp(row.last_at)}</span>
            <span
              className={`text-caption ${row.last_ok_at === 0 ? "text-warning" : "text-tertiary"}`}
              data-cl-failure-ok={row.last_ok_at === 0 ? "0" : "1"}
            >
              {row.last_ok_at === 0
                ? t("tools.ftNeverOk")
                : t("tools.ftLastOk", { when: stamp(row.last_ok_at) })}
            </span>
            {row.note && (
              <div className="w-full truncate text-caption text-tertiary" title={row.note}>
                {row.note}
              </div>
            )}
          </div>
        ))}
      </div>
      <div className="mt-2 text-caption text-tertiary">{t("tools.ftHint")}</div>
      {tally.items > tally.rows.length && (
        <div className="mt-1 text-caption text-tertiary" data-cl-failures-more={tally.items}>
          {t("tools.ftMore", { shown: tally.rows.length })}
        </div>
      )}
    </div>
  );
}

export default CleanupFailureTally;
