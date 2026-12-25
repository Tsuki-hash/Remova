import { reportSizes } from "./reportSizes";
import { escapeHtml } from "./format";
import { cleanupKindLabel } from "./cleanupPlan";
import { backupPresent } from "./reportVisibility";
import { hasPartialRemoval, reportReason, withholdLocation, uninstallStatus } from "./reportPrivacy";
import { currentLang, t } from "../i18n";
import type { FullCleanupReport } from "../types";

type Strings = {
  dryRunSummary: string;
  batchSummary: string;
  batchOk: string;
  batchFailed: string;
  batchSkipped: string;
  reportKind: string;
  reportStatus: string;
  reportPath: string;
  reportMessage: string;
  reportAborted: string;
  reportBackup: string;
  reasonUserData: string;
  reasonShared: string;
  reasonServiceBound: string;
  reasonIgnored: string;
  reasonPathProtected: string;
  reasonSafetyGate: string;
  reasonNotAssociated: string;
  reasonPathMissing: string;
  reasonNotInPath: string;
  reasonRebootDelete: string;
};

export function buildHtmlReport(r: FullCleanupReport, L: Strings) {
  const labels = t();
  const reasons: Record<ReturnType<typeof reportReason>, string> = {
    "": "",
    personal_data: L.reasonUserData,
    unverified: labels.rvUnknown,
    shared: L.reasonShared,
    ignored: L.reasonIgnored,
    protected: L.reasonSafetyGate,
    busy: labels.reportFileBusy,
    read_only: labels.reportReadOnly,
    access_denied: labels.reportPermissionDenied,
    missing: L.reasonPathMissing,
    reboot: labels.batchReboot,
    backup: L.reportBackup,
    cancelled: labels.backendCleanupCancelled,
    history: labels.cleanupHistorySaveFailed,
    ok: L.batchOk,
    skipped: L.batchSkipped,
    deleted: labels.reportDeleted,
    unknown: labels.backendDetailUnavailable,
  };
  const displayReason = (message: string) => message === "PATH entry removed" ? labels.pathEntryRemoved
    : message === "not found in PATH" ? L.reasonNotInPath : reasons[reportReason(message)];
  const statuses=new Map([["deleted",labels.reportDeleted],["failed",labels.reportFailed],
    ["skipped",labels.reportSkipped],["delayed",labels.batchReboot],["planned",labels.dryRunSummary]]);
  const outcome = {
    observing: labels.rvObserving, reboot_required: r.uninstall_ok ? labels.backendRebootRequired : labels.rvRestartVerify,
    reboot_initiated: labels.backendRebootInitiated, unknown: labels.batchUnknown, failed: L.batchFailed,
    not_run: labels.batchNotRun, ok: L.batchOk, skipped: L.batchSkipped,
  }[uninstallStatus(r)];
  const rows = (r.item_details || [])
    .map(
      (d) =>
        `<tr><td>${escapeHtml(cleanupKindLabel(d, labels))}</td><td>${escapeHtml(statuses.get(d.status) ?? labels.rvUnknown)}</td><td>${escapeHtml(withholdLocation(d) ? "<withheld>" : d.path)}</td><td>${escapeHtml(d.disposition ? reasons.unverified : displayReason(d.message))}</td></tr>`,
    )
    .join("\n");
  const lang = currentLang() === "en" ? "en" : "zh-CN";
  const html = `<!doctype html><html lang="${lang}"><head><meta charset="utf-8"><title>Remova report — ${escapeHtml(r.app_name)}</title>
<style>body{font:14px/1.5 system-ui,sans-serif;margin:24px;color:#111}table{border-collapse:collapse;width:100%}td,th{border:1px solid #ccc;padding:6px 8px;text-align:left;vertical-align:top}th{background:#eef}</style>
</head><body><h1>Remova — ${escapeHtml(r.app_name)}</h1>
${hasPartialRemoval(r) ? `<p>${escapeHtml(labels.partialOwnershipChange)}</p>` : ""}
${r.reboot_gate_persisted === false ? `<p>${escapeHtml(labels.rebootGateNotPersisted)}</p>` : ""}
${r.review_record_failed ? `<p>${escapeHtml(labels.pendingReviewSaveFailed)}</p>` : ""}
<p>${r.dry_run ? L.dryRunSummary : L.batchSummary} · ${L.batchOk}: ${r.deleted} · ${L.batchFailed}: ${r.failed} · ${L.batchSkipped}: ${r.skipped}${r.aborted ? ` · ${L.reportAborted}` : ""}</p>
<p>${escapeHtml(outcome)}</p>
<p>${escapeHtml(reportSizes(r))}</p>
<p>${L.reportBackup}: ${escapeHtml(r.backup_dir || (backupPresent(r) ? r.backup_verified ? labels.reportBackupHidden : labels.unverifiedBackupThisRun : labels.noBackupThisRun))}</p>
<table><tr><th>${L.reportKind}</th><th>${L.reportStatus}</th><th>${L.reportPath}</th><th>${L.reportMessage}</th></tr>${rows}</table>
<details><summary>${escapeHtml(labels.backendTechnicalDetails)}</summary><pre>${escapeHtml([r.restore_point_msg, ...r.errors].filter(Boolean).map(displayReason).join("\n"))}</pre></details>
</body></html>`;
  return html;
}

export function exportHtmlReport(r: FullCleanupReport, L: Strings) {
  const blob = new Blob([buildHtmlReport(r,L)], { type: "text/html;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = `remova-report-${(r.app_name || "app").replace(/[^\w.-]+/g, "_")}.html`;
  document.body.appendChild(a);
  a.click();
  a.remove();
  URL.revokeObjectURL(url);
}
