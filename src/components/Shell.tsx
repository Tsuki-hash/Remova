import { useEffect, useState, type ReactNode } from "react";
import type { NavId } from "../lib/theme";
import { t } from "../i18n";
import "./Shell.css";
import { WindowControls } from "./WindowControls";
import { ToolGlyph, type ToolIconName } from "./ToolIcons";

const NAV_ICONS: Record<NavId, ToolIconName> = {
  home: "home",
  software: "apps",
  startup: "startup",
  services: "services",
  tasks: "tasks",
  orphans: "cleanup",
  more: "toolbox",
  settings: "settings",
};

export function Sidebar({
  nav,
  onNav,
  disabledPage,
  collapsed,
}: {
  nav: NavId;
  onNav: (n: NavId) => void;
  disabledPage?: (page: NavId) => boolean;
  collapsed: boolean;
}) {
  const L = t();
  const button = (id: NavId, label: string) => (
    <button
      type="button"
      disabled={disabledPage?.(id)}
      onClick={() => onNav(id)}
      aria-label={label}
      aria-current={nav === id ? "page" : undefined}
    >
      <ToolGlyph name={NAV_ICONS[id]} size={20} filled={nav === id && (id === "software" || id === "startup" || id === "services")} />
      <span className="remova-navigation-label">{label}</span>
    </button>
  );

  return (
    <nav
      className="remova-navigation"
      aria-label={L.navRegion}
      data-collapsed={collapsed || undefined}
    >
      <div className="remova-navigation-brand">
        <img src="/logo.png" alt="" width={32} height={32} />
        {!collapsed && <strong>Remova</strong>}
      </div>
      {button("home", L.navHome)}
      {button("software", L.navSoftware)}
      <div className="remova-navigation-group" role="group" aria-label={L.navSystemGroup}>
        {!collapsed && <span className="remova-navigation-caption" aria-hidden>{L.navSystemGroup}</span>}
        {button("startup", L.navStartup)}
        {button("services", L.navServices)}
        {button("tasks", L.navTasks)}
        {button("orphans", L.navOrphans)}
      </div>
      <div className="remova-navigation-tools">{button("more", L.navMore)}</div>
      <div className="remova-navigation-bottom">{button("settings", L.moreSectionHelp)}</div>
    </nav>
  );
}

export function Shell({
  nav,
  onNav,
  disabledPage,
  title,
  subtitle,
  actions,
  status,
  footer,
  children,
}: {
  nav: NavId;
  onNav: (n: NavId) => void;
  disabledPage?: (page: NavId) => boolean;
  title: string;
  subtitle?: string;
  actions?: ReactNode;
  status?: ReactNode;
  footer?: ReactNode;
  children: ReactNode;
}) {
  const maintenance = nav === "more" || nav === "settings" || nav === "tasks" || nav === "orphans";
  return (
    <div
      className="remova-shell"
      data-page={nav}
      data-maintenance={maintenance || undefined}
    >
      <SidebarNav nav={nav} onNav={onNav} disabledPage={disabledPage} />
      <div className="shell-frame">
        <header className="shell-bar" data-tauri-drag-region>
          <div className="shell-title" data-tauri-drag-region>
            <h1 data-tauri-drag-region>{title}</h1>
            {(subtitle || status) && (
              <div className="shell-info" data-tauri-drag-region>
                {subtitle && <span data-tauri-drag-region>{subtitle}</span>}
                {status}
              </div>
            )}
          </div>
          <div className="shell-actions">{actions}</div>
          <WindowControls />
        </header>
        <main className="remova-workspace">
          {children}
        </main>
        {footer && <footer className="shell-footer">{footer}</footer>}
      </div>
    </div>
  );
}

/** Responsive wrapper: collapses sidebar on narrow windows. */
function SidebarNav(props: Omit<React.ComponentProps<typeof Sidebar>, "collapsed">) {
  const [narrow, setNarrow] = useState(
    typeof window !== "undefined" ? window.innerWidth < 1100 : false,
  );
  useEffect(() => {
    const onResize = () => setNarrow(window.innerWidth < 1100);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  return <Sidebar {...props} collapsed={narrow} />;
}
