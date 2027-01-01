import { create } from "zustand";
import {
  bumpToolUse as apiBumpToolUse,
  forgetRecentTool as apiForgetRecentTool,
  getSettings,
  saveSettings,
  setQuickTools as apiSetQuickTools,
  type AppSettings,
  type RuleConfig,
} from "@/bridge/tauri";
import { QUICK_TOOL_LIMIT, TOOL_RECENT_LIMIT } from "@/lib/toolsCatalog";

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
  /** 最近打开过的工具视图，按最近使用倒序；仪表盘顶部「最近使用」读它。 */
  toolRecent: string[];
  /** 仪表盘右侧自定义固定工具，按用户排列顺序。 */
  quickTools: string[];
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
  /** 保存仪表盘右侧自定义固定工具；写盘失败回滚本地顺序。 */
  setQuickTools: (views: string[]) => Promise<void>;
  /** 从仪表盘「最近使用」里移除一个工具；写盘失败回滚。 */
  forgetRecentTool: (view: string) => Promise<void>;
}

function normalizeQuickTools(views: string[]): string[] {
  const out: string[] = [];
  for (const raw of views) {
    const view = raw.trim();
    if (!view || out.includes(view)) continue;
    out.push(view);
    if (out.length >= QUICK_TOOL_LIMIT) break;
  }
  return out;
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
  toolRecent: [],
  quickTools: [],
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
        toolRecent: s.tool_recent ?? [],
        quickTools: s.quick_tools ?? [],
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
        toolRecent: s.tool_recent ?? [],
        quickTools: s.quick_tools ?? [],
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
    // 先本地加一、同时把最近顺序前移：网格排序与仪表盘都立刻跟着动，
    // 并同步 settings 镜像，避免随后改主题等整表保存把新数据覆盖回旧值。
    const prev = get();
    const nextUse = { ...prev.toolUse, [view]: (prev.toolUse[view] ?? 0) + 1 };
    const nextRecent = [view, ...prev.toolRecent.filter((item) => item !== view)].slice(
      0,
      TOOL_RECENT_LIMIT,
    );
    set({
      toolUse: nextUse,
      toolRecent: nextRecent,
      settings: prev.settings
        ? { ...prev.settings, tool_use: nextUse, tool_recent: nextRecent }
        : prev.settings,
    });
    try {
      const table = await apiBumpToolUse(view);
      set((state) => ({
        toolUse: table,
        settings: state.settings ? { ...state.settings, tool_use: table } : state.settings,
      }));
    } catch {
      // 写盘失败就保留本地计数与最近顺序：这一版排序仍然对，下次打开会再写一次。
    }
  },

  setQuickTools: async (views) => {
    const before = get().quickTools;
    const next = normalizeQuickTools(views);
    const current = get().settings;
    set({
      quickTools: next,
      settings: current ? { ...current, quick_tools: next } : current,
    });
    try {
      const saved = await apiSetQuickTools(next);
      set((state) => ({
        quickTools: saved,
        settings: state.settings ? { ...state.settings, quick_tools: saved } : state.settings,
      }));
    } catch {
      set((state) => ({
        quickTools: before,
        settings: state.settings ? { ...state.settings, quick_tools: before } : state.settings,
      }));
    }
  },

  forgetRecentTool: async (view) => {
    const before = get().toolRecent;
    const next = before.filter((item) => item !== view);
    const current = get().settings;
    set({
      toolRecent: next,
      settings: current ? { ...current, tool_recent: next } : current,
    });
    try {
      const saved = await apiForgetRecentTool(view);
      set((state) => ({
        toolRecent: saved,
        settings: state.settings ? { ...state.settings, tool_recent: saved } : state.settings,
      }));
    } catch {
      set((state) => ({
        toolRecent: before,
        settings: state.settings ? { ...state.settings, tool_recent: before } : state.settings,
      }));
    }
  },
}));
