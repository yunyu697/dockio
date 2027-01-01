import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Check,
  FolderOpen,
  Loader2,
  Lock,
  RefreshCw,
  Settings,
  TriangleAlert,
  X,
} from "lucide-react";
import {
  trafficPickDataFile,
  type TrafficGeoDbStatus,
  type TrafficNotifySettings,
  type TrafficSettingsView,
} from "@/bridge/tauri";
import { TrafficNotifySettingsPanel } from "@/pages/TrafficNotifySettingsPanel";
import { HelpTip } from "@/components/HelpTip";

export type TrafficSettingsTab = "general" | "notify";

type Props = {
  tab: TrafficSettingsTab;
  onTabChange: (tab: TrafficSettingsTab) => void;
  onClose: () => void;
  settings: TrafficSettingsView | null;
  loading: boolean;
  error: string | null;
  onReload: () => void;
  onSaveNotifySettings: (next: TrafficNotifySettings) => Promise<TrafficNotifySettings>;
  onSaveGeneral: (
    countryMmdb: string,
    asnMmdb: string,
    blacklistPath: string
  ) => Promise<TrafficSettingsView>;
};

type GeneralKey = "country" | "asn" | "blacklist";

function errText(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (typeof e === "string") return e;
  return String(e);
}

export function TrafficSettingsModal({
  tab,
  onTabChange,
  onClose,
  settings,
  loading,
  error,
  onReload,
  onSaveNotifySettings,
  onSaveGeneral,
}: Props) {
  const { t } = useTranslation();
  const [country, setCountry] = useState(settings?.countryMmdb ?? "");
  const [asn, setAsn] = useState(settings?.asnMmdb ?? "");
  const [blacklist, setBlacklist] = useState(settings?.blacklistPath ?? "");
  const [picking, setPicking] = useState<GeneralKey | null>(null);
  const [pickError, setPickError] = useState<string | null>(null);
  const [applying, setApplying] = useState(false);
  const [applied, setApplied] = useState(false);
  const [applyError, setApplyError] = useState<string | null>(null);

  const baseCountry = settings?.countryMmdb ?? "";
  const baseAsn = settings?.asnMmdb ?? "";
  const baseBlacklist = settings?.blacklistPath ?? "";

  useEffect(() => {
    setCountry(baseCountry);
    setAsn(baseAsn);
    setBlacklist(baseBlacklist);
  }, [baseCountry, baseAsn, baseBlacklist]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        if (!applying) onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [applying, onClose]);

  const readOnly = !!settings?.readOnly;
  const disabled = !settings || loading || readOnly || applying;
  const dirty =
    !!settings &&
    (country.trim() !== baseCountry.trim() ||
      asn.trim() !== baseAsn.trim() ||
      blacklist.trim() !== baseBlacklist.trim());

  const editField = (key: GeneralKey, value: string) => {
    setApplied(false);
    setApplyError(null);
    setPickError(null);
    if (key === "country") setCountry(value);
    else if (key === "asn") setAsn(value);
    else setBlacklist(value);
  };

  const browse = async (key: GeneralKey) => {
    if (disabled || picking) return;
    setPickError(null);
    setPicking(key);
    try {
      const path = await trafficPickDataFile(key);
      if (path) editField(key, path);
    } catch (e) {
      setPickError(t("traffic.modalPickFailed", { error: errText(e) }));
    } finally {
      setPicking(null);
    }
  };

  const apply = async () => {
    if (!settings || readOnly || !dirty || applying) return;
    setApplying(true);
    setApplyError(null);
    setApplied(false);
    try {
      await onSaveGeneral(country.trim(), asn.trim(), blacklist.trim());
      setApplied(true);
    } catch (e) {
      setApplyError(t("traffic.modalApplyFailed", { error: errText(e) }));
    } finally {
      setApplying(false);
    }
  };

  const statusView = (key: GeneralKey) => {
    const status: TrafficGeoDbStatus | undefined = settings
      ? key === "country"
        ? settings.countryStatus
        : key === "asn"
          ? settings.asnStatus
          : settings.blacklistStatus
      : undefined;
    const currentPath =
      key === "country" ? baseCountry : key === "asn" ? baseAsn : baseBlacklist;
    if (!status) {
      return { tone: "muted", icon: null, text: t("traffic.modalStatusNotConfigured") };
    }
    if (status.error) {
      return {
        tone: "err",
        icon: <TriangleAlert className="h-3.5 w-3.5" />,
        text: t("traffic.modalStatusError", { error: status.error }),
      };
    }
    if (status.loaded) {
      if (key === "blacklist") {
        return {
          tone: "ok",
          icon: <Check className="h-3.5 w-3.5" />,
          text: t("traffic.modalStatusImported", { count: status.count }),
        };
      }
      return {
        tone: "ok",
        icon: <Check className="h-3.5 w-3.5" />,
        text: status.updatedDate
          ? t("traffic.modalStatusLoadedDate", { date: status.updatedDate })
          : t("traffic.modalStatusLoaded"),
      };
    }
    if (currentPath.trim() || status.path.trim()) {
      return {
        tone: "muted",
        icon: <TriangleAlert className="h-3.5 w-3.5" />,
        text: t("traffic.modalStatusNotLoaded"),
      };
    }
    return {
      tone: "muted",
      icon: null,
      text: t("traffic.modalStatusNotConfigured"),
    };
  };

  const fields: Array<{
    key: GeneralKey;
    label: string;
    desc: string;
    value: string;
    placeholder: string;
  }> = [
    {
      key: "country",
      label: t("traffic.modalGeoLabel"),
      desc: t("traffic.modalGeoDesc"),
      value: country,
      placeholder: "GeoIP2-Country.mmdb",
    },
    {
      key: "asn",
      label: t("traffic.modalAsnLabel"),
      desc: t("traffic.modalAsnDesc"),
      value: asn,
      placeholder: "GeoLite2-ASN.mmdb",
    },
    {
      key: "blacklist",
      label: t("traffic.modalBlacklistLabel"),
      desc: t("traffic.modalBlacklistDesc"),
      value: blacklist,
      placeholder: "blacklist.txt",
    },
  ];

  return (
    <div
      className="tm-modal-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && !applying) onClose();
      }}
    >
      <div
        className="tm-settings-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="tm-settings-title"
      >
        <div className="tm-settings-head">
          <div className="tm-settings-title" id="tm-settings-title">
            <Settings className="h-4 w-4" />
            {t("traffic.modalTitle")}
          </div>
          <button
            type="button"
            className="tm-iconbtn"
            data-settings-close
            aria-label={t("traffic.modalCloseAria")}
            title={t("traffic.modalCloseAria")}
            onClick={onClose}
            disabled={applying}
          >
            <X className="h-4 w-4" />
          </button>
        </div>
        <div className="tm-settings-tabs" role="tablist" aria-label={t("traffic.modalTabAria")}>
          <button
            type="button"
            role="tab"
            data-settings-tab="general"
            aria-selected={tab === "general"}
            className={`tm-settings-tab${tab === "general" ? " on" : ""}`}
            onClick={() => onTabChange("general")}
          >
            {t("traffic.modalTabGeneral")}
          </button>
          <button
            type="button"
            role="tab"
            data-settings-tab="notify"
            aria-selected={tab === "notify"}
            className={`tm-settings-tab${tab === "notify" ? " on" : ""}`}
            onClick={() => onTabChange("notify")}
          >
            {t("traffic.modalTabNotify")}
          </button>
        </div>

        {!settings && loading ? (
          <div className="tm-settings-center">
            <Loader2 className="h-5 w-5 animate-spin" />
            <span>{t("traffic.notifySettingsLoading")}</span>
          </div>
        ) : !settings && error ? (
          <div className="tm-settings-center">
            <TriangleAlert className="h-5 w-5 tm-tone-danger" />
            <span>{t("traffic.notifySettingsLoadFailed", { error })}</span>
            <button type="button" className="btn btn-secondary btn-sm" onClick={onReload}>
              <RefreshCw className="h-3.5 w-3.5" />
              {t("common.retry")}
            </button>
          </div>
        ) : settings && tab === "general" ? (
          <div className="tm-settings-body">
            {readOnly && (
              <div className="tm-settings-note" role="status">
                <span className="tm-settings-note-left">
                  <TriangleAlert className="h-4 w-4" />
                  {t("traffic.modalReadOnlyNote")}
                </span>
                <span className="badge tm-badge tm-badge-paused">
                  {t("traffic.modalReadOnlyBadge")}
                </span>
              </div>
            )}
            {fields.map((f) => {
              const st = statusView(f.key);
              return (
                <section className="tm-set-field" key={f.key} data-general-field={f.key}>
                  <div className="tm-sf-top">
                    <div className="min-w-0">
                      <div className="flex items-center gap-1.5">
                        <div className="tm-sf-label">{f.label}</div>
                        <HelpTip text={f.desc} />
                      </div>
                    </div>
                    <span className={`tm-set-status ${st.tone}`}>
                      {st.icon}
                      {st.text}
                    </span>
                  </div>
                  <div className="tm-sf-row">
                    <input
                      type="text"
                      className="input tm-mono"
                      value={f.value}
                      disabled={disabled}
                      placeholder={f.placeholder}
                      aria-label={f.label}
                      data-general-path={f.key}
                      spellCheck={false}
                      onChange={(e) => editField(f.key, e.target.value)}
                    />
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      data-general-browse={f.key}
                      disabled={disabled || picking !== null}
                      onClick={() => void browse(f.key)}
                    >
                      {picking === f.key ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <FolderOpen className="h-3.5 w-3.5" />
                      )}
                      {t("traffic.modalBrowse")}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      data-general-clear={f.key}
                      disabled={disabled || !f.value}
                      onClick={() => editField(f.key, "")}
                    >
                      {t("traffic.modalClear")}
                    </button>
                  </div>
                </section>
              );
            })}
            {pickError && (
              <div className="alert tm-alert tm-settings-alert" role="alert">
                <TriangleAlert className="h-4 w-4 shrink-0" />
                <span className="tm-alert-text">{pickError}</span>
              </div>
            )}
            {applyError && (
              <div className="alert tm-alert tm-settings-alert" role="alert">
                <TriangleAlert className="h-4 w-4 shrink-0" />
                <span className="tm-alert-text">{applyError}</span>
              </div>
            )}
            {dirty && !readOnly && (
              <div className="tm-settings-dirty">
                <TriangleAlert className="h-3.5 w-3.5" />
                {t("traffic.modalStatusDirty")}
              </div>
            )}
          </div>
        ) : settings ? (
          <div className="tm-settings-body tm-settings-body-notify">
            <TrafficNotifySettingsPanel
              settings={settings}
              variant="modal"
              onSave={onSaveNotifySettings}
            />
          </div>
        ) : null}

        <div className="tm-settings-foot">
          <span className="tm-settings-lock flex items-center gap-1.5">
            <Lock className="h-3.5 w-3.5" />
            <HelpTip text={t("traffic.modalFootLock")} />
          </span>
          <div className="tm-settings-acts">
            {tab === "general" && applied && !dirty && (
              <span className="tm-settings-applied" role="status">
                <Check className="h-3.5 w-3.5" />
                {t("traffic.modalApplied")}
              </span>
            )}
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              data-settings-close
              disabled={applying}
              onClick={onClose}
            >
              {t("traffic.modalClose")}
            </button>
            {tab === "general" && (
              <button
                type="button"
                className="btn btn-accent btn-sm"
                data-settings-apply
                disabled={!settings || loading || readOnly || !dirty || applying}
                onClick={() => void apply()}
              >
                {applying ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                ) : (
                  <Check className="h-3.5 w-3.5" />
                )}
                {applying ? t("traffic.modalApplying") : t("traffic.modalApply")}
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
