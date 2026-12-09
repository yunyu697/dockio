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
import banner from "@/assets/banner-mountain.jpg";
import dockioIcon from "@/assets/dockio-icon.svg";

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
      className="flex h-full w-[248px] shrink-0 flex-col border-r border-border px-3 pb-3 pt-4"
      style={{ background: "var(--color-sidebar)" }}
    >
      <div className="mb-5 flex items-center gap-2.5 px-1">
        {/* Brand mark is the shipped application icon, not a stand-in glyph, so
            the sidebar and the taskbar can never disagree about what Dockio is. */}
        <img
          src={dockioIcon}
          alt=""
          width={40}
          height={40}
          className="shrink-0 select-none"
          draggable={false}
        />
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

      <div className="mt-auto">
        <div className="relative h-24 overflow-hidden rounded-lg border border-border">
          <img src={banner} alt="" className="h-full w-full object-cover opacity-75" />
          <div className="absolute inset-0 bg-gradient-to-t from-[#0b0f1c] via-[#0b0f1c]/55 to-transparent" />
          <div className="absolute inset-x-0 bottom-0 px-3 pb-2.5">
            <div className="text-footnote font-medium text-white">{t("app.slogan")}</div>
            <div className="mt-0.5 text-caption text-white/55">{t("app.sloganSub")}</div>
          </div>
        </div>
      </div>
    </aside>
  );
}
