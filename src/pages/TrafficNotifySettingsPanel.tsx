import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, Globe, Loader2, Lock, Volume2 } from "lucide-react";
import type { TrafficNotifySettings, TrafficSettingsView } from "@/bridge/tauri";
import { HelpTip } from "@/components/HelpTip";

type Props = {
  settings: TrafficSettingsView;
  variant: "panel" | "modal";
  onSave: (next: TrafficNotifySettings) => Promise<TrafficNotifySettings>;
};

function errText(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (typeof e === "string") return e;
  return String(e);
}

function baseName(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

function parseNonNegative(text: string): number | null {
  const trimmed = text.trim();
  if (!trimmed) return null;
  const n = Number(trimmed);
  return Number.isFinite(n) && n >= 0 ? n : null;
}

function thresholdInput(value: number): string {
  if (!Number.isFinite(value) || value < 0) return "0";
  return String(value);
}

export function TrafficNotifySettingsPanel({ settings, variant, onSave }: Props) {
  const { t } = useTranslation();
  const notify = settings.notify;
  const [draft, setDraft] = useState<TrafficNotifySettings>(notify);
  const [thresholdText, setThresholdText] = useState(() => thresholdInput(notify.thresholdValue));
  const [volume, setVolume] = useState(notify.volume);
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const saveSeq = useRef(0);

  useEffect(() => {
    setDraft(notify);
    setThresholdText(thresholdInput(notify.thresholdValue));
    setVolume(notify.volume);
  }, [notify]);

  useEffect(
    () => () => {
      saveSeq.current += 1;
    },
    []
  );

  const rollback = () => {
    setDraft(notify);
    setThresholdText(thresholdInput(notify.thresholdValue));
    setVolume(notify.volume);
  };

  const commit = async (next: TrafficNotifySettings) => {
    const seq = ++saveSeq.current;
    setSaving(true);
    setSaved(false);
    setError(null);
    try {
      await onSave(next);
      if (seq === saveSeq.current) setSaved(true);
    } catch (e) {
      if (seq === saveSeq.current) {
        setError(t("traffic.setSaveFailed", { error: errText(e) }));
        rollback();
      }
    } finally {
      if (seq === saveSeq.current) setSaving(false);
    }
  };

  const edit = (patch: Partial<TrafficNotifySettings>) => {
    setDraft((prev) => ({ ...prev, ...patch }));
    setSaved(false);
    setError(null);
  };

  const commitVolume = () => {
    if (volume === notify.volume || saving) return;
    void commit({ ...draft, volume });
  };

  const toggleThreshold = (nextOn: boolean) => {
    if (nextOn) {
      const parsed = parseNonNegative(thresholdText);
      if (parsed === null) {
        setError(t("traffic.setThresholdInvalid"));
        return;
      }
      if (parsed <= 0) {
        setError(t("traffic.setThresholdPositive"));
        return;
      }
      edit({ thresholdEnabled: true, thresholdValue: parsed });
      void commit({ ...draft, thresholdEnabled: true, thresholdValue: parsed });
      return;
    }
    const parsed = parseNonNegative(thresholdText);
    const next = {
      ...draft,
      thresholdEnabled: false,
      thresholdValue: parsed === null ? draft.thresholdValue : parsed,
    };
    edit({ thresholdEnabled: false, thresholdValue: next.thresholdValue });
    void commit(next);
  };

  const commitThreshold = () => {
    const parsed = parseNonNegative(thresholdText);
    if (parsed === null) {
      setError(t("traffic.setThresholdInvalid"));
      return;
    }
    if (draft.thresholdEnabled && parsed <= 0) {
      setError(t("traffic.setThresholdPositive"));
      return;
    }
    if (parsed === notify.thresholdValue) {
      setError(null);
      return;
    }
    edit({ thresholdValue: parsed });
    void commit({ ...draft, thresholdValue: parsed });
  };

  const toggle = (
    key:
      | "thresholdEnabled"
      | "favoritesEnabled"
      | "blacklistEnabled"
      | "channelSound",
    next: boolean
  ) => {
    if (key === "thresholdEnabled") {
      toggleThreshold(next);
      return;
    }
    edit({ [key]: next } as Pick<TrafficNotifySettings, typeof key>);
    void commit({ ...draft, [key]: next });
  };

  const blacklistFile = settings.blacklistPath
    ? baseName(settings.blacklistPath)
    : settings.blacklistStatus.path
      ? baseName(settings.blacklistStatus.path)
      : "";
  const blacklistSummary = blacklistFile
    ? settings.blacklistStatus.loaded
      ? t("traffic.setBlacklistSummary", {
          file: blacklistFile,
          count: settings.blacklistStatus.count,
        })
      : `${blacklistFile} · ${t("traffic.setBlacklistNotLoaded")}`
    : t("traffic.setBlacklistUnset");

  const volumePct = Math.max(0, Math.min(100, Number.isFinite(volume) ? volume : 0));

  return (
    <div className={`tm-set-panel${variant === "modal" ? " is-modal" : ""}`}>
      {(error || saving || saved) && (
        <div
          className={`tm-set-save-status${error ? " err" : saved ? " ok" : ""}`}
          role={error ? "alert" : "status"}
        >
          {error ? (
            error
          ) : saving ? (
            <>
              <Loader2 className="h-3 w-3 animate-spin" />
              {t("traffic.setSaving")}
            </>
          ) : (
            <>
              <Check className="h-3 w-3" />
              {t("traffic.setSaved")}
            </>
          )}
        </div>
      )}
      <div className="tm-vol-row">
        <Volume2 className="h-4 w-4" />
        <span className="tm-vol-label">{t("traffic.setVolume")}</span>
        <input
          type="range"
          className="tm-vol-range"
          min={0}
          max={100}
          step={5}
          value={volumePct}
          aria-label={t("traffic.setVolumeAria")}
          data-set-volume
          style={{
            background: `linear-gradient(to right, var(--color-accent) 0%, var(--color-accent) ${volumePct}%, var(--color-surface-hover) ${volumePct}%, var(--color-surface-hover) 100%)`,
          }}
          onChange={(e) => {
            const v = Number(e.target.value);
            setVolume(v);
            edit({ volume: v });
          }}
          onPointerUp={commitVolume}
          onKeyUp={commitVolume}
          onBlur={commitVolume}
        />
        <span className="tm-vol-val">{volumePct}%</span>
      </div>

      <div className="tm-set-block">
        <div className="tm-set-head">
          <div className="min-w-0">
            <div className="tm-set-title">
              <span className="flex items-center gap-1.5">
                <span>{t("traffic.setThresholdTitle")}</span>
                <HelpTip text={`${t("traffic.setThresholdHint")} ${t("traffic.setThresholdSub")}`} />
              </span>
              <span className="tm-enh">{t("traffic.ovEnh")}</span>
            </div>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={draft.thresholdEnabled}
            aria-label={t("traffic.setThresholdTitle")}
            data-set-toggle="thresholdEnabled"
            className={`tm-sw sm${draft.thresholdEnabled ? "" : " off"}`}
            disabled={saving}
            onClick={() => toggle("thresholdEnabled", !draft.thresholdEnabled)}
          />
        </div>
        {draft.thresholdEnabled && (
          <div className="tm-set-controls">
            <span className="tm-set-hint">{t("traffic.setThresholdOver")}</span>
            <input
              type="text"
              inputMode="decimal"
              className="input tm-mono tm-set-input"
              value={thresholdText}
              aria-label={t("traffic.setThresholdInputAria")}
              data-set-threshold
              onChange={(e) => {
                setThresholdText(e.target.value);
                setSaved(false);
                setError(null);
              }}
              onBlur={commitThreshold}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  e.currentTarget.blur();
                }
              }}
            />
            <select
              className="input tm-set-select"
              value={draft.thresholdUnit}
              aria-label={t("traffic.setUnitAria")}
              data-set-unit
              onChange={(e) => {
                const unit = e.target.value;
                edit({ thresholdUnit: unit });
                void commit({ ...draft, thresholdUnit: unit });
              }}
            >
              <option value="bits">{t("traffic.setUnitBits")}</option>
              <option value="bytes">{t("traffic.setUnitBytes")}</option>
              <option value="packets">{t("traffic.setUnitPackets")}</option>
            </select>
            <span className="tm-set-unit">{t("traffic.ovPerSecond")}</span>
            <select
              className="input tm-set-select tm-set-sound"
              value={draft.soundThreshold}
              aria-label={t("traffic.setSoundAria")}
              data-set-sound="threshold"
              onChange={(e) => {
                const soundThreshold = e.target.value;
                edit({ soundThreshold });
                void commit({ ...draft, soundThreshold });
              }}
            >
              <option value="gulp">{t("traffic.soundGulp")}</option>
              <option value="pop">{t("traffic.soundPop")}</option>
              <option value="swish">{t("traffic.soundSwish")}</option>
              <option value="none">{t("traffic.soundNone")}</option>
            </select>
          </div>
        )}
      </div>

      <div className="tm-set-block">
        <div className="tm-set-head">
          <div className="min-w-0">
            <div className="tm-set-title flex items-center gap-1.5">
              <span>{t("traffic.setFavoritesTitle")}</span>
              <HelpTip text={t("traffic.setFavoritesSub")} />
            </div>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={draft.favoritesEnabled}
            aria-label={t("traffic.setFavoritesTitle")}
            data-set-toggle="favoritesEnabled"
            className={`tm-sw sm${draft.favoritesEnabled ? "" : " off"}`}
            disabled={saving}
            onClick={() => toggle("favoritesEnabled", !draft.favoritesEnabled)}
          />
        </div>
        <div className="tm-set-controls">
          <span className="tm-set-summary">
            {t("traffic.setFavoritesSummary", {
              hosts: settings.favorites.hosts.length,
              services: settings.favorites.services.length,
              programs: settings.favorites.programs.length,
            })}
          </span>
          <select
            className="input tm-set-select tm-set-sound"
            value={draft.soundFavorites}
            aria-label={t("traffic.setSoundAria")}
            data-set-sound="favorites"
            onChange={(e) => {
              const soundFavorites = e.target.value;
              edit({ soundFavorites });
              void commit({ ...draft, soundFavorites });
            }}
          >
            <option value="gulp">{t("traffic.soundGulp")}</option>
            <option value="pop">{t("traffic.soundPop")}</option>
            <option value="swish">{t("traffic.soundSwish")}</option>
            <option value="none">{t("traffic.soundNone")}</option>
          </select>
        </div>
      </div>

      <div className="tm-set-block">
        <div className="tm-set-head">
          <div className="min-w-0">
            <div className="tm-set-title flex items-center gap-1.5">
              <span>{t("traffic.setBlacklistTitle")}</span>
              <HelpTip text={t("traffic.setBlacklistSub")} />
            </div>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={draft.blacklistEnabled}
            aria-label={t("traffic.setBlacklistTitle")}
            data-set-toggle="blacklistEnabled"
            className={`tm-sw sm${draft.blacklistEnabled ? "" : " off"}`}
            disabled={saving}
            onClick={() => toggle("blacklistEnabled", !draft.blacklistEnabled)}
          />
        </div>
        <div className="tm-set-controls">
          <span className="tm-set-summary">{blacklistSummary}</span>
          <select
            className="input tm-set-select tm-set-sound"
            value={draft.soundBlacklist}
            aria-label={t("traffic.setSoundAria")}
            data-set-sound="blacklist"
            onChange={(e) => {
              const soundBlacklist = e.target.value;
              edit({ soundBlacklist });
              void commit({ ...draft, soundBlacklist });
            }}
          >
            <option value="gulp">{t("traffic.soundGulp")}</option>
            <option value="pop">{t("traffic.soundPop")}</option>
            <option value="swish">{t("traffic.soundSwish")}</option>
            <option value="none">{t("traffic.soundNone")}</option>
          </select>
        </div>
      </div>

      <div className="tm-ch-title flex items-center gap-1.5">
        <span>{t("traffic.setChannelsTitle")}</span>
        <HelpTip text={t("traffic.setChannelFootnote")} />
        <span className="tm-enh">{t("traffic.ovEnh")}</span>
      </div>
      <div className="tm-ch-grid">
        <div
          className="tm-ch is-future"
          title={t("traffic.setChannelFutureHint")}
          data-channel-future="system"
        >
          <span>{t("traffic.setChannelSystem")}</span>
          <span className="tm-ch-future">
            <Lock className="h-3 w-3" />
            {t("traffic.setChannelPhase2")}
          </span>
        </div>
        <div
          className="tm-ch is-future"
          title={t("traffic.setChannelFutureHint")}
          data-channel-future="tray"
        >
          <span>{t("traffic.setChannelTray")}</span>
          <span className="tm-ch-future">
            <Lock className="h-3 w-3" />
            {t("traffic.setChannelPhase2")}
          </span>
        </div>
        <div
          className="tm-ch is-future"
          title={t("traffic.setChannelFutureHint")}
          data-channel-future="center"
        >
          <span>{t("traffic.setChannelCenter")}</span>
          <span className="tm-ch-future">
            <Lock className="h-3 w-3" />
            {t("traffic.setChannelPhase2")}
          </span>
        </div>
        <div className="tm-ch">
          <span>{t("traffic.setChannelSound")}</span>
          <button
            type="button"
            role="switch"
            aria-checked={draft.channelSound}
            aria-label={t("traffic.setChannelSound")}
            data-set-toggle="channelSound"
            className={`tm-sw sm${draft.channelSound ? "" : " off"}`}
            disabled={saving}
            onClick={() => toggle("channelSound", !draft.channelSound)}
          />
        </div>
      </div>

      <div className="tm-webhook-row">
        <Globe className="h-3.5 w-3.5 shrink-0" />
        <span className="tm-webhook-name">{t("traffic.setWebhookTitle")}</span>
        <HelpTip text={t("traffic.setWebhookDesc")} />
        <span className="badge tm-badge tm-badge-neutral tm-webhook-badge">
          {t("traffic.setChannelPhase2")}
        </span>
      </div>
    </div>
  );
}
