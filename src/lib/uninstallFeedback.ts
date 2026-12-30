import { observationUnavailable, unavailable as unavailableMessage } from "./cleanupObservation";
import { space } from "./spaceMeter";
import { t } from "../i18n";
import { api } from "./api";
import { vendorChanged } from "./pendingSources";
import type { FullCleanupReport, InstalledApp, OfficialUninstallResult } from "../types";
import { backendText, uninstallNeedsRestart, uninstallWasCancelled } from "./backendText";
import { toast } from "./toast";

type Feedback = { kind: "success" | "info" | "error"; message: string; detail?: string; ttl?: number };

/** An exit code, verified removal and persisted restart protection are separate facts. */
export function uninstallFeedback(result: OfficialUninstallResult): Feedback {
  const L = t();
  if (result.reboot_initiated) {
    return result.reboot_gate_persisted === false
      ? { kind: "error", message: L.backendRebootGateNotPersisted }
      : { kind: "info", message: L.backendRebootInitiated };
  }
  if (result.message.startsWith("vendor:")) {
    return { kind:"info", message:backendText(result.message), ttl:7000 };
  }
  if (!result.had_command) return { kind:"info", message:L.uninstallNoCmd };
  if (uninstallNeedsRestart(result.message) || result.message.startsWith("uninstall registration ") ||
      result.message === "system reboot pending; uninstall skipped") {
    return { kind:"info", message:backendText(result.message), ttl:7000 };
  }
  if (result.ok) return { kind:"success", message:L.uninstallOk };
  if (uninstallWasCancelled(result.message)) return { kind:"info", message:L.uninstallCancelled };
  return { kind:"error", message:L.uninstallFail, detail:backendText(result.message) };
}

/** Only the vendor action finished. Keep the aborted cleanup and its counters.
 * A batch observation has no authority to start a follow-up scan. */
export function observedReport(original: FullCleanupReport, exit: OfficialUninstallResult, receipt?: number): FullCleanupReport {
  const needsRestart = uninstallNeedsRestart(exit.message);
  const initiated = !!exit.reboot_initiated;
  return {
    ...original, uninstall_message: exit.message, uninstall_ok: exit.ok,
    uninstall_review: exit.ok && !initiated && !needsRestart ? receipt : undefined,
    uninstall_status: exit.message===unavailableMessage ? "unknown" : initiated ? "reboot_initiated" : needsRestart ? "reboot_required" : exit.ok ? "ok" : "failed",
    reboot_pending: initiated,
    reboot_gate_persisted: original.reboot_gate_persisted === false ? false : exit.reboot_gate_persisted ?? original.reboot_gate_persisted,
    review_record_failed: exit.review_record_failed || original.review_record_failed,
    errors: exit.ok ? (original.errors ?? []).filter(text => text !== "official uninstaller failed; leftover cleanup skipped") : original.errors,
  };
}

/** Only inspect the original operation. Terminal replies may refresh a
 * list, never launch a second process or start a residual cleanup. */
export function observeVendor(app: InstalledApp, id: number | undefined,
  deliver: (result: OfficialUninstallResult) => void, unavailable?: () => void) {
  if (id === undefined) return;
  // A timed-out vendor is still mutating files. Its own observation
  // releases only this reservation, including on a lost terminal reply.
  const end=space.write();
  const finish=()=>{vendorChanged();end();};
  const target = {...app};
  let delay = 750;
  let failures = 0;
  const read = async () => {
    let observation;
    try {
      observation = await api.inspectCleanupRequest(id, target);
      failures = 0;
    } catch (error) {
      const code = error instanceof Error ? error.message : error;
      if (code === "batch:expired" || ++failures >= 3) {
        finish();
        unavailable?.();
        toast.info(t().batchUnclear);
        return;
      }
    }
    if (observation) {
      if (observation.operation_id !== id) { finish(); unavailable?.(); return; }
      if (observationUnavailable(observation)) {
        space.vendorUnconfirmed();
        finish();
        const unknown={had_command:true,ok:false,message:unavailableMessage};
        notifyUninstall(unknown);
        deliver(unknown);
        return;
      }
      if (observation.late) {
        finish();
        notifyUninstall(observation.late);
        deliver(observation.late);
        return;
      }
    }
    setTimeout(() => void read(), delay);
    delay = Math.min(delay * 2, 5000);
  };
  void read();
}

export function notifyUninstall(result: OfficialUninstallResult) {
  if (result.review_record_failed) toast.error(t().pendingReviewSaveFailed);
  const {kind, message, detail, ttl} = uninstallFeedback(result);
  if (result.message===unavailableMessage) toast.info(message,{sticky:true});
  else if (detail) toast[kind](message,{detail});
  else if (ttl) toast[kind](message,{ttl});
  else toast[kind](message);
}
