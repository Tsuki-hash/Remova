import { t } from "../i18n";
import type { OfficialUninstallResult } from "../types";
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

export function notifyUninstall(result: OfficialUninstallResult) {
  if (result.review_record_failed) toast.error(t().pendingReviewSaveFailed);
  const {kind, message, detail, ttl} = uninstallFeedback(result);
  if (detail) toast[kind](message,{detail});
  else if (ttl) toast[kind](message,{ttl});
  else toast[kind](message);
}
