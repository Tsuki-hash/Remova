import type { CleanupReport, FullCleanupReport, InstalledApp } from "../types";
import { findReportApp } from "./appKey";
import { isAppIgnored, ignoredPath } from "./ignoreApps";
import { reviewSessionFor } from "./rescanRounds";

import { hasPartialRemoval, safeDiagnostic, uninstallStatus, withholdLocation } from "./reportPrivacy";

// Keep identity and evidence out of the serializable display model.
type Projection = { source: FullCleanupReport; indices: number[]; hidden: boolean };
const projections = new WeakMap<object, Projection>();
export const projectionOf = (report: object) => projections.get(report);
export const reviewSource = (report: FullCleanupReport) => projectionOf(report)?.source ?? report;
export const backupPresent = (report: FullCleanupReport) => Boolean(reviewSource(report).backup_dir);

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
    : names.some((name) => name.trim() && name.trim().toLowerCase() === report.app_name.trim().toLowerCase());
  if (!hidden && !report.item_details?.some((row) => ignoredPath(row.path, paths))) return report;
  if (report.dry_run || !("deleted" in report)) return null;
  const indices: number[] = [];
  const rows = hidden ? [] : report.item_details.flatMap((row, index) => {
    if (ignoredPath(row.path, paths)) return [];
    indices.push(index);
    return [{
      ...row,
      path: withholdLocation(row) ? "<withheld>" : row.path,
      message: safeDiagnostic(row.message),
    }];
  });
  const summary = {
    ...report,
    partial_removal: hasPartialRemoval(report),
    app_name: hidden ? label : report.app_name,
    app_key: undefined,
    errors: (report.errors ?? []).map(safeDiagnostic),
    item_details: rows,
    report_id: undefined,
    uninstall_review: undefined,
    uninstall_status: uninstallStatus(report),
    uninstall_message: safeDiagnostic(report.uninstall_message),
    restore_point_msg: safeDiagnostic(report.restore_point_msg),
    backup_dir: "",
  };
  projections.set(summary, { source: report, indices, hidden });
  if (report.backup_verified && report.backup_dir) {
    const session = report.backup_dir.split(/[\\/]/).filter(Boolean).at(-1);
    if (session) recovery.set(summary, session);
  }
  return summary;
}
