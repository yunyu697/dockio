import { useCallback, useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import {
  Activity,
  ArrowRight,
  Bell,
  BellOff,
  Check,
  ChevronDown,
  ChevronUp,
  Loader2,
  RefreshCw,
  Settings,
  ShieldAlert,
  Star,
  Terminal,
  Trash2,
  TriangleAlert,
  X,
} from "lucide-react";
import {
  formatBytes,
  type TrafficDistributionRow,
  type TrafficNotifyEvent,
  type TrafficNotifySettings,
  type TrafficSettingsView,
} from "@/bridge/tauri";
import { TrafficNotifySettingsPanel } from "@/pages/TrafficNotifySettingsPanel";
import { HelpTip } from "@/components/HelpTip";

type Props = {
  events: TrafficNotifyEvent[];
  settings: TrafficSettingsView | null;
  settingsLoading: boolean;
  settingsError: string | null;
  onReloadSettings: () => void;
  onSaveNotifySettings: (next: TrafficNotifySettings) => Promise<TrafficNotifySettings>;
  onOpenSettings: (tab: "general" | "notify") => void;
  onMarkRead: (id?: string) => Promise<void>;
  onClear: () => Promise<void>;
  onOpenConnection: (connectionId: string) => void;
  onOpenConnections: () => void;
  onFilterService: (service: string) => void;
  onShowOverview: () => void;
};

type Tone = "amber" | "red" | "blue" | "green";

type EventView = {
  icon: ReactNode;
  tone: Tone;
  title: string;
  badge: string;
  desc: string;
  metas: string[];
  link?: { label: string; action: () => void };
  expandable: boolean;
};

function errText(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (typeof e === "string") return e;
  return String(e);
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function clockTime(ms: number): string {
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return "--:--:--";
  return `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
}

function trimNum(v: number, digits: number): string {
  let s = v.toFixed(digits);
  if (s.includes(".")) s = s.replace(/\.?0+$/, "");
  return s;
}

function fmtRate(value: number, unit: string, t: TFunction): string {
  const safe = Number.isFinite(value) && value > 0 ? value : 0;
  const suffix = t("traffic.ovPerSecond");
  if (unit === "packets") {
    return `${Math.round(safe).toLocaleString()} ${t("traffic.ovUnitPacketShort")}${suffix}`;
  }
  const bits = unit === "bits";
  const step = bits ? 1000 : 1024;
  const labels = bits
    ? ["bit", "Kbit", "Mbit", "Gbit", "Tbit"]
    : ["B", "KB", "MB", "GB", "TB"];
  let n = safe;
  let i = 0;
  while (n >= step && i < labels.length - 1) {
    n /= step;
    i += 1;
  }
  const digits = i === 0 ? 0 : n >= 100 ? 0 : n >= 10 ? 1 : 2;
  return `${trimNum(n, digits)} ${labels[i]}${suffix}`;
}

function fmtShare(pct: number): string {
  if (!Number.isFinite(pct) || pct <= 0) return "0%";
  if (pct >= 10) return `${Math.round(pct)}%`;
  return `${trimNum(pct, 1)}%`;
}

function baseName(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

function favoriteKindLabel(kind: string, t: TFunction): string {
  if (kind === "host") return t("traffic.evFavKindHost");
  if (kind === "service") return t("traffic.evFavKindService");
  if (kind === "program") return t("traffic.evFavKindProgram");
  return kind || t("traffic.evFavoriteBadge");
}

export function TrafficNotify({
  events,
  settings,
  settingsLoading,
  settingsError,
  onReloadSettings,
  onSaveNotifySettings,
  onOpenSettings,
  onMarkRead,
  onClear,
  onOpenConnection,
  onOpenConnections,
  onFilterService,
  onShowOverview,
}: Props) {
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const [busyRead, setBusyRead] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [confirmError, setConfirmError] = useState<string | null>(null);

  useEffect(() => {
    if (events.length === 0) setExpanded(new Set());
  }, [events.length]);

  const notify = settings?.notify ?? null;
  const rulesOn = !!notify && (notify.thresholdEnabled || notify.favoritesEnabled || notify.blacklistEnabled);
  const unread = events.filter((e) => !e.read).length;
  const noRules = events.length === 0 && !!notify && !rulesOn;
  const limitReached = events.length >= 30;

  const markOne = async (id: string) => {
    try {
      setActionError(null);
      await onMarkRead(id);
    } catch (e) {
      setActionError(t("traffic.markReadFailed", { error: errText(e) }));
    }
  };

  const markAll = async () => {
    if (busyRead || unread === 0) return;
    setBusyRead(true);
    setActionError(null);
    try {
      await onMarkRead();
    } catch (e) {
      setActionError(t("traffic.markReadFailed", { error: errText(e) }));
    } finally {
      setBusyRead(false);
    }
  };

  const toggleExpand = (id: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const doClear = useCallback(async () => {
    if (clearing) return;
    setClearing(true);
    setConfirmError(null);
    try {
      await onClear();
      setConfirmOpen(false);
    } catch (e) {
      setConfirmError(t("traffic.clearFailed", { error: errText(e) }));
    } finally {
      setClearing(false);
    }
  }, [clearing, onClear, t]);

  useEffect(() => {
    if (!confirmOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        if (!clearing) setConfirmOpen(false);
      } else if (e.key === "Enter") {
        e.preventDefault();
        void doClear();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [confirmOpen, clearing, doClear]);

  const expandable = (e: TrafficNotifyEvent): boolean =>
    (e.kind === "threshold" || e.kind === "nearThreshold") &&
    (e.hosts.length > 0 || e.services.length > 0);

  const eventView = (e: TrafficNotifyEvent): EventView => {
    const baseLink = (label: string, action: () => void) => ({ label, action });
    if (e.kind === "threshold") {
      const thr = fmtRate(e.thresholdValue, e.thresholdUnit, t);
      const obs = fmtRate(e.observedValue, e.thresholdUnit, t);
      return {
        icon: <Activity className="h-4 w-4" />,
        tone: "amber",
        title: t("traffic.evThresholdTitle", { value: thr }),
        badge: t("traffic.evThresholdBadge"),
        desc: t("traffic.evThresholdDesc", { observed: obs, threshold: thr }),
        metas: [
          t("traffic.evThresholdThresholdMeta", { value: thr }),
          t("traffic.evThresholdUnitMeta", { unit: unitText(e.thresholdUnit, t) }),
        ],
        link: baseLink(t("traffic.evThresholdLink"), onOpenConnections),
        expandable: expandable(e),
      };
    }
    if (e.kind === "nearThreshold") {
      const isOut = e.direction === "out";
      const thr = fmtRate(e.thresholdValue, e.thresholdUnit, t);
      const obs = fmtRate(e.observedValue, e.thresholdUnit, t);
      return {
        icon: <Activity className="h-4 w-4" />,
        tone: "amber",
        title: isOut ? t("traffic.evNearTitleOut") : t("traffic.evNearTitleIn"),
        badge: t("traffic.evNearBadge"),
        desc: isOut
          ? t("traffic.evNearDescOut", { observed: obs, threshold: thr })
          : t("traffic.evNearDescIn", { observed: obs, threshold: thr }),
        metas: [t("traffic.evThresholdThresholdMeta", { value: thr })],
        link: baseLink(t("traffic.evNearLink"), onShowOverview),
        expandable: expandable(e),
      };
    }
    if (e.kind === "blacklist") {
      const remote = e.remoteIp
        ? `${e.remoteIp}${e.remotePort ? `:${e.remotePort}` : ""}`
        : "—";
      const blPath = settings?.blacklistPath || settings?.blacklistStatus.path || "";
      return {
        icon: <ShieldAlert className="h-4 w-4" />,
        tone: "red",
        title: t("traffic.evBlacklistTitle"),
        badge: t("traffic.evBlacklistBadge"),
        desc: t("traffic.evBlacklistDesc", {
          remote,
          bytes: formatBytes(e.bytes),
        }),
        metas: [
          blPath
            ? t("traffic.evBlacklistFile", { file: baseName(blPath) })
            : t("traffic.evBlacklistFileGeneric"),
        ],
        link: e.connectionId
          ? baseLink(t("traffic.evBlacklistLink"), () => onOpenConnection(e.connectionId))
          : undefined,
        expandable: false,
      };
    }
    if (e.kind === "favorite") {
      const kind = favoriteKindLabel(e.favoriteKind, t);
      const name = e.favoriteName || e.service || e.remoteIp || "—";
      const program =
        e.program && e.program !== "-" && e.program !== "?" ? e.program : "";
      const remote = e.remoteIp
        ? `${e.remoteIp}${e.remotePort ? `:${e.remotePort}` : ""}`
        : "";
      const client = program && remote ? `${program} → ${remote}` : program || remote || "—";
      return {
        icon: <Star className="h-4 w-4" />,
        tone: "blue",
        title: t("traffic.evFavoriteTitle"),
        badge: t("traffic.evFavoriteBadge"),
        desc: t("traffic.evFavoriteDesc", {
          kind,
          name,
          bytes: formatBytes(e.bytes),
          client,
        }),
        metas: [t("traffic.evFavoriteMeta", { kind, name })],
        link: e.connectionId
          ? baseLink(t("traffic.evFavoriteLink"), () => onOpenConnection(e.connectionId))
          : undefined,
        expandable: false,
      };
    }
    if (e.kind === "newProtocol") {
      const service = e.service || "—";
      const program = e.program && e.program !== "-" && e.program !== "?" ? e.program : "—";
      return {
        icon: <Terminal className="h-4 w-4" />,
        tone: "green",
        title: t("traffic.evNewProtoTitle"),
        badge: t("traffic.evNewProtoBadge"),
        desc: t("traffic.evNewProtoDesc", {
          service,
          port: e.remotePort || "—",
          program,
        }),
        metas: [],
        link:
          e.service && e.service !== "-"
            ? baseLink(
                t("traffic.evNewProtoLink", { service: e.service }),
                () => onFilterService(e.service)
              )
            : undefined,
        expandable: false,
      };
    }
    return {
      icon: <Bell className="h-4 w-4" />,
      tone: "blue",
      title: t("traffic.evUnknownTitle"),
      badge: t("traffic.evUnknownBadge"),
      desc: t("traffic.evUnknownDesc", { kind: e.kind || "—" }),
      metas: [],
      expandable: false,
    };
  };

  const unitText = (unit: string, tr: TFunction): string => {
    if (unit === "bits") return tr("traffic.setUnitBits");
    if (unit === "packets") return tr("traffic.setUnitPackets");
    return tr("traffic.setUnitBytes");
  };

  const renderDist = (rows: TrafficDistributionRow[], amber: boolean) => {
    if (rows.length === 0) return <div className="tm-exp-empty">—</div>;
    return rows.map((row, idx) => {
      const pct = Math.max(0, Math.min(100, Number.isFinite(row.share) ? row.share : 0));
      return (
        <div className="tm-exp-row" key={`${row.name}-${idx}`}>
          <div className="tm-exp-main">
            <div className="tm-exp-name" title={row.name}>
              {row.name}
            </div>
            <div className={`tm-exp-bar${amber ? " amber" : ""}`}>
              <i style={{ width: `${pct}%` }} />
            </div>
          </div>
          <span className="tm-exp-val">{fmtShare(row.share)}</span>
        </div>
      );
    });
  };

  const renderEventsBody = () => {
    if (events.length === 0) {
      if (!settings && settingsLoading) {
        return (
          <div className="tm-notify-empty-body">
            <Loader2 className="h-5 w-5 animate-spin" />
            <p className="tm-notify-empty-text">{t("traffic.notifySettingsLoading")}</p>
          </div>
        );
      }
      if (!settings && settingsError) {
        return (
          <div className="tm-notify-empty-body">
            <TriangleAlert className="h-6 w-6 tm-tone-danger" />
            <p className="tm-notify-empty-text">
              {t("traffic.notifySettingsLoadFailed", { error: settingsError })}
            </p>
            <button type="button" className="btn btn-secondary btn-sm" onClick={onReloadSettings}>
              <RefreshCw className="h-3.5 w-3.5" />
              {t("common.retry")}
            </button>
          </div>
        );
      }
      if (noRules) {
        return (
          <div className="tm-notify-empty-body" data-notify-empty="no-rules">
            <span className="tm-empty-ic">
              <BellOff className="h-6 w-6" />
            </span>
            <h3 className="tm-empty-title">{t("traffic.notifyEmptyNoRulesTitle")}</h3>
            <p className="tm-notify-empty-text">{t("traffic.notifyEmptyNoRulesText")}</p>
            <button
              type="button"
              className="btn btn-accent btn-sm"
              data-notify-open-settings
              onClick={() => onOpenSettings("notify")}
            >
              <Settings className="h-3.5 w-3.5" />
              {t("traffic.notifyEmptyNoRulesBtn")}
            </button>
          </div>
        );
      }
      return (
        <div className="tm-notify-empty-body" data-notify-empty="waiting">
          <span className="tm-empty-ic">
            <Bell className="h-6 w-6" />
          </span>
          <h3 className="tm-empty-title">{t("traffic.notifyEmptyWaitingTitle")}</h3>
          <p className="tm-notify-empty-text">
            {t("traffic.notifyEmptyWaitingText")}
            <span className="tm-ev-dots" aria-hidden>
              <i />
              <i />
              <i />
            </span>
          </p>
        </div>
      );
    }

    return (
      <div className="tm-ev-list" data-notify-list>
        {events.map((e) => {
          const view = eventView(e);
          const isOpen = expanded.has(e.id);
          const canExpand = view.expandable;
          const onHit = () => {
            if (!e.read) void markOne(e.id);
            if (canExpand) toggleExpand(e.id);
          };
          return (
            <article
              key={e.id}
              className={`tm-ev${e.read ? "" : " unread"}`}
              data-ev-id={e.id}
              data-ev-kind={e.kind}
            >
              <div className="tm-ev-row">
                <div
                  className={`tm-ev-ic ${view.tone}`}
                  aria-hidden
                >
                  {view.icon}
                </div>
                <div
                  className="tm-ev-hit"
                  role="button"
                  tabIndex={0}
                  aria-label={`${view.title}${e.read ? "" : ` · ${t("traffic.evMarkReadAria")}`}`}
                  onClick={onHit}
                  onKeyDown={(ev) => {
                    if (ev.key === "Enter" || ev.key === " ") {
                      ev.preventDefault();
                      onHit();
                    }
                  }}
                >
                  <div className="tm-ev-top">
                    <span className="tm-ev-title">{view.title}</span>
                    <span className={`tm-ev-badge ${view.tone}`}>{view.badge}</span>
                    {e.enhanced && <span className="tm-enh">{t("traffic.ovEnh")}</span>}
                    {!e.read && <span className="tm-ev-dot" aria-hidden />}
                    {canExpand && (
                      <span
                        className="tm-ev-toggle"
                        title={isOpen ? t("traffic.evCollapseAria") : t("traffic.evExpandAria")}
                      >
                        {isOpen ? (
                          <ChevronUp className="h-3.5 w-3.5" />
                        ) : (
                          <ChevronDown className="h-3.5 w-3.5" />
                        )}
                      </span>
                    )}
                  </div>
                  <p className="tm-ev-desc">{view.desc}</p>
                  {(view.metas.length > 0 || view.link) && (
                    <div className="tm-ev-meta">
                      {view.metas.map((m, idx) => (
                        <span key={`${m}-${idx}`} className="tm-ev-meta-item">
                          {idx > 0 && <span className="tm-ev-sep">·</span>}
                          {m}
                        </span>
                      ))}
                      {view.link && (
                        <button
                          type="button"
                          className="tm-ev-link"
                          onClick={(ev) => {
                            ev.stopPropagation();
                            if (!e.read) void markOne(e.id);
                            view.link?.action();
                          }}
                        >
                          {view.link.label}
                          <ArrowRight className="h-3 w-3" />
                        </button>
                      )}
                    </div>
                  )}
                </div>
                <time className="tm-ev-time" dateTime={new Date(e.timestampMs).toISOString()}>
                  {clockTime(e.timestampMs)}
                </time>
              </div>
              {canExpand && isOpen && (
                <div className="tm-exp-panel">
                  <div className="tm-exp-col">
                    <div className="tm-exp-title">{t("traffic.evThresholdHosts")}</div>
                    {renderDist(e.hosts, false)}
                  </div>
                  <div className="tm-exp-col">
                    <div className="tm-exp-title">{t("traffic.evThresholdServices")}</div>
                    {renderDist(e.services, true)}
                  </div>
                </div>
              )}
            </article>
          );
        })}
      </div>
    );
  };

  const renderSide = () => {
    if (events.length === 0 && noRules) {
      return (
        <aside className="card tm-notify-side" data-notify-side="empty">
          <div className="tm-conn-head tm-notify-head">
            <div className="flex min-w-0 items-center gap-1.5">
              <h3 className="tm-card-title">{t("traffic.notifySettingsTitle")}</h3>
              <HelpTip text={t("traffic.notifySettingsEmptySub")} />
            </div>
          </div>
          <div className="tm-notify-empty-body">
            <span className="tm-empty-ic">
              <Settings className="h-6 w-6" />
            </span>
            <p className="tm-notify-empty-text">{t("traffic.notifySettingsEmptyText")}</p>
            <button
              type="button"
              className="btn btn-accent btn-sm"
              onClick={() => onOpenSettings("notify")}
            >
              <Settings className="h-3.5 w-3.5" />
              {t("traffic.notifySettingsEmptyBtn")}
            </button>
          </div>
        </aside>
      );
    }
    return (
      <aside className="card tm-notify-side" data-notify-side="settings">
        <div className="tm-conn-head tm-notify-head">
          <div className="flex min-w-0 items-center gap-1.5">
            <h3 className="tm-card-title">{t("traffic.notifySettingsTitle")}</h3>
            <HelpTip text={t("traffic.notifySettingsSubtitle")} />
          </div>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            data-notify-settings
            onClick={() => onOpenSettings("notify")}
          >
            <Settings className="h-3.5 w-3.5" />
            {t("traffic.notifySettingsBtn")}
          </button>
        </div>
        <div className="tm-notify-side-body">
          {settings ? (
            <TrafficNotifySettingsPanel
              settings={settings}
              variant="panel"
              onSave={onSaveNotifySettings}
            />
          ) : settingsError ? (
            <div className="tm-notify-empty-body">
              <TriangleAlert className="h-6 w-6 tm-tone-danger" />
              <p className="tm-notify-empty-text">
                {t("traffic.notifySettingsLoadFailed", { error: settingsError })}
              </p>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={onReloadSettings}
              >
                <RefreshCw className="h-3.5 w-3.5" />
                {t("common.retry")}
              </button>
            </div>
          ) : (
            <div className="tm-notify-empty-body">
              <Loader2 className="h-5 w-5 animate-spin" />
              <p className="tm-notify-empty-text">{t("traffic.notifySettingsLoading")}</p>
            </div>
          )}
        </div>
      </aside>
    );
  };

  return (
    <>
      <div className="tm-notify-grid">
        <section className="card tm-notify-events">
          <div className="tm-conn-head tm-notify-head">
            <div className="tm-conn-head-left">
              <h3 className="tm-card-title">{t("traffic.notifyTitle")}</h3>
              <HelpTip text={t("traffic.notifySubtitle")} />
            </div>
            <div className="tm-notify-actions">
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                data-notify-markall
                onClick={() => void markAll()}
                disabled={unread === 0 || busyRead}
              >
                {busyRead ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Check className="h-3.5 w-3.5" />
                )}
                {t("traffic.notifyMarkAll")}
              </button>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                data-notify-clear
                onClick={() => {
                  setConfirmError(null);
                  setConfirmOpen(true);
                }}
                disabled={events.length === 0}
              >
                <Trash2 className="h-3.5 w-3.5" />
                {t("traffic.notifyClear")}
              </button>
            </div>
          </div>
          {limitReached && <div className="tm-notify-limit">{t("traffic.notifyLimitReached")}</div>}
          {actionError && (
            <div className="alert tm-alert tm-notify-alert" role="alert">
              <TriangleAlert className="h-4 w-4 shrink-0" />
              <span className="tm-alert-text">{actionError}</span>
              <button
                type="button"
                className="tm-iconbtn"
                onClick={() => setActionError(null)}
                aria-label={t("traffic.dismiss")}
                title={t("traffic.dismiss")}
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          )}
          {renderEventsBody()}
        </section>
        {renderSide()}
      </div>

      {confirmOpen && (
        <div className="tm-modal-backdrop tm-confirm-backdrop">
          <div
            className="card tm-confirm"
            role="dialog"
            aria-modal="true"
            aria-labelledby="tm-clear-confirm-title"
          >
            <span className="tm-confirm-ic">
              <Trash2 className="h-5 w-5" />
            </span>
            <h3 className="tm-confirm-title" id="tm-clear-confirm-title">
              {t("traffic.clearConfirmTitle")}
            </h3>
            <p className="tm-confirm-text">
              {t("traffic.clearConfirmText", { count: events.length })}
            </p>
            {confirmError && (
              <div className="tm-confirm-error" role="alert">
                {confirmError}
              </div>
            )}
            <div className="tm-confirm-actions">
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                data-confirm-cancel
                disabled={clearing}
                onClick={() => setConfirmOpen(false)}
              >
                {t("common.cancel")}
              </button>
              <button
                type="button"
                className="btn btn-accent btn-sm tm-btn-danger"
                data-confirm-clear
                disabled={clearing}
                onClick={() => void doClear()}
              >
                {clearing ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Trash2 className="h-3.5 w-3.5" />
                )}
                {clearing ? t("traffic.clearConfirmBusy") : t("traffic.clearConfirmOk")}
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
