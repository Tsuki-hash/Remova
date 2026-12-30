import type { FullCleanupReport, OfficialUninstallResult } from "../types";
import { t } from "../i18n";
import { unavailable } from "./cleanupObservation";
import {
  cleanupAbortText, cleanupAccomplishedSomething, cleanupNothingText, cleanupOutcomeText,
  hasHistorySaveWarning, isLegacyHistoryWarning,
} from "./cleanupFeedback";
import { backendText, uninstallNeedsRestart } from "./backendText";
import type { BatchOutcome } from "../components/BatchPanels";

// Fixed messages carry no paths. For parameterized messages retain a pure
// formatter, just as for persistent diagnostics. Neither one replays an action.
export type BatchExplanation = "backendAppIgnored" | "backendCleanupCancelledBackup" |
  "batchCancelled" | "batchReboot" | "batchUnclear" | "batchStoppedAfterFailure" | "vendorUnavailable" | (() => string);

export function explainBatch(reason: BatchExplanation, labels = t()): string {
  return typeof reason === "string" ? labels[reason] : reason();
}

/** Toast consumers need the immediate text. The retained panel resolves it
 * again in the current language and presents persistence warnings separately. */
export function batchDetail(explanation: BatchExplanation) {
  return { explanation, detail: explainBatch(explanation) };
}

export function vendorDetail(message: string, afterExit = false) {
  if(message===unavailable)return batchDetail("vendorUnavailable");
  return batchDetail(() => [afterExit && t().batchAfterExit, backendText(message)].filter(Boolean).join(" "));
}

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
  const message = report.uninstall_message;
  if (report.reboot_pending) {
    const note = batchDetail(() => backendText(message) || t().backendRebootInitiated);
    const warning = report.reboot_gate_persisted === false;
    return { status:"reboot", ...note, ...(warning && {
      gateSaveFailed: true, detail: note.detail + " " + t().rebootGateNotPersisted,
    }) };
  }
  if (message.startsWith("vendor:") || message === "batch:running") return {status:"unknown", ...vendorDetail(message)};
  if (runOfficial && report.aborted && message.startsWith("personal:")) return {status:"review", ...vendorDetail(message)};
  const errors = report.errors ?? [];
  const legacyCancel = (s: string) => s === "cleanup cancelled during backup" || s === "backup metadata read cancelled";
  const backupStopped = report.backup_cancelled ?? (
    /^backup failed for \d+ item\(s\); aborted$/.test(message) &&
    errors.some(legacyCancel) && errors.every(e => legacyCancel(e) || isLegacyHistoryWarning(e)));
  if (report.aborted && (message === "cleanup cancelled" || backupStopped)) {
    return {status:"skipped", skipReason:"cancelled",
      ...batchDetail(backupStopped ? "backendCleanupCancelledBackup" : () => backendText(message) || t().batchCancelled)};
  }
  const restart = uninstallNeedsRestart(message);
  if (runOfficial && restart) return {status:"reboot", ...vendorDetail(message)};
  if (report.aborted && empty && !runOfficial && message === "no items" && errors.every(isLegacyHistoryWarning)) {
    return {status:"skipped", skipReason:"no-leftovers", detail:"", explanation:undefined};
  }
  if (report.aborted || (runOfficial && !report.uninstall_ok)) {
    return {status:"failed", ...batchDetail(() => cleanupAbortText({uninstall_message:message, errors},t()))};
  }
  const summary = () => (restart ? backendText(message) + " " : "") + cleanupOutcomeText(report,t());
  if (report.failed > 0) return {status:"failed", ...batchDetail(summary)};
  if (empty && report.uninstall_ok) return {status:"ok", ...batchDetail(restart ? summary : () => t().batchDetail(0,0))};
  if (!cleanupAccomplishedSomething(report)) {
    return {status:"skipped", skipReason:report.skipped > 0 ? "protected" : "no-leftovers",
      ...batchDetail(() => cleanupNothingText(report,t()))};
  }
  return {status:"ok", ...batchDetail(summary)};
}
