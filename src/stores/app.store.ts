import { create } from "zustand";
import {
  getSettings,
  saveSettings,
  type AppSettings,
  type RuleConfig,
} from "@/bridge/tauri";

export type ThemeMode = "dark" | "light" | "system";
export type ElevationMode = "uac" | "elevated";
export type Locale = "zh-CN" | "en-US";

type PreferencePatch = Partial<
  Pick<AppSettings, "theme" | "locale" | "elevation" | "autostart" | "update_channel">
>;

interface AppState {
  theme: ThemeMode;
  locale: Locale;
  elevation: ElevationMode;
  autostart: boolean;
  /** Full persisted settings cache, including rules. Null until hydrated. */
  settings: AppSettings | null;
  loaded: boolean;
  /** Load persisted settings from the backend store into the local mirror. */
  hydrate: () => Promise<void>;
  /** Update one or more preferences locally and persist the merged settings. */
  patchPreference: (patch: PreferencePatch) => Promise<void>;
  /** Replace the rule list and persist the merged settings. */
  updateRules: (rules: RuleConfig[]) => Promise<void>;
  /** Replace the blocked This PC CLSID list and persist the merged settings. */
  updateBlockedNamespace: (blocked: string[]) => Promise<void>;
}

function toTheme(v: string): ThemeMode {
  return v === "light" || v === "system" ? v : "dark";
}

function toLocale(v: string): Locale {
  return v === "en-US" ? "en-US" : "zh-CN";
}

function toElevation(v: string): ElevationMode {
  return v === "elevated" ? "elevated" : "uac";
}

export const useAppStore = create<AppState>((set, get) => ({
  theme: "dark",
  locale: "zh-CN",
  elevation: "uac",
  autostart: false,
  settings: null,
  loaded: false,

  hydrate: async () => {
    if (get().loaded) return;
    try {
      const s = await getSettings();
      set({
        settings: s,
        theme: toTheme(s.theme),
        locale: toLocale(s.locale),
        elevation: toElevation(s.elevation),
        autostart: s.autostart,
        loaded: true,
      });
    } catch {
      // Backend store unavailable: keep built-in defaults and mark loaded so
      // the UI does not block on a second fetch.
      set({ loaded: true });
    }
  },

  patchPreference: async (patch) => {
    // Narrow the free-form settings fields back to the UI union types before
    // updating the local mirror.
    set({
      ...(patch.theme !== undefined ? { theme: toTheme(patch.theme) } : {}),
      ...(patch.locale !== undefined ? { locale: toLocale(patch.locale) } : {}),
      ...(patch.elevation !== undefined
        ? { elevation: toElevation(patch.elevation) }
        : {}),
      ...(patch.autostart !== undefined ? { autostart: patch.autostart } : {}),
    });
    const current = get().settings;
    if (!current) return;
    const merged: AppSettings = {
      ...current,
      ...patch,
      ...(patch.elevation !== undefined ? { elevation_chosen: true } : {}),
    };
    set({ settings: merged });
    try {
      await saveSettings(merged);
    } catch {
      // Keep the local mirror even if persistence fails; the next save retries.
    }
  },

  updateRules: async (rules) => {
    const current = get().settings;
    if (!current) return;
    const merged: AppSettings = { ...current, rules };
    set({ settings: merged });
    try {
      await saveSettings(merged);
    } catch {
      // Keep local mirror; retry on the next change.
    }
  },

  updateBlockedNamespace: async (blocked) => {
    const current = get().settings;
    if (!current) return;
    const merged: AppSettings = { ...current, blocked_namespace: blocked };
    set({ settings: merged });
    try {
      await saveSettings(merged);
    } catch {
      // Keep local mirror; retry on the next change.
    }
  },
}));
