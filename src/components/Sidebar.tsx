import { NavLink } from "react-router-dom";
import {
  LayoutDashboard,
  Brush,
  ListChecks,
  MonitorSmartphone,
  Wrench,
  Settings,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { dragRegionHandlers } from "@/lib/dragRegion";

const items = [
  { to: "/", icon: LayoutDashboard, key: "dashboard" },
  { to: "/cleanup", icon: Brush, key: "cleanup" },
  { to: "/rules", icon: ListChecks, key: "rules" },
  { to: "/monitor", icon: MonitorSmartphone, key: "monitor" },
  { to: "/tools", icon: Wrench, key: "tools" },
  { to: "/settings", icon: Settings, key: "settings" },
] as const;

export function Sidebar() {
  const { t } = useTranslation();

  return (
    <aside
      className="flex h-full w-[248px] shrink-0 flex-col border-r border-border px-3 pb-3"
      style={{ background: "var(--color-sidebar)" }}
    >
      {/* 无边框窗口之后，这一块就是窗口的左上角：品牌位同时充当拖动区。
          这里只放字标、不放图形：22px 的图形在这一排里读不清，带底板又和侧栏
          底色打架，而且 2x2 网格和下面「仪表盘」的导航图标是同一个轮廓。 */}
      <div
        className="mb-5 flex h-14 select-none items-center px-2.5"
        {...dragRegionHandlers()}
        data-titlebar-brand=""
      >
        <div className="leading-tight">
          <div className="text-[17px] font-semibold tracking-tight text-primary">Dockio</div>
          <div className="mt-0.5 text-caption text-tertiary">{t("app.tagline")}</div>
        </div>
      </div>

      <nav className="flex flex-col gap-0.5">
        {items.map(({ to, icon: Icon, key }) => (
          <NavLink
            key={to}
            to={to}
            end={to === "/"}
            className={({ isActive }) => `nav-item ${isActive ? "nav-item-active" : ""}`}
          >
            <Icon className="h-[18px] w-[18px]" strokeWidth={1.8} />
            {t(`nav.${key}`)}
          </NavLink>
        ))}
      </nav>
    </aside>
  );
}
