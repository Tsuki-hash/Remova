import { projectionOf } from "./reportVisibility";
import { withholdLocation } from "./reportPrivacy";
import { api } from "./api";
import type { CleanupReport, FullCleanupReport, ReportBriefRequest, InstalledApp } from "../types";

/** Typed against `ai.rs::ReportBriefInput`. */
export function buildReportAiRequest(report: FullCleanupReport | CleanupReport): ReportBriefRequest {
  const details = "item_details" in report ? report.item_details || [] : [];
  const topFailed = details
    .filter((d) => d.status && d.status.toLowerCase().includes("fail") && !withholdLocation(d))
    .slice(0, 5)
    .map((d) => d.path);
  return {
    appName: report.app_name,
    deleted: "deleted" in report ? report.deleted : 0,
    failed: "failed" in report ? report.failed : 0,
    skipped: report.skipped,
    aborted: "aborted" in report ? report.aborted : false,
    backupDir: "backup_dir" in report ? report.backup_dir || "" : "",
 // never claim restore-point success when the field is absent.
    restorePointOk: "restore_point_ok" in report ? report.restore_point_ok : false,
    topFailed,
  };
}

export async function runAiReportSummary(
  report: FullCleanupReport | CleanupReport, target: InstalledApp, recipient: import("./modelTarget").NarrativeTarget,
): Promise<string | null> {
  const source = projectionOf(report)?.source ?? report;
  return api.aiSummarizeReport(buildReportAiRequest(report), target, recipient, "report_id" in source ? source.report_id : undefined);
}
