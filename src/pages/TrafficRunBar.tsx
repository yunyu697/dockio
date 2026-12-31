import { useTranslation } from "react-i18next";
import { Loader2, Pause, Play, Square, Undo2 } from "lucide-react";
import type { TrafficSnapshot } from "@/bridge/tauri";

export type TrafficRunTab = "overview" | "connections";

type Props = {
  snapshot: TrafficSnapshot;
  busy: "start" | "stop" | "pause" | null;
  tab: TrafficRunTab;
  onTabChange: (tab: TrafficRunTab) => void;
  onTogglePause: () => void;
  onStop: () => void;
};

export function TrafficRunBar({
  snapshot,
  busy,
  tab,
  onTabChange,
  onTogglePause,
  onStop,
}: Props) {
  const { t } = useTranslation();
  const isFile = snapshot.source === "file";
  const live = !!snapshot.running;
  const paused = !!snapshot.paused;
  const currentTitle = live
    ? isFile
      ? t("traffic.waitingFileTitle")
      : paused
        ? t("traffic.pausedTitle")
        : t("traffic.liveTitle")
    : t("traffic.fileDoneTitle");

  return (
    <div className="tm-ov-bar">
      <div className="tm-run-left">
        <div className="tm-seg tm-run-tabs" role="tablist" aria-label={t("traffic.tabAria")}>
          <button
            type="button"
            role="tab"
            data-run-tab="overview"
            aria-selected={tab === "overview"}
            className={`tm-seg-item${tab === "overview" ? " on" : ""}`}
            onClick={() => onTabChange("overview")}
          >
            {t("traffic.tabOverview")}
          </button>
          <button
            type="button"
            role="tab"
            data-run-tab="connections"
            aria-selected={tab === "connections"}
            className={`tm-seg-item tm-run-tab-count${tab === "connections" ? " on" : ""}`}
            onClick={() => onTabChange("connections")}
          >
            {t("traffic.tabConnections")}
            <span className="tm-run-count">{snapshot.connections.length.toLocaleString()}</span>
          </button>
        </div>
        <div className="tm-ov-status">
          <span
            className={`tm-rundot${live ? " live" : " done"}${paused ? " paused" : ""}`}
            aria-hidden
          />
          <span className="tm-ov-status-text">{currentTitle}</span>
          {!live && isFile && (
            <span className="tm-ov-note-inline">{t("traffic.fileDoneHint")}</span>
          )}
        </div>
      </div>
      <div className="tm-ov-actions">
        {live && !isFile && (
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            onClick={onTogglePause}
            disabled={busy === "pause"}
          >
            {busy === "pause" ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : paused ? (
              <Play className="h-3.5 w-3.5" />
            ) : (
              <Pause className="h-3.5 w-3.5" />
            )}
            {paused ? t("traffic.resume") : t("traffic.pause")}
          </button>
        )}
        <button
          type="button"
          className="btn btn-secondary btn-sm"
          onClick={onStop}
          disabled={busy === "stop"}
        >
          {busy === "stop" ? (
            <Loader2 className="h-3.5 w-3.5 animate-spin" />
          ) : live ? (
            <Square className="h-3.5 w-3.5" />
          ) : (
            <Undo2 className="h-3.5 w-3.5" />
          )}
          {live
            ? isFile
              ? t("traffic.stopAnalyze")
              : t("traffic.stop")
            : t("traffic.backToSetup")}
        </button>
      </div>
    </div>
  );
}
