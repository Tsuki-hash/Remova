/** Batch cleanup loop extracted from App (pure control flow + callbacks). */
import { api } from "./api";
import { scanReservation } from "./scanReservation";
import { rescanFailure } from "./uninstallReview";
import { BeforeDispatch } from "./batchSelection";
import { t } from "../i18n";
import { formatError, prettyAppName } from "../lib/format";
import { defaultSelectable } from "../lib/decision";
import { batchDetail, classifyOutcome, saveWarnings, type BatchExplanation, type DispatchContext } from "./batchOutcome";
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

function failureDetail(error: unknown) {
  const reason = error instanceof Error ? error.message : String(error);
  return batchDetail(() => formatError(reason, "cleanup"));
}

/** Never turn a revoked residual receipt into a fresh vendor attempt. */
function reviewState(message: unknown, receipt?: number) {
  const { phase } = rescanFailure(message);
  if (phase === "expired" || phase === "installed") return {restriction:phase,readOnly:true};
  return {
    ...(phase === "unverified" && {restriction:phase}),
    ...(receipt !== undefined && {uninstallReview:receipt}),
  };
}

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
  let paused: BatchExplanation | undefined;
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
      let context: DispatchContext | undefined;
      let receipt = reviewReceipts.get(key);
      const runOfficial = useOfficial && receipt === undefined;
      let officialDone = receipt !== undefined;
      const skipIfIgnored = () => {
        if (cb.canProcessApp?.(app) !== false) return false;
        results.push({ key, name: app.name, status: "skipped", skipReason: "protected", ...batchDetail("backendAppIgnored"), officialDone });
        return true;
      };
      if (skipIfIgnored()) continue;
      cb.onIndex(i + 1);
      cb.onCurrent(app.name);
      toast.info(t().toastBatchProgress(i + 1, queue.length, prettyAppName(app.name, app.source)));
      try {
        // Run each batch analyze through the scan task so Cancel can stop the
        // current app (not just the next iteration) and the 8-task cap applies.
        // A failed reservation must not fall back to an untracked scan: that
        // would bypass the task cap and make the current app uncancellable.
        if (cb.cancelRef.current) throw new Error("scan:cancelled");
        let scanId: number;
        try {
          scanId = await api.beginAssociationScan();
        } catch (e) {
          if (cb.cancelRef.current) throw e;
          results.push({
            key,
            name: app.name,
            status: "failed",
            ...failureDetail(e),
            officialDone,
            ...(receipt !== undefined && { uninstallReview: receipt }),
          });
          // Results are published once after the queue stops: spreading the
          // growing array on every app made the UI update quadratic.
          continue;
        }
        const reservation = scanReservation(scanId);
        const cancelPoll = setInterval(() => {
          if (cb.cancelRef.current) reservation.requestStop();
        }, 250);
        let r: ScanResult;
        try {
          if (cb.cancelRef.current) throw new Error("scan:cancelled");
          if (skipIfIgnored()) continue;
          r = receipt === undefined ? await api.analyze(app, scanId) : await api.analyze(app, scanId, receipt);
        } finally {
          clearInterval(cancelPoll);
          reservation.release();
        }
        // The scan may finish before the 250 ms cancel poll reaches the
        // backend. A cancelled analysis must never start destructive cleanup.
        if (cb.cancelRef.current) {
          results.push({ key, name: app.name, status: "skipped", skipReason: "cancelled", ...batchDetail("batchCancelled"), officialDone });
          break;
        }
        if (skipIfIgnored()) continue;
        const items = r.items.filter(defaultSelectable);
 // do not skip the whole app when there are no default-selectable leftovers.
 // Official uninstall still runs (batchUseOfficial); residual delete is a no-op.
        context = {runOfficial, empty: !items.length};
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
        if (report.review_record_failed) toast.error(t().pendingReviewSaveFailed);
        officialDone ||= runOfficial && report.uninstall_ok;
        const outcome = classifyOutcome(report, context);
        results.push({key, name:app.name, report, dispatched, ...outcome, ...saveWarnings(report),
          ...reviewState(report.uninstall_message, receipt),
          ...(outcome.status === "unknown" && {readOnly:true, context}),
          officialDone: report.reboot_pending ? runOfficial && report.uninstall_ok : officialDone,
        });
        if (report.reboot_pending) {
          rebootPending = true;
          toast.info(outcome.detail);
          break;
        }
        if (outcome.status === "unknown" || outcome.status === "review") {
          paused = outcome.explanation ?? "batchUnclear";
          break;
        }
        if (outcome.status === "skipped" && outcome.skipReason === "cancelled") break;
        if (outcome.status === "ok" || (outcome.status === "skipped" && outcome.skipReason === "no-leftovers" && report.aborted)) okKeys.add(key);
      } catch (e) {
        if (dispatched && !(e instanceof BeforeDispatch)) {
          paused = "batchUnclear";
          results.push({ key, name: app.name, status: "unknown", context, dispatched, officialDone, ...batchDetail(paused), readOnly: true });
          break;
        }
        if (cb.cancelRef.current) {
          results.push({
            key,
            name: app.name,
            status: "skipped",
            skipReason: "cancelled",
            ...batchDetail("batchCancelled"),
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
          ...failureDetail(e),
          officialDone,
          ...reviewState(e, receipt),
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
        ...batchDetail(paused ?? (rebootPending ? "batchReboot" : failed ? "batchStoppedAfterFailure" : "batchCancelled")),
        officialDone: reviewReceipts.has(key),
      });
    }
    cb.onResults([...results]);
    if (!rebootPending) {
      toast.info(paused ? batchDetail(paused).detail : cb.cancelRef.current ? t().batchCancelled : failed ? t().batchStoppedAfterFailure : t().batchDone);
    }
    cb.onDoneKeys([...okKeys]);
    cb.onShowSummary(true);
  } finally {
    cb.onSetBatching(false);
    cb.onCurrent("");
    cb.onIndex(0);
  }
}
