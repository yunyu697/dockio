import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { PageHeader } from "@/components/PageHeader";
import { Switch } from "@/components/Switch";
import { useAppStore, type ElevationMode, type Locale } from "@/stores/app.store";
import {
  getAutostart,
  getInstallScope,
  relaunchElevated,
  setAutostart,
  type InstallScope,
} from "@/bridge/tauri";
import i18n from "@/i18n";

export function Settings() {
  const { t } = useTranslation();
  const { theme, locale, elevation, patchPreference } = useAppStore();
  const [scope, setScope] = useState<InstallScope | null>(null);
  // The persisted flag is a mirror; the OS entry is the source of truth.
  const [autostartOn, setAutostartOn] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [restartPrompt, setRestartPrompt] = useState(false);

  useEffect(() => {
    void getInstallScope()
      .then(setScope)
      .catch(() => undefined);
    void getAutostart()
      .then((s) => setAutostartOn(s.enabled))
      .catch(() => setAutostartOn(false));
  }, []);

  const switchLocale = (l: Locale) => {
    void patchPreference({ locale: l });
    i18n.changeLanguage(l);
  };

  const toggleAutostart = async (next: boolean) => {
    setBusy(true);
    setError(null);
    try {
      await setAutostart(next);
      setAutostartOn(next);
      await patchPreference({ autostart: next });
    } catch (e) {
      setError(t("settings.autostartFailed", { error: String(e) }));
      // Re-read the real state so the switch never claims a change that failed.
      try {
        const actual = await getAutostart();
        setAutostartOn(actual.enabled);
      } catch {
        setAutostartOn(false);
      }
    } finally {
      setBusy(false);
    }
  };

  const chooseElevation = async (mode: ElevationMode) => {
    if (mode === elevation) return;
    await patchPreference({ elevation: mode });
    setError(null);
    setRestartPrompt(true);
  };

  const applyElevation = async () => {
    setBusy(true);
    try {
      // On success the process exits here; a dismissed UAC prompt returns and
      // leaves this instance running with its old privileges.
      const result = await relaunchElevated();
      if (!result.elevated) {
        setError(t("settings.elevationDeclined"));
        setRestartPrompt(false);
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div>
      <PageHeader title={t("settings.title")} />

      <div className="max-w-2xl space-y-4">
        <div className="card">
          <div className="mb-3 text-headline text-primary">{t("settings.appearance")}</div>
          <div className="flex gap-2">
            {(["dark", "light", "system"] as const).map((m) => (
              <button
                key={m}
                onClick={() => void patchPreference({ theme: m })}
                className={`btn ${theme === m ? "btn-accent" : "btn-secondary"}`}
              >
                {t(`settings.theme${m[0].toUpperCase()}${m.slice(1)}`)}
              </button>
            ))}
          </div>
        </div>

        <div className="card">
          <div className="mb-3 text-headline text-primary">{t("settings.language")}</div>
          <div className="flex gap-2">
            <button
              onClick={() => switchLocale("zh-CN")}
              className={`btn ${locale === "zh-CN" ? "btn-accent" : "btn-secondary"}`}
            >
              简体中文
            </button>
            <button
              onClick={() => switchLocale("en-US")}
              className={`btn ${locale === "en-US" ? "btn-accent" : "btn-secondary"}`}
            >
              English
            </button>
          </div>
        </div>

        <div className="card">
          <div className="mb-3 text-headline text-primary">{t("settings.elevation")}</div>
          {scope && (
            <div className="mb-3">
              <div className="text-footnote text-secondary">{t("settings.scope")}</div>
              <div className="text-body text-primary">
                {scope.machine_wide ? t("settings.scopeMachine") : t("settings.scopeUser")}
              </div>
              <div className="mt-1 text-footnote text-secondary">
                {scope.machine_wide ? t("settings.scopeHintMachine") : t("settings.scopeHintUser")}
              </div>
            </div>
          )}
          <div className="space-y-2.5 text-body text-primary">
            <label className="flex cursor-pointer items-center gap-2.5">
              <input
                type="radio"
                name="elevation"
                checked={elevation === "uac"}
                onChange={() => void chooseElevation("uac")}
                disabled={busy}
                className="h-4 w-4 accent-accent"
              />
              {t("settings.elevationDefault")}
            </label>
            <label className="flex cursor-pointer items-center gap-2.5">
              <input
                type="radio"
                name="elevation"
                checked={elevation === "elevated"}
                onChange={() => void chooseElevation("elevated")}
                disabled={busy}
                className="h-4 w-4 accent-accent"
              />
              {t("settings.elevationElevated")}
            </label>
          </div>
          {restartPrompt && (
            <div className="mt-3 flex flex-wrap items-center gap-2 rounded-md bg-surface-hover px-3 py-2.5">
              <span className="text-footnote text-secondary">{t("settings.elevationRestart")}</span>
              <button className="btn-accent btn-sm" onClick={() => void applyElevation()} disabled={busy}>
                {t("settings.elevationRestartNow")}
              </button>
              <button
                className="btn-ghost btn-sm"
                onClick={() => setRestartPrompt(false)}
                disabled={busy}
              >
                {t("settings.elevationLater")}
              </button>
            </div>
          )}
        </div>

        <div className="card">
          <div className="flex items-center justify-between">
            <div>
              <div className="text-body text-primary">{t("settings.autostart")}</div>
              <div className="mt-1 text-footnote text-tertiary">{t("settings.autostartHint")}</div>
            </div>
            <Switch
              checked={autostartOn ?? false}
              onChange={(v) => void toggleAutostart(v)}
              disabled={busy || autostartOn === null}
              label={t("settings.autostart")}
            />
          </div>
        </div>

        {error && <div className="text-footnote text-danger">{error}</div>}
      </div>
    </div>
  );
}