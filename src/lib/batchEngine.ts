/** Batch cleanup loop extracted from App (pure control flow + callbacks). */
import { api } from "./api";
import { BeforeDispatch } from "./batchSelection";
import { t } from "../i18n";
import { formatError, prettyAppName } from "../lib/format";
import { backendText, uninstallNeedsRestart } from "./backendText";
import { defaultSelectable } from "../lib/decision";
import {
  cleanupAbortText,
  cleanupAccomplishedSomething,
  cleanupNothingText,
  cleanupOutcomeText,
  hasHistorySaveWarning,
  isLegacyHistoryWarning,
} from "../lib/cleanupFeedback";
import { toast } from "../lib/toast";
import type { InstalledApp, ScanResult } from "../types";
import type { BatchItemResult } from "../components/BatchPanels";
import { loadRestorePointPref } from "./restorePointPref";

export type BatchCallbacks = {
  onIndex: (i: number) => void;
  onCurrent: (name: string) => void;
  onResults: (r: BatchItemResult[]) => void;
  onShowSummary: (v: boolean) => void;
  onSetBatching: (v: boolean) => void;
  onDoneKeys: (keys: string[]) => void;
  cancelRef: { current: boolean };
  canProcessApp?: (app: InstalledApp) => boolean;
  runCleanup: typeof api.fullCleanup;
};

export async function runBatchCleanup(
  queue: InstalledApp[],
  useOfficial: boolean,
  appKey: (a: InstalledApp) => string,
  cb: BatchCallbacks,
  /** Opt-in backup from the batch confirm checkbox; default off. */
  backupEnabled = false,
  reviewReceipts: ReadonlyMap<string, number> = new Map(),
  stopOnFailure = false,
) {
  const L = t();
  if (!queue.length) {
    toast.info(L.selectRowHint);
    return;
  }
  cb.onSetBatching(true);
  cb.onIndex(0);
  cb.onCurrent("");
  cb.onResults([]);
  cb.onShowSummary(false);
  const results: BatchItemResult[] = [];
  const okKeys = new Set<string>();
  let nextIndex = 0;
  let rebootPending = false;
  let failed = false;
  let paused = "";
  try {
    while (nextIndex < queue.length && !cb.cancelRef.current) {
      if (stopOnFailure && results.at(-1)?.status === "failed") {
        failed = true;
        break;
      }
      const i = nextIndex++;
      const app = queue[i];
      if (!app) continue;
      const key = appKey(app);
      let dispatched = false;
      let receipt = reviewReceipts.get(key);
      const runOfficial = useOfficial && receipt === undefined;
      let officialDone = receipt !== undefined;
      const skipIfIgnored = () => {
        if (cb.canProcessApp?.(app) !== false) return false;
        results.push({ key, name: app.name, status: "skipped", skipReason: "protected", detail: L.backendAppIgnored, officialDone });
        return true;
      };
      if (skipIfIgnored()) continue;
      cb.onIndex(i + 1);
      cb.onCurrent(app.name);
      toast.info(L.toastBatchProgress(i + 1, queue.length, prettyAppName(app.name, app.source)));
      try {
        // Run each batch analyze through the scan task so Cancel can stop the
        // current app (not just the next iteration) and the 8-task cap applies.
        // A failed reservation must not fall back to an untracked scan: that
        // would bypass the task cap and make the current app uncancellable.
        let scanId: number;
        try {
          scanId = await api.beginAssociationScan();
        } catch (e) {
          results.push({
            key,
            name: app.name,
            status: "failed",
            detail: formatError(e, "cleanup"),
            officialDone,
            ...(receipt !== undefined && { uninstallReview: receipt }),
          });
          // Results are published once after the queue stops: spreading the
          // growing array on every app made the UI update quadratic.
          continue;
        }
        const cancelPoll = setInterval(() => {
          if (cb.cancelRef.current) void api.cancelAssociationScan(scanId);
        }, 250);
        let r: ScanResult;
        try {
          if (skipIfIgnored()) continue;
          r = receipt === undefined ? await api.analyze(app, scanId) : await api.analyze(app, scanId, receipt);
        } finally {
          clearInterval(cancelPoll);
          // A refusal can happen before the backend worker claims the id
          // (trusted_app / elevated-HKCU). Release the reservation here too,
          // otherwise eight failed apps exhaust the 8-task cap for the session.
          void api.cancelAssociationScan(scanId).catch(() => {});
        }
        // The scan may finish before the 250 ms cancel poll reaches the
        // backend. A cancelled analysis must never start destructive cleanup.
        if (cb.cancelRef.current) {
          results.push({ key, name: app.name, status: "skipped", skipReason: "cancelled", detail: L.batchCancelled, officialDone });
          break;
        }
        if (skipIfIgnored()) continue;
        const items = r.items.filter(defaultSelectable);
 // do not skip the whole app when there are no default-selectable leftovers.
 // Official uninstall still runs (batchUseOfficial); residual delete is a no-op.
        dispatched = true;
        const report = await cb.runCleanup(app, items, {
          dry_run: false,
          skip_official_uninstall: !runOfficial,
          ...(receipt !== undefined && { uninstall_review: receipt }),
          ...(r.scope_revision !== undefined && { scope_revision: r.scope_revision }),
          backup_enabled: backupEnabled,
        // the user can decline a restore point; the backend still
        // owns the decision when this is absent.
        restore_point: loadRestorePointPref(),
          cleanup_source: !useOfficial && receipt === undefined ? "force" : "uninstall",
        });
        receipt = report.uninstall_review ?? receipt;
        const historyWarning = hasHistorySaveWarning(report) ? L.cleanupHistorySaveFailed : undefined;
        if (report.review_record_failed) toast.error(L.pendingReviewSaveFailed);
        const record = (result: BatchItemResult) => results.push({ ...result, report, dispatched,
          ...(historyWarning && { historyWarning }),
          ...(report.review_record_failed && { reviewRecordFailed: true }),
          ...(receipt !== undefined && { uninstallReview: receipt }),
        });
        officialDone ||= runOfficial && report.uninstall_ok;
        // A 1641 (or the global pending gate) means the machine is about to
        // restart. Do not start another app's uninstall/delete in this batch.
        if (report.reboot_pending) {
          rebootPending = true;
          const appOfficialDone = runOfficial && report.uninstall_ok;
          const gateWarning = report.reboot_gate_persisted === false ? L.rebootGateNotPersisted : "";
          record({
            key,
            name: app.name,
            // Not a failure: either this uninstaller started a reboot, or a
            // previous one did and this app was blocked before uninstall. The
            // summary must only mark it "official done" in the first case.
            status: "reboot",
            detail: [backendText(report.uninstall_message) || L.backendRebootInitiated, gateWarning]
              .filter(Boolean)
              .join(" "),
            officialDone: appOfficialDone,
          });
          // Results are published once after the queue stops: spreading the
          // growing array on every app made the UI update quadratic.
          toast.info(
            [backendText(report.uninstall_message) || L.backendRebootInitiated, gateWarning]
              .filter(Boolean)
              .join(" "),
          );
          break;
        }
        if (report.uninstall_message.startsWith("vendor:") || report.uninstall_message === "batch:running") {
          paused = backendText(report.uninstall_message);
          record({ key, name: app.name, status: "unknown", detail: paused, officialDone, readOnly: true });
          break;
        }
        if (runOfficial && report.aborted && report.uninstall_message.startsWith("personal:")) {
          paused = backendText(report.uninstall_message);
          record({ key, name: app.name, status: "review", detail: paused, officialDone });
          break;
        }
        const emptyResidual = report.aborted && !items.length && !runOfficial
          && report.uninstall_message === "no items" && report.errors.every(isLegacyHistoryWarning);
        // Stopping the queue does not imply that the current action was cancelled.
        // Older reports have only the exact cancellation code from the backup stage.
        const backupStopped = report.backup_cancelled ?? (
          /^backup failed for \d+ item\(s\); aborted$/.test(report.uninstall_message)
          && report.errors.some(error => error === "cleanup cancelled during backup" || error === "backup metadata read cancelled")
          && report.errors.every(error => error === "cleanup cancelled during backup" || error === "backup metadata read cancelled" || isLegacyHistoryWarning(error))
        );
        if (report.aborted && (report.uninstall_message === "cleanup cancelled" || backupStopped)) {
          record({
            key,
            name: app.name,
            status: "skipped",
            skipReason: "cancelled",
            detail: backupStopped ? L.backendCleanupCancelledBackup : backendText(report.uninstall_message) || L.batchCancelled,
            officialDone,
          });
          // Results are published once after the queue stops: spreading the
          // growing array on every app made the UI update quadratic.
          break;
        }
        const needsRestart = uninstallNeedsRestart(report.uninstall_message);
        if (runOfficial && needsRestart) {
          record({ key, name: app.name, status: "reboot", detail: backendText(report.uninstall_message), officialDone });
          continue;
        }
        if ((report.aborted && !emptyResidual) || (runOfficial && !report.uninstall_ok)) {
 // backup/session abort must not look like success.
          record({
            key,
            name: app.name,
            status: "failed",
            detail: cleanupAbortText(report, L),
            officialDone,
          });
          // Results are published once after the queue stops: spreading the
          // growing array on every app made the UI update quadratic.
          continue;
        }
        if (emptyResidual) {
          record({ key, name: app.name, status: "skipped", skipReason: "no-leftovers", detail: "" });
          okKeys.add(key);
          // Results are published once after the queue stops: spreading the
          // growing array on every app made the UI update quadratic.
          continue;
        }
        // the per-app line states all four counts, not just deleted/failed,
        // so a run that deleted nothing is legible in the batch summary too.
        const outcome = cleanupOutcomeText(report, L);
        const detail = needsRestart ? `${backendText(report.uninstall_message)} ${outcome}` : outcome;
        if (report.failed > 0) {
          record({ key, name: app.name, status: "failed", detail, officialDone });
        } else if (!items.length && report.uninstall_ok) {
          record({
            key,
            name: app.name,
            status: "ok",
            detail: needsRestart ? detail : L.batchDetail(0, 0),
          });
          okKeys.add(key);
        } else if (!cleanupAccomplishedSomething(report)) {
          // `failed === 0` counted the app as "processed" even when the
          // keep rules refused every hand-picked row. Report it as skipped so
          // the batch summary does not claim the app was cleaned.
          record({
            key,
            name: app.name,
            status: "skipped",
            skipReason: report.skipped > 0 ? "protected" : "no-leftovers",
            detail: cleanupNothingText(report, L),
            officialDone,
          });
        } else {
          record({ key, name: app.name, status: "ok", detail });
          okKeys.add(key);
        }
      } catch (e) {
        if (dispatched && !(e instanceof BeforeDispatch)) {
          paused = L.batchUnclear;
          results.push({ key, name: app.name, status: "unknown", dispatched, officialDone, detail: paused, readOnly: true });
          break;
        }
        if (cb.cancelRef.current) {
          results.push({
            key,
            name: app.name,
            status: "skipped",
            skipReason: "cancelled",
            detail: L.batchCancelled,
            officialDone,
          });
          // Results are published once after the queue stops: spreading the
          // growing array on every app made the UI update quadratic.
          break;
        }
        results.push({
          key,
          name: app.name,
          status: "failed",
          detail: formatError(e, "cleanup"),
          officialDone,
          ...(receipt !== undefined && { uninstallReview: receipt }),
        });
      }
    }
    for (const app of queue.slice(nextIndex)) {
      if (!app) continue;
      const key = appKey(app);
      results.push({
        key,
        name: app.name,
        status: "not_run",
        detail: paused || (rebootPending ? L.batchReboot : failed ? L.batchStoppedAfterFailure : L.batchCancelled),
        officialDone: reviewReceipts.has(key),
      });
    }
    cb.onResults([...results]);
    if (!rebootPending) {
      toast.info(paused || (cb.cancelRef.current ? L.batchCancelled : failed ? L.batchStoppedAfterFailure : L.batchDone));
    }
    cb.onDoneKeys([...okKeys]);
    cb.onShowSummary(true);
  } finally {
    cb.onSetBatching(false);
    cb.onCurrent("");
    cb.onIndex(0);
  }
}
