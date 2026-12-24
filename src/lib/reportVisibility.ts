import type { CleanupReport, FullCleanupReport, InstalledApp } from "../types";
import { findReportApp } from "./appKey";
import { isAppIgnored, ignoredPath } from "./ignoreApps";
import { reviewSessionFor } from "./rescanRounds";

const recovery = new WeakMap<object, string>();
export const recoveryFor = (report: FullCleanupReport) => recovery.get(report);

export function visibleReport<T extends CleanupReport | FullCleanupReport>(
  report: T | null,
  inventory: InstalledApp[],
  selected: InstalledApp | null,
  publishers: string[],
  names: string[],
  paths: string[],
  label: string,
): T | null {
  if (!report) return null;
  const target = reviewSessionFor(report)?.target ?? findReportApp(report, inventory, selected);
  const hidden = target
    ? isAppIgnored(target, publishers, names, paths)
    : names.some((name) => name && name.toLowerCase() === report.app_name.toLowerCase());
  if (!hidden && !report.item_details?.some((row) => ignoredPath(row.path, paths))) return report;
  if (report.dry_run || !("deleted" in report)) return null;
  // Retain totals and verified recovery navigation without exporting a local
  // path, app identity or a reference back into the original review store.
  // A path rule can cover just one of several unrelated rows. Keep the
  // remaining actions, stripping free-form text that may mention other paths.
  const rows = hidden
    ? []
    : report.item_details
        .filter((row) => !ignoredPath(row.path, paths))
        .map((row) => ({ ...row, message: "" }));
  const summary = {
    ...report,
    app_name: hidden ? label : report.app_name,
    app_key: undefined,
    errors: [],
    item_details: rows,
    report_id: undefined,
    uninstall_review: undefined,
    uninstall_message: "",
    restore_point_msg: "",
    backup_dir: "",
  };
  if (report.backup_verified && report.backup_dir) {
    const session = report.backup_dir.split(/[\\/]/).filter(Boolean).at(-1);
    if (session) recovery.set(summary, session);
  }
  return summary;
}
