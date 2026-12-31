import { uninstallExit } from "./backendText";
import type { FullCleanupReport, ItemDetail } from "../types";

export function hasPartialRemoval(report: FullCleanupReport) {
  return report.partial_removal === true || report.item_details?.some(row =>
    row.disposition === "partial" || row.message === "partial removal; ownership changed" || row.message === "partial removal; cleanup interrupted") === true;
}

export function uninstallStatus(report: FullCleanupReport): NonNullable<FullCleanupReport["uninstall_status"]> {
  if (report.dry_run) return "not_run";
  if (report.uninstall_status) return report.uninstall_status;
  // Legacy reports use stable native result codes. Never infer terminal
  // failure from an arbitrary error string or an aborted cleanup.
  const message = report.uninstall_message ?? "";
  if (message === "vendor:unavailable") return "unknown";
  if (message === "vendor:timeout" || message === "vendor:wait") return "observing";
  if (message === "uninstall requires reboot before verification" || message.startsWith("uninstaller finished (reboot required): ")) return "reboot_required";
  if (message === "official uninstaller initiated reboot; residual cleanup skipped") return "reboot_initiated";
  if (report.uninstall_ok) return "ok";
  if (["skipped", "no items", "no uninstall string"].includes(message)) return "skipped";
  if (report.errors?.includes("official uninstaller failed; leftover cleanup skipped")) return "failed";
  if (message.startsWith("backup failed") || ["cleanup cancelled","backup session failed","system reboot pending; uninstall skipped"].includes(message)) return "not_run";
  return "unknown";
}

/** Only these categories can leave the local diagnostic view. Never echo a native error. */
export function reportReason(message: string) {
  if (!message) return "";
  if (message === "PATH entry removed") return "deleted";
  // Previously persisted reports predate the typed disposition.
  if (/^(?:cannot stat path:|reparse point$)/i.test(message)) return "unverified";
  if (/unexpected type for Path (?:User|Machine)|uninstall registration could not be verified|backup copy could not be verified/i.test(message)) return "unverified";
  if (/PATH scope unreadable|cleanup object no longer matches the scan|backup source could not be verified|orphan ownership could not be verified/i.test(message)) return "unverified";
  if (/^(PATH scope|registry source) could not be verified against backup\b/i.test(message)) return "unverified";
  if (/partial removal; (?:ownership changed|cleanup interrupted)|personal data check incomplete|protected scope changed|personal:changed/i.test(message)) return "unverified";
  if (/personal data|user[ _]data|user[ _]library|sync[ _]conflict|personal:review|用户资料|用户数据/i.test(message)) return "personal_data";
  if (/another installation|shared|service data directory/i.test(message)) return "shared";
  if (/ignored|已忽略|忽略列表/i.test(message)) return "ignored";
  if (/protected path|safety gate|not associated/i.test(message)) return "protected";
  if (/os error (32|33)\b|sharing violation|being used by another process|另一个进程|另一进程/i.test(message)) return "busy";
  if (/read.only attribute|readonly attribute|只读属性/i.test(message)) return "read_only";
  if (/os error 5\b|access is denied|permission denied|拒绝访问/i.test(message)) return "access_denied";
  if (/registry entry missing|path missing|os error (2|3)\b|not found in path/i.test(message)) return "missing";
  if (/reboot|restart required/i.test(message)) return "reboot";
  if (/backup|named data stream/i.test(message)) return "backup";
  if (/cancel/i.test(message)) return "cancelled";
  if (/history/i.test(message)) return "history";
  if (message === "ok" || message === "skipped" || message === "deleted") return message;
  return "unknown";
}

export function detailReason(row: ItemDetail) {
  if (row.disposition || (row.kind === "path" && row.status === "failed")) return "unverified";
  return reportReason(row.message);
}

export function withholdLocation(row: ItemDetail) {
  return ["personal_data", "unverified", "ignored"].includes(detailReason(row));
}

/** Only fixed outcome codes may survive display projection. Never pass
 * through the path appended to a vendor success or restart message. */
export function safeUninstallOutcome(report: FullCleanupReport) {
  const message = report.uninstall_message ?? "";
  const exit = uninstallExit(message);
  if (exit) return exit.message;
  if ([
    "cleanup:interrupted", "cleanup cancelled", "cleanup cancelled during backup", "vendor:timeout", "vendor:wait", "vendor:unavailable",
    "uninstall requires reboot before verification", "system reboot pending; uninstall skipped",
    "system reboot pending; residual cleanup postponed", "official uninstaller initiated reboot; residual cleanup skipped",
    "uninstall registration still present", "uninstall registration could not be verified",
    "uninstall review expired", "uninstall review could not verify installation", "uninstall review found an installed application",
    "uninstall launch failed", "uninstall wait failed", "no uninstall string",
  ].includes(message)) return message;
  switch (uninstallStatus(report)) {
    case "reboot_required": return "uninstaller finished (reboot required): ";
    case "reboot_initiated": return "official uninstaller initiated reboot; residual cleanup skipped";
    case "observing": return "vendor:wait";
    default: return safeDiagnostic(message);
  }
}

export function safeDiagnostic(message: string) {
  if (message === "PATH entry removed" || message === "not found in PATH" ||
      message === "partial removal; ownership changed" || message === "partial removal; cleanup interrupted") return message;
  const reason = reportReason(message);
  return {
    "": "", unknown: "", personal_data: "protected personal data", unverified: "personal data check incomplete",
    ignored: "ignored", shared: "another installation uses this location", protected: "protected path",
    busy: "sharing violation", read_only: "readonly attribute", access_denied: "access is denied",
    missing: "path missing", reboot: "reboot", backup: "backup", cancelled: "cancelled",
    history: "history", ok: "ok", skipped: "skipped", deleted: "deleted",
  }[reason];
}
