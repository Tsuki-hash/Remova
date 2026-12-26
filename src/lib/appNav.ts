import type { NavId } from "./theme";
import type { Strings } from "../i18n";

/** Shell title for the active navigation page. */
export function navTitle(nav: NavId, L: Strings): string {
  switch (nav) {
    case "home":
      return L.navHome;
    case "software":
      return L.navSoftware;
    case "space":
      return L.navSpace;
    case "records":
      return L.navRecords;
    case "startup":
    case "services":
    case "tasks":
      return L.navBoot;
    case "orphans":
      return L.navOrphans;
    case "more":
      return L.toolboxTitle;
    case "settings":
      return L.moreSectionHelp;
  }
}

/** Count subtitle — only the software list shows installed-app totals. */
export function navSubtitle(nav: NavId, L: Strings, appCount: number): string | undefined {
  return nav === "software" ? L.installedCount(appCount) : undefined;
}
