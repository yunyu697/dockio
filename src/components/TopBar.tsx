import { useEffect, useMemo, useRef, useState } from "react";
import { Bell, Laptop, Moon, Search, Sun } from "lucide-react";
import { useNavigate } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { useAppStore } from "@/stores/app.store";
import { useEventsStore } from "@/stores/events.store";
import { TOOLS, type ToolDetailView } from "@/lib/toolsCatalog";
import { formatBytes } from "@/bridge/tauri";
import dockioIcon from "@/assets/dockio-icon.svg";

interface PageEntry {
  path: string;
  labelKey: string;
}

const PAGES: PageEntry[] = [
  { path: "/", labelKey: "nav.dashboard" },
  { path: "/cleanup", labelKey: "nav.cleanup" },
  { path: "/rules", labelKey: "nav.rules" },
  { path: "/monitor", labelKey: "nav.monitor" },
  { path: "/tools", labelKey: "nav.tools" },
  { path: "/settings", labelKey: "nav.settings" },
];

type Hit =
  | { kind: "page"; id: string; label: string; path: string }
  | { kind: "tool"; id: string; label: string; view: ToolDetailView };

export function TopBar() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const { theme, patchPreference } = useAppStore();
  const events = useEventsStore((s) => s.events);

  const [query, setQuery] = useState("");
  const [searchOpen, setSearchOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [bellOpen, setBellOpen] = useState(false);
  const searchRef = useRef<HTMLDivElement>(null);
  const bellRef = useRef<HTMLDivElement>(null);

  const cycleTheme = () => {
    const next = theme === "dark" ? "light" : theme === "light" ? "system" : "dark";
    void patchPreference({ theme: next });
  };

  const ThemeIcon = theme === "dark" ? Moon : theme === "light" ? Sun : Laptop;

  const hits = useMemo<Hit[]>(() => {
    const q = query.trim().toLowerCase();
    const pages: Hit[] = PAGES.map((p) => ({
      kind: "page",
      id: `page:${p.path}`,
      label: t(p.labelKey),
      path: p.path,
    }));
    const tools: Hit[] = TOOLS.map((tool) => ({
      kind: "tool",
      id: `tool:${tool.key}`,
      label: t(`tools.${tool.key}`),
      view: tool.view,
    }));
    const all = [...pages, ...tools];
    if (!q) return all;
    // Match the localized label and the stable key, so "clip" finds 剪贴板.
    return all.filter(
      (hit) =>
        hit.label.toLowerCase().includes(q) ||
        hit.id.slice(hit.id.indexOf(":") + 1).toLowerCase().includes(q),
    );
  }, [query, t]);

  useEffect(() => {
    setActive(0);
  }, [query]);

  // Close both popovers on an outside click or Escape.
  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      if (searchRef.current && !searchRef.current.contains(e.target as Node)) {
        setSearchOpen(false);
      }
      if (bellRef.current && !bellRef.current.contains(e.target as Node)) {
        setBellOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setSearchOpen(false);
        setBellOpen(false);
      }
      // Ctrl/Cmd+K focuses search, the convention for command palettes.
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setSearchOpen(true);
        searchRef.current?.querySelector("input")?.focus();
      }
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, []);

  const openHit = (hit: Hit) => {
    setSearchOpen(false);
    setQuery("");
    if (hit.kind === "page") {
      navigate(hit.path);
    } else {
      navigate("/tools", { state: { view: hit.view } });
    }
  };

  const onSearchKey = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActive((i) => Math.min(i + 1, hits.length - 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive((i) => Math.max(i - 1, 0));
    } else if (e.key === "Enter" && hits[active]) {
      openHit(hits[active]);
    }
  };

  return (
    <header className="relative z-30 flex h-14 items-center gap-2 border-b border-border px-6">
      <div className="flex flex-1" />
      <div ref={searchRef} className="relative w-72">
          <div className="search-pill">
            <Search className="h-4 w-4 shrink-0 text-tertiary" />
            <input
              className="w-full bg-transparent text-body text-primary outline-none placeholder:text-tertiary"
              placeholder={t("common.search")}
              value={query}
              onChange={(e) => {
                setQuery(e.target.value);
                setSearchOpen(true);
              }}
              onFocus={() => setSearchOpen(true)}
              onKeyDown={onSearchKey}
              aria-label={t("common.search")}
              aria-expanded={searchOpen}
              role="combobox"
              aria-controls="dockio-search-results"
            />
            <kbd className="shrink-0 text-caption text-tertiary">Ctrl K</kbd>
          </div>

          {searchOpen && (
            <div
              id="dockio-search-results"
              role="listbox"
              className="absolute left-0 right-0 top-[calc(100%+6px)] max-h-80 overflow-y-auto rounded-lg border border-border bg-surface-raised p-1.5 shadow-lg"
            >
              {hits.length === 0 ? (
                <div className="px-3 py-4 text-center text-footnote text-tertiary">
                  {t("common.searchEmpty")}
                </div>
              ) : (
                hits.slice(0, 12).map((hit, index) => (
                  <button
                    key={hit.id}
                    role="option"
                    aria-selected={index === active}
                    onMouseEnter={() => setActive(index)}
                    onClick={() => openHit(hit)}
                    className={`flex w-full items-center justify-between gap-3 rounded-md px-3 py-2 text-left text-body ${
                      index === active ? "bg-surface-hover text-primary" : "text-secondary"
                    }`}
                  >
                    <span className="truncate">{hit.label}</span>
                    <span className="shrink-0 text-caption text-tertiary">
                      {hit.kind === "page" ? t("common.searchPage") : t("common.searchTool")}
                    </span>
                  </button>
                ))
              )}
            </div>
          )}
        </div>

      <button
        className="flex h-9 w-9 items-center justify-center rounded-pill text-secondary transition-colors hover:bg-surface-hover hover:text-primary"
        onClick={cycleTheme}
        title={t("settings.theme")}
        aria-label={t("settings.theme")}
      >
        <ThemeIcon className="h-[18px] w-[18px]" />
      </button>

      <div ref={bellRef} className="relative">
        <button
          className="flex h-9 w-9 items-center justify-center rounded-pill text-secondary transition-colors hover:bg-surface-hover hover:text-primary"
          title={t("common.notifications")}
          aria-label={t("common.notifications")}
          aria-expanded={bellOpen}
          onClick={() => setBellOpen((open) => !open)}
        >
          <Bell className="h-[18px] w-[18px]" />
          {events.length > 0 && (
            <span className="absolute right-1.5 top-1.5 h-1.5 w-1.5 rounded-full bg-accent" />
          )}
        </button>
        {bellOpen && (
          <div className="absolute right-0 top-[calc(100%+8px)] w-80 rounded-lg border border-border bg-surface-raised p-2 shadow-lg">
            <div className="px-2 pb-2 text-footnote font-medium text-secondary">
              {t("common.notifications")}
            </div>
            {events.length === 0 ? (
              <div className="px-2 py-4 text-center text-footnote text-tertiary">
                {t("common.notifEmpty")}
              </div>
            ) : (
              <div className="max-h-72 overflow-y-auto">
                {events.slice(0, 6).map((event) => (
                  <div key={`${event.rule_id}-${event.fired_at}`} className="rounded-md px-2 py-2 row-hover">
                    <div className="flex items-center justify-between gap-2">
                      <span className="truncate text-footnote text-primary">{event.target}</span>
                      <span className="shrink-0 text-caption text-tertiary">
                        {new Date(event.fired_at).toLocaleTimeString()}
                      </span>
                    </div>
                    <div className="mt-0.5 truncate text-caption text-tertiary">
                      {formatBytes(event.metric_bytes)} ·{" "}
                      {event.executed ? t("dashboard.firedAuto") : t("dashboard.firedNotify")}
                    </div>
                  </div>
                ))}
              </div>
            )}
            <button
              className="mt-1 w-full rounded-md px-2 py-1.5 text-left text-footnote text-accent row-hover"
              onClick={() => {
                setBellOpen(false);
                navigate("/");
              }}
            >
              {t("common.notifMore")}
            </button>
          </div>
        )}
      </div>

      <button
        type="button"
        onClick={() => navigate("/settings")}
        title={t("nav.settings")}
        aria-label={t("nav.settings")}
        className="relative ml-1 flex h-8 w-8 items-center justify-center rounded-[9px] border border-border-strong bg-surface-raised"
      >
        <img src={dockioIcon} alt="" width={22} height={22} draggable={false} />
        <span className="absolute -bottom-0.5 -right-0.5 h-2.5 w-2.5 rounded-full border-2 border-bg bg-success" />
      </button>
    </header>
  );
}