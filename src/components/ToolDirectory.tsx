import { useState, type Ref } from "react";
import { t } from "../i18n";
import type { DiskUsage } from "../lib/api";
import { AppStack } from "./AppStack";
import { ToolGlyph, type ToolIconName } from "./ToolIcons";
import { ToolCard, type ToolId, type ToolItem } from "./MoreToolCard";
import { SearchBox } from "./ui/SearchBox";
import { PageActions } from "./PageActions";

export type Shortcut = "software" | "inspector" | "inventory" | "inspect" | "pending" | "batch" |
  "filter" | "startup" | "services" | "tasks" | "orphans" | "settings";

type Group = { title: string; icon: ToolIconName; tools: ToolId[] };

export function ToolDirectory({ space, drive, items, onShortcut, active, searchRef, onHistory, onBrowse }: {
  space: boolean;
  drive?: DiskUsage | null;
  items: ToolItem[];
  onShortcut?: (task: Shortcut) => void;
  active: ToolId | null;
  searchRef: Ref<HTMLInputElement>;
  onHistory?: () => void;
  onBrowse?: () => void;
}) {
  const L = t();
  const [filter, setFilter] = useState("");
  const [group, setGroup] = useState(0);
  const q = filter.trim().toLowerCase();
  const open = (id: Shortcut, title: string, desc: string): ToolItem => ({
    id: id === "orphans" ? "orphan" : id, title, desc, directAction: true, action: () => onShortcut?.(id),
  });
  const shortcuts = [
    open("software", L.navSoftware, L.toolsAppHint),
    open("inspector", L.homeByWindow, L.toolsWindowHint),
    open("inventory", L.inventoryTitle, L.appsChangesHint),
    open("inspect", L.spaceFiles, L.spaceFilesHint),
    open("pending", L.homePending, L.introPendingHint),
    open("batch", L.batchHistory, L.batchOpen),
    open("filter", L.smartFilter, L.appsFilterHint),
    open("startup", L.navStartup, L.bootHint),
    open("services", L.navServices, L.svcHint),
    open("tasks", L.navTasks, L.tasksHint),
    open("orphans", L.navOrphans, L.homeLooseEndsHint),
    open("settings", L.moreSectionHelp, L.cleanupPreferences),
  ];
  const aliases: Partial<Record<ToolId, string>> = {
    inspector: L.windowIdentify, orphan: L.legacyLeftovers, diskoverview: L.moreSectionSpace,
    vectors: L.legacyVectors, firewall: L.legacyFirewall, cliglobals: L.cliTitle,
    broken: L.moreSectionInstallHealth, inspect: L.toolboxFileTools, traces: [L.moreSectionTraces,L.assocSearch].join(" "),
    settings: L.toolboxHelp, monitor: L.monitorInstallHint, ignore: L.ignoreAlias, diskradar: L.diskAlias,
    pending: L.legacyPending,
  };
  const hints: Partial<Record<ToolId, string>> = {
    toolcache: L.spaceCacheHint, installers: L.spaceInstallerHint,
    monitor: L.toolsMonitorHint, diskradar: L.homeLargeFoldersHint,
    diskoverview: L.homeLowSpaceHint, history: L.homeRecentCleanup,
  };
  const all = [...items, ...shortcuts];
  const groups: Group[] = space ? [
    { title: L.spaceCleanup, icon: "cleanup", tools: ["toolcache", "orphan", "installers", "regen"] },
    { title: L.spaceInspect, icon: "drive", tools: ["diskradar", "diskoverview", "migrate", "inspect"] },
  ] : [
    { title: L.toolGroupApps, icon: "apps", tools: ["software", "inspector", "inventory", "monitor", "inspect", "batch", "filter"] },
    { title: L.toolGroupSpace, icon: "drive", tools: ["toolcache", "orphan", "installers", "regen", "diskradar", "diskoverview", "migrate"] },
    { title: L.toolGroupSystem, icon: "settings", tools: ["startup", "services", "tasks", "broken", "firewall", "traces", "vectors", "msi"] },
    { title: L.toolGroupDev, icon: "task-command", tools: ["cliglobals", "toolaudit"] },
    { title: L.toolGroupRecords, icon: "history", tools: ["history", "restore", "pending", "report", "ignore", "ai", "settings", "releases", "open-releases", "onboarding", "feedback", "discussions"] },
  ];
  const matches = (item: ToolItem) => [item.title, item.desc, aliases[item.id], hints[item.id]]
    .some(value => value?.toLowerCase().includes(q));
  const results = q === L.toolsOldNames.toLowerCase() ? all : all.filter(matches);
  const card = (item: ToolItem) => <ToolCard key={item.id} active={active === item.id} quick primary={item.id === "restore"}
    item={{ ...item, desc: hints[item.id] ?? item.desc }} />;
  const search = <div className="remova-tool-search page-search">
    <SearchBox ref={searchRef} type="text" aria-label={L.moreSearchTools} placeholder={L.moreSearchToolsHint}
      onFocus={active ? onBrowse : undefined}
      value={filter} onChange={event => setFilter(event.target.value)}
      onKeyDown={event => { if (event.key === "Escape") setFilter(""); }} />
    {filter ? <button type="button" aria-label={L.moreSearchClear} onClick={() => setFilter("")}>×</button> :
      <kbd>Ctrl K</kbd>}
  </div>;
  const usage = drive && drive.total_gb > 0 && drive.free_gb >= 0 && drive.free_gb <= drive.total_gb ? drive : null;
  return <div className="task-directory">
    {space ? <>
      {!active && <PageActions><button type="button" onClick={onHistory}><ToolGlyph name="history"/>{L.history}</button></PageActions>}
      <section className="home-overview page-summary storage-banner">
        <AppStack variant="drive" />
        <h2>{L.spaceSystem} {drive?.drive}</h2>
        {usage && <>
          <progress aria-label={L.disk} max={usage.total_gb} value={usage.total_gb - usage.free_gb} />
          <p>{usage.free_gb.toFixed(1)} GB / {usage.total_gb.toFixed(0)} GB · {L.homeDriveSpace}</p>
        </>}
      </section>
    </> : <>
      <PageActions>{search}</PageActions>
      {!q && <div className="page-tabs hub-tabs" role="group" aria-label={L.toolboxTitle}>
        {groups.map(({ title, icon }, index) => <button type="button" key={title} aria-pressed={group === index}
          onClick={() => setGroup(index)}><ToolGlyph name={icon} size={16} />{title}</button>)}
      </div>}
    </>}
    {q && !space ? <>
      <p role="status">{L.moreSearchResults(results.length)}</p>
      {results.length === 0 && <p>{L.moreSearchEmpty}</p>}
      <div className="task-cards">{results.map(card)}</div>
    </> : groups.map(({ title, tools }, index) => (space || index === group) &&
      <section key={title} aria-label={title}>
        {space && <h2>{title}</h2>}
        <div className="task-cards">{tools.map(id => {
          const item = all.find(entry => entry.id === id);
          return item && card(item);
        })}</div>
      </section>)}
  </div>;
}
