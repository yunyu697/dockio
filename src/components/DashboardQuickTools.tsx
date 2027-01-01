import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { useNavigate } from "react-router-dom";
import { useTranslation } from "react-i18next";
import {
  ArrowUpRight,
  Check,
  ChevronLeft,
  ChevronRight,
  Pin,
  PinOff,
  Plus,
  X,
  type LucideIcon,
} from "lucide-react";
import {
  QUICK_TOOL_LIMIT,
  TOOL_GROUPS,
  TOOLS,
  gridToolsInGroup,
  type ToolDetailView,
  type ToolEntry,
} from "@/lib/toolsCatalog";
import { useAppStore } from "@/stores/app.store";

/**
 * 仪表盘顶部常用工具条：左「最近使用」3 个，右「自定义」最多 3 个，整条只占一行。
 *
 * 两侧共用同一套工具胶囊；自定义上限按两侧对称定 3 个，1024 宽窗也能放进一行。
 * 所有菜单都自绘（portal 到 body、视口内夹取、Esc / 点外部关闭），不依赖原生菜单。
 */

interface QuickGroup {
  group: (typeof TOOL_GROUPS)[number];
  entries: ToolEntry[];
}

const QUICK_GROUPS: readonly QuickGroup[] = TOOL_GROUPS.map((group) => ({
  group,
  entries: gridToolsInGroup(group),
}));

/** 视图名 → 工具条目。先用全量目录垫底，再用网格目录覆盖：`systemInfo` 在常用栏里
 * 按网格卡片叫「硬件与系统概览」，与工具页入口同名。 */
const ENTRY_BY_VIEW = new Map<string, ToolEntry>();
for (const tool of TOOLS) ENTRY_BY_VIEW.set(tool.view, tool);
for (const { entries } of QUICK_GROUPS) {
  for (const entry of entries) ENTRY_BY_VIEW.set(entry.view, entry);
}

function entryFor(view: string): ToolEntry | undefined {
  return ENTRY_BY_VIEW.get(view);
}

function labelsFor(views: readonly string[]): ToolEntry[] {
  const seen = new Set<string>();
  const out: ToolEntry[] = [];
  for (const view of views) {
    if (seen.has(view)) continue;
    const entry = entryFor(view);
    if (!entry) continue;
    seen.add(view);
    out.push(entry);
    if (out.length >= QUICK_TOOL_LIMIT) break;
  }
  return out;
}

function menuPoint(event: ReactMouseEvent<HTMLElement>): { x: number; y: number } {
  if (event.clientX || event.clientY) return { x: event.clientX, y: event.clientY };
  const rect = event.currentTarget.getBoundingClientRect();
  return { x: rect.left + rect.width / 2, y: rect.bottom };
}

interface MenuItem {
  key: string;
  label: string;
  icon: LucideIcon;
  disabled?: boolean;
  onSelect: () => void;
}

interface QuickContextMenuProps {
  x: number;
  y: number;
  title: string;
  items: MenuItem[];
  target: string;
  onClose: () => void;
}

function QuickContextMenu({ x, y, title, items, target, onClose }: QuickContextMenuProps) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const left = Math.max(8, Math.min(x, window.innerWidth - rect.width - 8));
    const top = Math.max(8, Math.min(y, window.innerHeight - rect.height - 8));
    setPos({ left, top });
    const first = el.querySelector<HTMLButtonElement>("button:not(:disabled)");
    first?.focus({ preventScroll: true });
  }, [x, y]);

  useEffect(() => {
    const onDown = (event: MouseEvent) => {
      if (ref.current && !ref.current.contains(event.target as Node)) onClose();
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      onClose();
    };
    const onDismiss = () => onClose();
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("resize", onDismiss);
    window.addEventListener("blur", onDismiss);
    return () => {
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("resize", onDismiss);
      window.removeEventListener("blur", onDismiss);
    };
  }, [onClose]);

  const onKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const el = ref.current;
    if (!el) return;
    const buttons = Array.from(
      el.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"),
    );
    if (!buttons.length) return;
    const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (event.key === "ArrowDown") {
      event.preventDefault();
      buttons[(index + 1 + buttons.length) % buttons.length]?.focus();
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      buttons[(index - 1 + buttons.length) % buttons.length]?.focus();
    } else if (event.key === "Home") {
      event.preventDefault();
      buttons[0]?.focus();
    } else if (event.key === "End") {
      event.preventDefault();
      buttons[buttons.length - 1]?.focus();
    } else if (event.key === "Tab") {
      event.preventDefault();
    }
  };

  return createPortal(
    <div
      ref={ref}
      className="qt-menu"
      role="menu"
      data-quick-menu={target}
      style={{
        left: pos?.left ?? x,
        top: pos?.top ?? y,
        visibility: pos ? "visible" : "hidden",
      }}
      onKeyDown={onKeyDown}
      onContextMenu={(event) => event.preventDefault()}
    >
      <div className="qt-menu-head" title={title}>
        {title}
      </div>
      {items.map((item) => {
        const Icon = item.icon;
        return (
          <button
            key={item.key}
            type="button"
            role="menuitem"
            className="qt-menu-item"
            data-quick-action={item.key}
            disabled={item.disabled}
            title={item.label}
            onClick={() => {
              if (item.disabled) return;
              item.onSelect();
              onClose();
            }}
          >
            <Icon className="qt-menu-icon" strokeWidth={1.8} aria-hidden="true" />
            <span className="qt-menu-label">{item.label}</span>
          </button>
        );
      })}
    </div>,
    document.body,
  );
}

interface AnchorRect {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

interface QuickToolPickerProps {
  anchor: AnchorRect;
  anchorRef: RefObject<HTMLButtonElement | null>;
  pinnedViews: string[];
  onToggle: (view: ToolDetailView) => void;
  onClose: (restoreFocus?: boolean) => void;
}

function QuickToolPicker({
  anchor,
  anchorRef,
  pinnedViews,
  onToggle,
  onClose,
}: QuickToolPickerProps) {
  const { t } = useTranslation();
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const full = pinnedViews.length >= QUICK_TOOL_LIMIT;

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    let left = anchor.right - rect.width;
    left = Math.max(8, Math.min(left, vw - rect.width - 8));
    let top = anchor.bottom + 6;
    if (top + rect.height > vh - 8) {
      top = Math.max(8, anchor.top - 6 - rect.height);
    }
    setPos({ left, top });
    const first = el.querySelector<HTMLButtonElement>("button:not(:disabled)");
    (first ?? el).focus({ preventScroll: true });
  }, [anchor]);

  useEffect(() => {
    const onDown = (event: MouseEvent) => {
      const target = event.target as Node;
      if (ref.current?.contains(target)) return;
      // 加号按钮自己负责开关，不能被 outside 先关再用 click 打开。
      if (anchorRef.current?.contains(target)) return;
      onClose(false);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      onClose(true);
    };
    const onResize = () => onClose(false);
    // 选择器自己的分组列表可滚动；滚动发生在面板内部时不能把面板关掉。
    const onScroll = (event: Event) => {
      const target = event.target;
      if (target instanceof Node && ref.current?.contains(target)) return;
      onClose(false);
    };
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("resize", onResize);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("resize", onResize);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [anchorRef, onClose]);

  const onKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const el = ref.current;
    if (!el) return;
    if (event.key === "Tab") {
      event.preventDefault();
      return;
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const buttons = Array.from(el.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"));
    if (!buttons.length) return;
    const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
    event.preventDefault();
    const step = event.key === "ArrowDown" ? 1 : -1;
    buttons[(index + step + buttons.length) % buttons.length]?.focus();
  };

  return createPortal(
    <div
      ref={ref}
      className="qt-picker"
      role="menu"
      tabIndex={-1}
      aria-label={t("dashboard.quick.pickerTitle")}
      data-quick-picker
      style={{
        left: pos?.left ?? anchor.right,
        top: pos?.top ?? anchor.bottom + 6,
        visibility: pos ? "visible" : "hidden",
      }}
      onKeyDown={onKeyDown}
      onContextMenu={(event) => event.preventDefault()}
    >
      <div className="qt-picker-head">
        <span className="qt-picker-title">{t("dashboard.quick.pickerTitle")}</span>
        <span className="qt-picker-count">
          {t("dashboard.quick.pickerCount", {
            used: pinnedViews.length,
            total: QUICK_TOOL_LIMIT,
          })}
        </span>
      </div>
      <div className="qt-picker-body">
        {QUICK_GROUPS.map(({ group, entries }) => (
          <div key={group} className="qt-picker-group">
            <div className="qt-picker-group-title">{t(`tools.group.${group}`)}</div>
            {entries.map((entry) => {
              const Icon = entry.icon;
              const selected = pinnedViews.includes(entry.view);
              const disabled = !selected && full;
              const label = t(`tools.${entry.key}`);
              return (
                <button
                  key={entry.view}
                  type="button"
                  role="menuitemcheckbox"
                  aria-checked={selected}
                  className="qt-picker-item"
                  disabled={disabled}
                  title={label}
                  data-quick-pick={entry.view}
                  onClick={() => onToggle(entry.view)}
                >
                  <Icon className="qt-picker-icon" strokeWidth={1.8} aria-hidden="true" />
                  <span className="qt-picker-label">{label}</span>
                  <span className="qt-picker-check" aria-hidden="true">
                    {selected ? <Check size={14} strokeWidth={2.2} /> : null}
                  </span>
                </button>
              );
            })}
          </div>
        ))}
      </div>
      {full ? (
        <div className="qt-picker-note">
          {t("dashboard.quick.pickerFull", { total: QUICK_TOOL_LIMIT })}
        </div>
      ) : null}
    </div>,
    document.body,
  );
}

export function DashboardQuickTools() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const toolRecent = useAppStore((state) => state.toolRecent);
  const quickTools = useAppStore((state) => state.quickTools);
  const setQuickTools = useAppStore((state) => state.setQuickTools);
  const forgetRecentTool = useAppStore((state) => state.forgetRecentTool);

  const recentEntries = useMemo(() => labelsFor(toolRecent), [toolRecent]);
  const pinnedEntries = useMemo(() => labelsFor(quickTools), [quickTools]);
  const pinnedViews = useMemo(() => pinnedEntries.map((entry) => entry.view), [pinnedEntries]);

  const addButtonRef = useRef<HTMLButtonElement>(null);
  const [menu, setMenu] = useState<{
    view: ToolDetailView;
    section: "recent" | "pinned";
    x: number;
    y: number;
  } | null>(null);
  const [pickerAnchor, setPickerAnchor] = useState<AnchorRect | null>(null);

  const closeMenu = useCallback(() => setMenu(null), []);
  const closePicker = useCallback((restoreFocus = false) => {
    setPickerAnchor(null);
    if (restoreFocus) addButtonRef.current?.focus({ preventScroll: true });
  }, []);

  const openTool = useCallback(
    (view: ToolDetailView) => {
      navigate("/tools", { state: { view } });
    },
    [navigate],
  );

  const togglePinned = useCallback(
    (view: ToolDetailView) => {
      if (pinnedViews.includes(view)) {
        void setQuickTools(pinnedViews.filter((item) => item !== view));
        return;
      }
      if (pinnedViews.length >= QUICK_TOOL_LIMIT) return;
      void setQuickTools([...pinnedViews, view]);
    },
    [pinnedViews, setQuickTools],
  );

  const movePinned = useCallback(
    (view: ToolDetailView, delta: number) => {
      const index = pinnedViews.indexOf(view);
      const target = index + delta;
      if (index < 0 || target < 0 || target >= pinnedViews.length) return;
      const next = [...pinnedViews];
      [next[index], next[target]] = [next[target], next[index]];
      void setQuickTools(next);
    },
    [pinnedViews, setQuickTools],
  );

  const menuTitle = useMemo(() => {
    if (!menu) return "";
    const entry = entryFor(menu.view);
    return entry ? t(`tools.${entry.key}`) : "";
  }, [menu, t]);

  const menuItems = useMemo<MenuItem[]>(() => {
    if (!menu) return [];
    const entry = entryFor(menu.view);
    if (!entry) return [];
    const items: MenuItem[] = [
      {
        key: "open",
        label: t("dashboard.quick.open"),
        icon: ArrowUpRight,
        onSelect: () => openTool(entry.view),
      },
    ];
    if (menu.section === "recent") {
      const isPinned = pinnedViews.includes(entry.view);
      const full = pinnedViews.length >= QUICK_TOOL_LIMIT;
      if (isPinned) {
        items.push({
          key: "pin",
          label: t("dashboard.quick.unpin"),
          icon: PinOff,
          onSelect: () => void setQuickTools(pinnedViews.filter((view) => view !== entry.view)),
        });
      } else {
        items.push({
          key: "pin",
          label: full ? t("dashboard.quick.pinFull") : t("dashboard.quick.pin"),
          icon: Pin,
          disabled: full,
          onSelect: () => void setQuickTools([...pinnedViews, entry.view]),
        });
      }
      items.push({
        key: "remove-recent",
        label: t("dashboard.quick.removeRecent"),
        icon: X,
        onSelect: () => void forgetRecentTool(entry.view),
      });
    } else {
      const index = pinnedViews.indexOf(entry.view);
      items.push(
        {
          key: "move-left",
          label: t("dashboard.quick.moveLeft"),
          icon: ChevronLeft,
          disabled: index <= 0,
          onSelect: () => movePinned(entry.view, -1),
        },
        {
          key: "move-right",
          label: t("dashboard.quick.moveRight"),
          icon: ChevronRight,
          disabled: index < 0 || index >= pinnedViews.length - 1,
          onSelect: () => movePinned(entry.view, 1),
        },
        {
          key: "unpin",
          label: t("dashboard.quick.unpin"),
          icon: PinOff,
          onSelect: () => void setQuickTools(pinnedViews.filter((view) => view !== entry.view)),
        },
      );
    }
    return items;
  }, [
    menu,
    pinnedViews,
    t,
    openTool,
    setQuickTools,
    forgetRecentTool,
    movePinned,
  ]);

  const openMenu = (
    event: ReactMouseEvent<HTMLElement>,
    view: ToolDetailView,
    section: "recent" | "pinned",
  ) => {
    event.preventDefault();
    event.stopPropagation();
    const { x, y } = menuPoint(event);
    setPickerAnchor(null);
    setMenu({ view, section, x, y });
  };

  const togglePicker = () => {
    if (pickerAnchor) {
      setPickerAnchor(null);
      return;
    }
    const rect = addButtonRef.current?.getBoundingClientRect();
    if (!rect) return;
    setMenu(null);
    setPickerAnchor({
      left: rect.left,
      right: rect.right,
      top: rect.top,
      bottom: rect.bottom,
    });
  };

  const renderTool = (entry: ToolEntry, section: "recent" | "pinned") => {
    const Icon = entry.icon;
    const label = t(`tools.${entry.key}`);
    const menuOpen = menu?.view === entry.view && menu.section === section;
    return (
      <button
        key={`${section}:${entry.view}`}
        type="button"
        className="qt-tool"
        data-quick-view={entry.view}
        data-quick-section={section}
        data-menu-open={menuOpen ? "true" : undefined}
        aria-haspopup="menu"
        title={label}
        onClick={() => openTool(entry.view)}
        onContextMenu={(event) => openMenu(event, entry.view, section)}
      >
        <Icon className="qt-tool-icon" strokeWidth={1.9} aria-hidden="true" />
        <span className="qt-tool-label">{label}</span>
      </button>
    );
  };

  return (
    <>
      <section
        className="card quick-tools mb-4"
        aria-label={t("dashboard.quick.title")}
        data-dashboard-quick-tools
      >
        <div className="qt-group qt-group-recent">
          <span className="qt-label" title={t("dashboard.quick.recent")}>
            {t("dashboard.quick.recent")}
          </span>
          <div className="qt-list">
            {recentEntries.length ? (
              recentEntries.map((entry) => renderTool(entry, "recent"))
            ) : (
              <span className="qt-empty" title={t("dashboard.quick.emptyRecent")}>
                {t("dashboard.quick.emptyRecent")}
              </span>
            )}
          </div>
        </div>
        <span className="qt-divider" aria-hidden="true" />
        <div className="qt-group qt-group-pinned">
          <span className="qt-label" title={t("dashboard.quick.pinned")}>
            {t("dashboard.quick.pinned")}
          </span>
          <div className="qt-list qt-list-pinned">
            {pinnedEntries.map((entry) => renderTool(entry, "pinned"))}
            <button
              ref={addButtonRef}
              type="button"
              className="qt-tool qt-tool-add"
              aria-label={t("dashboard.quick.add")}
              aria-haspopup="menu"
              aria-expanded={pickerAnchor ? true : false}
              title={t("dashboard.quick.add")}
              data-quick-add
              onClick={togglePicker}
            >
              <Plus className="qt-tool-icon" strokeWidth={2} aria-hidden="true" />
            </button>
          </div>
        </div>
      </section>
      {menu ? (
        <QuickContextMenu
          x={menu.x}
          y={menu.y}
          title={menuTitle}
          items={menuItems}
          target={`${menu.section}:${menu.view}`}
          onClose={closeMenu}
        />
      ) : null}
      {pickerAnchor ? (
        <QuickToolPicker
          anchor={pickerAnchor}
          anchorRef={addButtonRef}
          pinnedViews={pinnedViews}
          onToggle={togglePinned}
          onClose={closePicker}
        />
      ) : null}
    </>
  );
}
