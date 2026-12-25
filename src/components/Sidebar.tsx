import { NavLink } from "react-router-dom";
import {
  LayoutDashboard,
  Activity,
  Brush,
  ListChecks,
  MonitorSmartphone,
  Wrench,
  Settings,
  PanelLeftClose,
  PanelLeftOpen,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { dragRegionHandlers } from "@/lib/dragRegion";
import { useAppStore } from "@/stores/app.store";
import { useNarrowViewport } from "@/lib/useViewport";
import appIcon from "@/assets/app-icon.png";

const items = [
  { to: "/", icon: LayoutDashboard, key: "dashboard" },
  { to: "/health", icon: Activity, key: "health" },
  { to: "/cleanup", icon: Brush, key: "cleanup" },
  { to: "/rules", icon: ListChecks, key: "rules" },
  { to: "/monitor", icon: MonitorSmartphone, key: "monitor" },
  { to: "/tools", icon: Wrench, key: "tools" },
  { to: "/settings", icon: Settings, key: "settings" },
] as const;

export function Sidebar() {
  const { t } = useTranslation();
  const collapsed = useAppStore((s) => s.sidebarCollapsed);
  const patchPreference = useAppStore((s) => s.patchPreference);
  // 窄窗（<1120）自动收成图标轨：只改画法，不动用户设置，拉宽后按原设置恢复。
  const narrow = useNarrowViewport();
  const rail = collapsed || narrow;

  const toggle = () => {
    if (narrow) return;
    void patchPreference({ sidebar_collapsed: !collapsed });
  };

  const toggleLabel = narrow
    ? t("nav.railAuto")
    : t(collapsed ? "nav.expandSidebar" : "nav.collapseSidebar");

  return (
    <aside
      className={`side flex h-full shrink-0 flex-col pb-3 ${rail ? "side-rail px-0" : "w-[248px] px-3"}`}
      style={{ background: "var(--color-sidebar)" }}
      data-sidebar={rail ? "rail" : "full"}
      data-sidebar-auto={narrow ? "1" : "0"}
    >
      {/* 无边框窗口之后，这一块就是窗口的左上角：品牌位同时充当拖动区。
          展开态只放字标：22px 的 2x2 图形在这一排里读不清，带底板又和侧栏底色
          打架。折叠态反过来——只剩一列图标，字标放不下，"D" 又像个临时占位，
          所以这里交给产品图标本身。
          折叠态的图标必须收到 22px 并占满 56px 高：32px 的彩色块在这一列里比
          18px 的线条图标重一倍，且顶边贴窗口时中心不在标题栏中线上——看着就是
          "一块贴纸掉在图标列顶上"。分隔线由 CSS 画在 nav 上。 */}
      <div
        className={`brand flex select-none items-center ${rail ? "justify-center" : "h-14 px-2.5"}`}
        {...dragRegionHandlers()}
        data-titlebar-brand=""
      >
        {rail ? (
          <img
            src={appIcon}
            alt="Dockio"
            width={22}
            height={22}
            draggable={false}
            className="h-[22px] w-[22px]"
          />
        ) : (
          <div className="leading-tight">
            <div className="text-[17px] font-semibold tracking-tight text-primary">Dockio</div>
            <div className="mt-0.5 text-caption text-tertiary">{t("app.tagline")}</div>
          </div>
        )}
      </div>

      <nav className={`flex flex-col gap-0.5 ${rail ? "items-center" : ""}`}>
        {items.map(({ to, icon: Icon, key }) => {
          const label = t(`nav.${key}`);
          return (
            <NavLink
              key={to}
              to={to}
              end={to === "/"}
              aria-label={label}
              className={({ isActive }) =>
                `nav-item ${isActive ? "nav-item-active" : ""} ${rail ? "nav-item-rail" : ""}`
              }
            >
              <Icon className="h-[18px] w-[18px] shrink-0" strokeWidth={1.8} />
              {rail ? (
                <span className="nav-tip" role="tooltip">
                  {label}
                </span>
              ) : (
                <span className="truncate">{label}</span>
              )}
            </NavLink>
          );
        })}
      </nav>

      <div className="flex-1" />

      <div
        className={`side-foot flex flex-col gap-0.5 ${rail ? "items-center" : "border-t border-border pt-2"}`}
      >
        <button
          type="button"
          onClick={toggle}
          disabled={narrow}
          aria-label={toggleLabel}
          aria-expanded={!rail}
          data-sidebar-toggle={narrow ? "auto" : "manual"}
          className={`nav-item ${rail ? "nav-item-rail" : ""} w-full text-left disabled:cursor-default`}
        >
          {rail ? (
            <PanelLeftOpen className="h-[18px] w-[18px] shrink-0" strokeWidth={1.8} />
          ) : (
            <PanelLeftClose className="h-[18px] w-[18px] shrink-0" strokeWidth={1.8} />
          )}
          {rail ? (
            <span className="nav-tip" role="tooltip">
              {toggleLabel}
            </span>
          ) : (
            <span className="truncate">{toggleLabel}</span>
          )}
        </button>
      </div>
    </aside>
  );
}
