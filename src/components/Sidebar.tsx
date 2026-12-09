import { NavLink } from "react-router-dom";
import {
  LayoutDashboard,
  Brush,
  ListChecks,
  MonitorSmartphone,
  Wrench,
  Settings,
  Boxes,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import banner from "@/assets/banner-mountain.jpg";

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
      className="flex h-full w-[300px] shrink-0 flex-col border-r border-border px-4 pb-4 pt-6"
      style={{ background: "var(--color-sidebar)" }}
    >
      <div className="mb-8 flex items-center gap-3.5 px-1">
        <div className="tile tile-blue" style={{ width: 64, height: 64, borderRadius: 20 }}>
          <Boxes className="h-8 w-8" strokeWidth={1.8} />
        </div>
        <div className="leading-tight">
          <div className="text-[24px] font-bold tracking-tight text-primary">Dockio</div>
          <div className="mt-1 text-[13px] text-secondary">{t("app.tagline")}</div>
        </div>
      </div>

      <nav className="flex flex-col gap-3">
        {items.map(({ to, icon: Icon, key }) => (
          <NavLink
            key={to}
            to={to}
            end={to === "/"}
            className={({ isActive }) => `nav-item ${isActive ? "nav-item-active" : ""}`}
          >
            <Icon className="h-[22px] w-[22px]" strokeWidth={1.8} />
            {t(`nav.${key}`)}
          </NavLink>
        ))}
      </nav>

      <div className="mt-auto">
        <div className="relative h-28 overflow-hidden rounded-xl border border-border">
          <img src={banner} alt="" className="h-full w-full object-cover opacity-75" />
          <div className="absolute inset-0 bg-gradient-to-t from-[#0b0f1c] via-[#0b0f1c]/55 to-transparent" />
          <div className="absolute inset-x-0 bottom-0 px-3 pb-3">
            <div className="text-[13px] font-medium text-white">{t("app.slogan")}</div>
            <div className="mt-0.5 text-caption text-white/60">{t("app.sloganSub")}</div>
          </div>
        </div>
      </div>
    </aside>
  );
}
