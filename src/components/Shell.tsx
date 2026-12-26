import { useEffect, useState, type ReactNode } from "react";
import type { NavId } from "../lib/theme";
import { t } from "../i18n";
import "./Shell.css";
import { ActionsHost, HeadingHost } from "./PageActions";
import { WindowControls } from "./WindowControls";
import { ToolGlyph, type ToolIconName } from "./ToolIcons";

const NAV_ICONS: Record<NavId, ToolIconName> = {
  home: "home",
  space: "cleanup",
  records: "history",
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
  utilities,
}: {
  nav: NavId;
  onNav: (n: NavId) => void;
  disabledPage?: (page: NavId) => boolean;
  collapsed: boolean;
  utilities?: ReactNode;
}) {
  const L = t();
  const active = nav === "services" || nav === "tasks" ? "startup" : nav === "orphans" ? "space" : nav;
  const button = (id: NavId, label: string) => (
    <button
      type="button"
      disabled={disabledPage?.(id)}
      onClick={() => onNav(id)}
      aria-label={label}
      aria-current={active === id ? "page" : undefined}
    >
      <ToolGlyph name={NAV_ICONS[id]} size={18} />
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
      {button("space", L.navSpace)}
      {button("startup", L.navBoot)}
      <div className="remova-navigation-tools">{button("records", L.navRecords)}</div>
      {button("more", L.navMore)}
      {button("settings", L.moreSectionHelp)}
      {utilities && <div className="remova-navigation-bottom">{utilities}</div>}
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
  utilities,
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
  utilities?: ReactNode;
  status?: ReactNode;
  footer?: ReactNode;
  children: ReactNode;
}) {
  const [heading, setHeading] = useState<HTMLDivElement | null>(null);
  const [host, setHost] = useState<HTMLDivElement | null>(null);
  const L = t();
  const management = nav === "startup" || nav === "services" || nav === "tasks";
  const maintenance = nav === "space" || nav === "records" || nav === "more" || nav === "settings" || nav === "tasks" || nav === "orphans";
  return (
    <div
      className="remova-shell"
      data-page={nav}
      data-maintenance={maintenance || undefined}
    >
      <SidebarNav utilities={utilities} nav={nav} onNav={onNav} disabledPage={disabledPage} />
      <div className="shell-frame">
        <header className="shell-bar" data-tauri-drag-region>
          <div className="shell-child-title" ref={setHeading} data-tauri-drag-region />
          <div className="shell-title" data-tauri-drag-region>
            <h1 data-tauri-drag-region>{title}</h1>
            {(subtitle || status) && (
              <div className="shell-info" data-tauri-drag-region>
                {subtitle && <span data-tauri-drag-region>{subtitle}</span>}
                {status}
              </div>
            )}
          </div>
          <div className="shell-actions" ref={setHost}>{actions}</div>
          <WindowControls />
        </header>
        {management && <div className="page-tabs" role="group" aria-label={L.navSystemGroup}>
          {([["startup", L.navStartup], ["services", L.navServices], ["tasks", L.navTasks]] as const).map(([tab, label]) =>
            <button key={tab} type="button" disabled={disabledPage?.(tab)} aria-pressed={nav === tab} onClick={() => onNav(tab)}>
              <ToolGlyph name={tab} size={16} />{label}
            </button>)}
        </div>}
        <main className="remova-workspace">
          <HeadingHost.Provider value={heading}>
            <ActionsHost.Provider value={host}>{children}</ActionsHost.Provider>
          </HeadingHost.Provider>
        </main>
        {footer && <footer className="shell-footer">{footer}</footer>}
      </div>
    </div>
  );
}

/** Responsive wrapper: collapses sidebar on narrow windows. */
function SidebarNav(props: Omit<React.ComponentProps<typeof Sidebar>, "collapsed">) {
  const [narrow, setNarrow] = useState(
    typeof window !== "undefined" ? window.innerWidth < 960 : false,
  );
  useEffect(() => {
    const onResize = () => setNarrow(window.innerWidth < 960);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  return <Sidebar {...props} collapsed={narrow} />;
}
