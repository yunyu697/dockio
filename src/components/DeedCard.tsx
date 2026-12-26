import { useTranslation } from "react-i18next";

import type { DeedLedger } from "@/bridge/tauri";

/**
 * 处置回执卡：三类来源共用一张卡。
 *
 * 形态归一处——启动项、计划任务、服务三页里这张卡长什么样、怎么摊开、
 * 空账要不要占位，都只在这里决定一次。句子按类分：只有启动项的账能换算成
 * 「省了几秒」（它的耗时来自开机应用表），另两类的账是「处置还在不在位」，
 * 报秒数就是编数字。
 */
export type DeedKind = "startup" | "task" | "service";

interface DeedCardProps {
  kind: DeedKind;
  /** 该类账本；没取到或空账时整块不渲染，不留空壳。 */
  ledger: DeedLedger | null;
  open: boolean;
  onToggle: () => void;
}

const secsOf = (ms: number) => (ms / 1000).toFixed(1);

export function DeedCard({ kind, ledger, open, onToggle }: DeedCardProps) {
  const { t } = useTranslation();
  if (!ledger || ledger.receipts.length === 0) return null;

  const inSeconds = kind === "startup";

  const summary = [
    ledger.kept > 0
      ? inSeconds
        ? t("tools.startupDeedSummaryKept", {
            kept: ledger.kept,
            secs: secsOf(ledger.saved_ms),
          })
        : t("tools.deedHeldSummary", { kept: ledger.kept })
      : "",
    ledger.pending > 0
      ? t("tools.startupDeedSummaryPending", { pending: ledger.pending })
      : "",
    ledger.still > 0 ? t("tools.startupDeedSummaryStill", { still: ledger.still }) : "",
    ledger.undone > 0 ? t("tools.startupDeedSummaryUndone", { undone: ledger.undone }) : "",
    ledger.unknown > 0
      ? t("tools.startupDeedSummaryUnknown", { unknown: ledger.unknown })
      : "",
  ]
    .filter(Boolean)
    .join(t("tools.startupDeedJoin"));

  const sentence = (deed: DeedLedger["receipts"][number]) => {
    switch (deed.verdict) {
      case "kept":
        return inSeconds
          ? t("tools.startupDeedKept", { secs: secsOf(deed.saved_ms ?? 0) })
          : t("tools.deedHeldOne");
      case "still":
        return t("tools.startupDeedStill", { secs: secsOf(deed.seen_ms ?? 0) });
      case "pending":
        return t("tools.startupDeedPending");
      case "undone":
        return kind === "task"
          ? t("tools.deedUndoneTask")
          : kind === "service"
            ? t("tools.deedUndoneService")
            : t("tools.startupDeedUndone");
      default:
        return inSeconds ? t("tools.startupDeedUnknown") : t("tools.deedUnknownState");
    }
  };

  return (
    <div
      className="rounded-lg border border-border bg-surface-raised px-3 py-2"
      data-deed-card={kind}
    >
      <div className="flex flex-wrap items-center gap-3">
        <div className="min-w-0 flex-1 text-footnote text-secondary" data-deed-summary="">
          <span className="mr-2 text-primary">{t("tools.startupDeedTitle")}</span>
          {summary}
        </div>
        <button type="button" className="chip shrink-0" onClick={onToggle} data-deed-toggle="">
          {open ? t("tools.startupDeedClose") : t("tools.startupDeedOpen")}
        </button>
      </div>
      {open && (
        <ul className="mt-2 flex flex-col gap-1" data-deed-list="">
          {ledger.receipts.map((deed) => (
            <li
              key={deed.id}
              className="flex flex-wrap items-baseline gap-x-2 text-footnote"
              data-deed={deed.verdict}
            >
              <span className="min-w-0 truncate text-primary">{deed.name}</span>
              <span className="text-tertiary">{sentence(deed)}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
