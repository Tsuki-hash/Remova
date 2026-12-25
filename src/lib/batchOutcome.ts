import type { FullCleanupReport, OfficialUninstallResult } from "../types";
import { t } from "../i18n";
import {
  cleanupAbortText, cleanupAccomplishedSomething, cleanupNothingText, cleanupOutcomeText,
  hasHistorySaveWarning, isLegacyHistoryWarning,
} from "./cleanupFeedback";
import { backendText, uninstallNeedsRestart } from "./backendText";
import type { BatchOutcome } from "../components/BatchPanels";

/** Keep identity-free warnings independent of the delivery path. */
export function saveWarnings(report?: FullCleanupReport, exit?: OfficialUninstallResult | null) {
  return {
    ...(report && hasHistorySaveWarning(report) && { historyWarning: t().cleanupHistorySaveFailed }),
    ...((report?.review_record_failed || exit?.review_record_failed) && { reviewRecordFailed: true }),
    ...((report?.reboot_gate_persisted === false || exit?.reboot_gate_persisted === false) && { gateSaveFailed: true }),
  };
}

export type DispatchContext = { runOfficial: boolean; empty: boolean };

/** Delivery and later lookup describe the same operation. Recovery is read-only,
 * but that must not change a terminal result into an ambiguous one. */
export function classifyOutcome(report: FullCleanupReport, {runOfficial, empty}: DispatchContext): BatchOutcome {
  const L = t();
  const message = report.uninstall_message;
  const detail = backendText(message);
  if (report.reboot_pending) {
    return {status:"reboot", detail:[detail || L.backendRebootInitiated,
      report.reboot_gate_persisted === false && L.rebootGateNotPersisted].filter(Boolean).join(" ")};
  }
  if (message.startsWith("vendor:") || message === "batch:running") return {status:"unknown", detail};
  if (runOfficial && report.aborted && message.startsWith("personal:")) return {status:"review", detail};
  const errors = report.errors ?? [];
  const legacyCancel = (s: string) => s === "cleanup cancelled during backup" || s === "backup metadata read cancelled";
  const backupStopped = report.backup_cancelled ?? (
    /^backup failed for \d+ item\(s\); aborted$/.test(message) &&
    errors.some(legacyCancel) && errors.every(e => legacyCancel(e) || isLegacyHistoryWarning(e)));
  if (report.aborted && (message === "cleanup cancelled" || backupStopped)) {
    return {status:"skipped", skipReason:"cancelled", detail:backupStopped ? L.backendCleanupCancelledBackup : detail || L.batchCancelled};
  }
  const restart = uninstallNeedsRestart(message);
  if (runOfficial && restart) return {status:"reboot", detail};
  if (report.aborted && empty && !runOfficial && message === "no items" && errors.every(isLegacyHistoryWarning)) {
    return {status:"skipped", skipReason:"no-leftovers", detail:""};
  }
  if (report.aborted || (runOfficial && !report.uninstall_ok)) return {status:"failed", detail:cleanupAbortText({uninstall_message:message, errors},L)};
  const outcome = cleanupOutcomeText(report,L);
  const summary = restart ? detail + " " + outcome : outcome;
  if (report.failed > 0) return {status:"failed", detail:summary};
  if (empty && report.uninstall_ok) return {status:"ok", detail:restart ? summary : L.batchDetail(0,0)};
  if (!cleanupAccomplishedSomething(report)) {
    return {status:"skipped", skipReason:report.skipped > 0 ? "protected" : "no-leftovers", detail:cleanupNothingText(report,L)};
  }
  return {status:"ok", detail:summary};
}
