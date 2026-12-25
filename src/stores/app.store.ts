import { create } from "zustand";
import {
  bumpToolUse as apiBumpToolUse,
  getSettings,
  saveSettings,
  type AppSettings,
  type RuleConfig,
} from "@/bridge/tauri";

export type ThemeMode = "dark" | "light" | "system";
export type ElevationMode = "uac" | "elevated";
export type Locale = "zh-CN" | "en-US";

type PreferencePatch = Partial<
  Pick<
    AppSettings,
    "theme" | "locale" | "elevation" | "autostart" | "update_channel" | "sidebar_collapsed"
  >
>;

interface AppState {
  theme: ThemeMode;
  locale: Locale;
  elevation: ElevationMode;
  autostart: boolean;
  /** 侧栏是否收成大图标栏。 */
  sidebarCollapsed: boolean;
  /** 每个工具被打开过几次：网格「最近用过」用它排序。 */
  toolUse: Record<string, number>;
  /** Full persisted settings cache, including rules. Null until hydrated. */
  settings: AppSettings | null;
  loaded: boolean;
  /** Load persisted settings from the backend store into the local mirror. */
  hydrate: () => Promise<void>;
  /**
   * 强制从 store 再读一遍设置，忽略 `loaded`。
   *
   * 有的入口会绕过本 store 直接写设置（体检页就地启用一条规则），写完不刷新的话
   * 界面还拿着旧的规则表说「已停用」，用户会以为按钮没生效。
   */
  refresh: () => Promise<void>;
  /** Update one or more preferences locally and persist the merged settings. */
  patchPreference: (patch: PreferencePatch) => Promise<void>;
  /** Replace the rule list and persist the merged settings. */
  updateRules: (rules: RuleConfig[]) => Promise<void>;
  /** Replace the blocked This PC CLSID list and persist the merged settings. */
  updateBlockedNamespace: (blocked: string[]) => Promise<void>;
  /** 记一次「打开过这个工具」：本地先加一，写完盘用后端返回的表对齐。 */
  bumpToolUse: (view: string) => Promise<void>;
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
  sidebarCollapsed: false,
  toolUse: {},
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
        sidebarCollapsed: s.sidebar_collapsed ?? false,
        toolUse: s.tool_use ?? {},
        loaded: true,
      });
    } catch {
      // Backend store unavailable: keep built-in defaults and mark loaded so
      // the UI does not block on a second fetch.
      set({ loaded: true });
    }
  },

  refresh: async () => {
    try {
      const s = await getSettings();
      set({
        settings: s,
        theme: toTheme(s.theme),
        locale: toLocale(s.locale),
        elevation: toElevation(s.elevation),
        autostart: s.autostart,
        sidebarCollapsed: s.sidebar_collapsed ?? false,
        toolUse: s.tool_use ?? {},
        loaded: true,
      });
    } catch {
      // 读不到就保持现状：这是一次补充刷新，不该把界面打回默认值。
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
      ...(patch.sidebar_collapsed !== undefined
        ? { sidebarCollapsed: patch.sidebar_collapsed }
        : {}),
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

  bumpToolUse: async (view) => {
    // 先本地加一：网格排序要立刻跟着动，不能等一次往返。
    set((state) => ({
      toolUse: { ...state.toolUse, [view]: (state.toolUse[view] ?? 0) + 1 },
    }));
    try {
      const table = await apiBumpToolUse(view);
      set({ toolUse: table });
    } catch {
      // 写盘失败就保留本地计数：这一版排序仍然对，下次打开会再写一次。
    }
  },
}));
