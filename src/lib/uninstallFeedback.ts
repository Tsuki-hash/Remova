import { t } from "../i18n";
import { api } from "./api";
import { refreshPending } from "./pendingSources";
import type { InstalledApp, OfficialUninstallResult } from "../types";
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

/** Only inspect the original operation. Terminal replies may refresh a
 * list, never launch a second process or start a residual cleanup. */
export function observeVendor(app: InstalledApp, id: number | undefined,
  deliver: (result: OfficialUninstallResult) => void) {
  if (id === undefined) return;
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
        toast.info(t().batchUnclear);
        return;
      }
    }
    if (observation) {
      if (observation.operation_id !== id) return;
      if (observation.late) {
        refreshPending();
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
  if (detail) toast[kind](message,{detail});
  else if (ttl) toast[kind](message,{ttl});
  else toast[kind](message);
}
