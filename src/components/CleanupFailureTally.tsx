import { useCallback, useEffect, useState } from "react";
import { HelpTip } from "./HelpTip";
import { useTranslation } from "react-i18next";
import {
  cleanupLogFailureHolders,
  cleanupLogFailures,
  cleanupPlanReleaseAndRetry,
  cleanupPlanRetryKey,
  cleanupPlanRetryKeyAdmin,
  cleanupSkipFromKey,
  type FailureRow,
  type FailureTally,
  type Holder,
} from "@/bridge/tauri";
import { actionText } from "@/lib/entryWord";

function stamp(unix: number): string {
  const d = new Date(unix * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** 这一行现在能按哪个出口。病根不同，能做的事完全不同。 */
function outletOf(row: FailureRow): "release" | "admin" | "retry" {
  if (row.cause === "locked") return "release";
  // 没权限、或者窗口里一次都没成过：提权重试是唯一有意义的下一手。
  if (row.cause === "denied" || row.last_ok_at === 0) return "admin";
  return "retry";
}

type Line = { ok: boolean; text: string } | null;

/**
 * 「删不掉的」：最近这些天按项聚合的失败清单，每行带自己的出口。
 *
 * 对账卡回答「这一轮对不对」，这一块回答「这台机器一直在漏什么」。光把失败列出来
 * 还是半句话：被占用要知道是谁占着、有没有权限要能提权重试一次。出口按病根给，
 * 不给一个对什么都按下去都一样的「重试」。
 */
export function CleanupFailureTally({
  days,
  tick,
  onChanged,
}: {
  days: number;
  tick: number;
  onChanged?: () => void;
}) {
  const { t } = useTranslation();
  const [tally, setTally] = useState<FailureTally | null>(null);
  const [reload, setReload] = useState(0);
  const [busy, setBusy] = useState<string | null>(null);
  const [lines, setLines] = useState<Record<string, Line>>({});
  const [holders, setHolders] = useState<Record<string, Holder[]>>({});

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
  }, [days, tick, reload]);

  const setLine = useCallback((key: string, line: Line) => {
    setLines((prev) => ({ ...prev, [key]: line }));
  }, []);

  const showHolders = async (row: FailureRow) => {
    setBusy(row.key);
    try {
      const list = await cleanupLogFailureHolders(row.key);
      setHolders((prev) => ({ ...prev, [row.key]: list }));
      setLine(
        row.key,
        list.length === 0
          ? { ok: false, text: t("tools.ftNoHolders") }
          : { ok: true, text: t("tools.ftHolderCount", { count: list.length }) },
      );
    } catch (err) {
      setLine(row.key, { ok: false, text: String(err) });
    } finally {
      setBusy(null);
    }
  };

  /** 重做这一项。被占用的走「先结束占用再重试」，一条命令、一条流水。 */
  const retry = async (row: FailureRow, release: boolean) => {
    setBusy(row.key);
    try {
      if (release) {
        const out = await cleanupPlanReleaseAndRetry(row.key);
        const parts: string[] = [];
        if (out.ended.length > 0) {
          parts.push(t("tools.ftEnded", { list: out.ended.join("、") }));
        }
        if (out.stuck.length > 0) {
          parts.push(t("tools.ftStuck", { list: out.stuck.join("、") }));
        }
        if (out.left.length > 0) {
          parts.push(t("tools.ftLeftHolders", { list: out.left.join("、") }));
        }
        parts.push(
          out.ok
            ? t("tools.ftRetryOk", { size: formatSize(out.freed_bytes) })
            : t("tools.ftRetryFail", { note: out.note }),
        );
        setLine(row.key, { ok: out.ok, text: parts.join(" ") });
      } else {
        const out = await cleanupPlanRetryKey(row.key);
        setLine(
          row.key,
          out.ok
            ? { ok: true, text: t("tools.ftRetryOk", { size: formatSize(out.freed_bytes) }) }
            : { ok: false, text: t("tools.ftRetryFail", { note: out.note }) },
        );
      }
      setReload((n) => n + 1);
      onChanged?.();
    } catch (err) {
      setLine(row.key, { ok: false, text: String(err) });
    } finally {
      setBusy(null);
    }
  };

  /** 这一项以后不再清（只有目录项说得清边界）。 */
  const skipFromKey = async (row: FailureRow) => {
    setBusy(row.key);
    try {
      const rule = await cleanupSkipFromKey(row.key);
      setLine(row.key, { ok: true, text: t("tools.ftSkipped", { value: rule.value }) });
    } catch (err) {
      setLine(row.key, { ok: false, text: String(err) });
    } finally {
      setBusy(null);
    }
  };

  const retryAdmin = async (row: FailureRow) => {
    setBusy(row.key);
    try {
      const out = await cleanupPlanRetryKeyAdmin(row.key);
      setLine(
        row.key,
        out.elevated
          ? { ok: true, text: t("tools.ftRetryElevated") }
          : { ok: false, text: t("tools.ftRetryDenied") },
      );
      if (out.elevated) onChanged?.();
    } catch (err) {
      setLine(row.key, { ok: false, text: String(err) });
    } finally {
      setBusy(null);
    }
  };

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
        <div className="flex items-center gap-1.5 text-headline text-primary">
          <span>{t("tools.ftTitle")}</span>
          <HelpTip text={t("tools.ftHint")} />
        </div>
        <div className="text-footnote text-tertiary">
          {t("tools.ftSummary", { days, items: tally.items, total: tally.total })}
        </div>
      </div>
      <div className="mt-2 flex flex-col">
        {tally.rows.map((row) => {
          const outlet = outletOf(row);
          const list = holders[row.key];
          const line = lines[row.key];
          return (
            <div
              key={row.key}
              className="flex flex-wrap items-baseline gap-x-3 gap-y-1 border-b border-border/60 py-2 last:border-b-0"
              data-cl-failure={row.key}
              data-cl-cause={row.cause}
              data-cl-outlet={outlet}
            >
              <span className="min-w-0 flex-1 truncate text-body text-primary">
                {actionText(row.key, t)}
              </span>
              <span
                className="text-caption text-secondary"
                data-cl-cause-label={row.cause}
                title={row.note}
              >
                {t(`tools.ftCause_${row.cause}`)}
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
              <div className="flex w-full flex-wrap items-center gap-2">
                {outlet === "admin" ? (
                  <button
                    className="btn btn-secondary"
                    data-ft-admin={row.key}
                    disabled={busy !== null}
                    onClick={() => void retryAdmin(row)}
                  >
                    {t("tools.ftAdmin")}
                  </button>
                ) : (
                  <>
                    <button
                      className="btn btn-secondary"
                      data-ft-holders={row.key}
                      disabled={busy !== null}
                      onClick={() => void showHolders(row)}
                    >
                      {t("tools.ftHolders")}
                    </button>
                    <button
                      className="btn btn-secondary"
                      data-ft-release={row.key}
                      disabled={busy !== null}
                      onClick={() => void retry(row, outlet === "release")}
                    >
                      {outlet === "release" ? t("tools.ftRelease") : t("tools.ftRetry")}
                    </button>
                  </>
                )}
                {/* 一次性处置治不了「清了还会长回来」：目录项给一条能长期生效的排除规则。 */}
                {row.key.startsWith("folder:") && (
                  <button
                    className="btn btn-ghost btn-sm"
                    data-ft-skip={row.key}
                    disabled={busy !== null}
                    onClick={() => void skipFromKey(row)}
                  >
                    {t("tools.ftSkip")}
                  </button>
                )}
                {list && list.length > 0 && (
                  <span className="text-caption text-tertiary" data-ft-holder-list={row.key}>
                    {list.map((h) => `${h.name}(${h.pid})`).join("、")}
                  </span>
                )}
              </div>
              {row.note && (
                <div className="w-full truncate text-caption text-tertiary" title={row.note}>
                  {row.note}
                </div>
              )}
              {line && (
                <div
                  className={`w-full text-caption ${line.ok ? "text-success" : "text-warning"}`}
                  data-ft-result={row.key}
                >
                  {line.text}
                </div>
              )}
            </div>
          );
        })}
      </div>
      {tally.items > tally.rows.length && (
        <div className="mt-1 text-caption text-tertiary" data-cl-failures-more={tally.items}>
          {t("tools.ftMore", { shown: tally.rows.length })}
        </div>
      )}
    </div>
  );
}

function formatSize(bytes: number): string {
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit + 1 < units.length) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${bytes} B` : `${value.toFixed(1)} ${units[unit]}`;
}

export default CleanupFailureTally;
