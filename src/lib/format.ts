/** Shared display helpers for app rows and reports. */
import { t } from "../i18n";
import { backendErrorText, NPM_BACKUP_FAILURE_PREFIX } from "./backendText";

export function prettyPublisher(raw: string): string {
  const s = (raw || "").trim();
  if (!s || s === "—") return "—";
  if (/^CN=/i.test(s) || s.includes(", O=") || s.includes(",OU=")) {
    const cn = /CN=([^,]+)/i.exec(s)?.[1]?.trim();
    if (cn && !/^[0-9a-f-]{20,}$/i.test(cn) && cn.length <= 48) return cn;
    return t().signedPackage || "Signed package";
  }
  return s.length > 42 ? `${s.slice(0, 40)}…` : s;
}

export function prettyAppName(name: string, source: string): string {
  if(source==="Monitor")return t().monitorDiff;
  if(source==="Orphan")return t().orphanScan;
  const n = (name || "").trim();
  if (!n) return "—";
  if (source === "Store" && /^[0-9a-f]{6,}(\.[0-9a-f]+)+$/i.test(n)) {
    return `${t().sourceStore || "Microsoft Store"} · ${n.slice(0, 8)}…`;
  }
  return n;
}

export function shortPath(p: string): string {
  const s = p || "";
  if (s.length <= 48) return s;
  return `${s.slice(0, 20)}…${s.slice(-20)}`;
}

/** Canonical size formatter — i18n re-exports this for compatibility. */
export function formatSize(kb: number): string {
  if (!kb || kb <= 0) return "—";
  if (kb < 1024) return `${kb} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb.toFixed(1)} MB`;
  return `${(mb / 1024).toFixed(2)} GB`;
}

/** Beginner-facing label for registry/store source codes. */
export function sourceLabel(source: string, L: { sourceHkcu: string; sourceHklm64: string; sourceHklm32: string; sourceStore: string }): string {
  switch (source) {
    case "HKCU":
      return L.sourceHkcu;
    case "HKLM64":
      return L.sourceHklm64;
    case "HKLM32":
      return L.sourceHklm32;
    case "Store":
      return L.sourceStore;
    default:
      return source;
  }
}

export type ErrorContext = "analyze" | "cleanup" | "elevate" | "invoke";

/**
 * RemovaError IPC uses `code::message`. Only known domain prefixes qualify,
 * so strings like `PACKAGED::HKLM\...::Evil` or `error: foo::bar` are not misparsed.
 */
const IPC_CODE_PREFIXES = [
  "safety:",
  "manage:",
  "backup:",
  "restore:",
  "path:",
  "exec:",
  "ai:",
] as const;

function isKnownIpcCode(code: string): boolean {
  return IPC_CODE_PREFIXES.some((p) => code.startsWith(p));
}

export function diagnosticReason(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function manualUpdateMessage(reason?: import("./updateCheck").ManualReason) {
  const L = t();
  switch (reason) {
    case "type": return L.updateManualOnlyType;
    case "rate_limited": return L.versionRateLimited;
    case "elevated": return L.updateReopenNormally;
    case "registration": return L.updateOriginalInstall;
    case "assets": return L.updateAssetsUnavailable;
    default: return L.updateManualOnlyEnvironment;
  }
}

/** Stable backend error codes → user-facing text. */
export function formatError(e: unknown, ctx: ErrorContext = "invoke"): string {
  const L = t();
  const raw = diagnosticReason(e);
  if (raw === "cleanup:interrupted") return L.writerInterrupted;
  // update:* tokens from the update slot and the update commands — the single
  // token table (installUpdate.updateErrorMessage delegates here).
  if (raw === "ai:recipient_changed") return L.aiRecipientChanged;
  if (raw === "ai:filter_target_changed") return L.filterTargetChanged;
  if (raw === "cache:rescan") return L.specialtyCleanupRescan;
  if (raw === "migrate:reminder_changed") return L.pendingMoveChanged;
  if (raw === "migrate:reminder_save_failed") return L.pendingMoveSaveFailed;
  if (raw === "ignore:changed") return L.ignoreSuggestionsChanged;
  if (raw === "inventory:rules") return L.inventoryRules;
  if (raw === "restore:changed") return L.memberStale;
  if (raw === "batch:item_changed") return L.batchItemChanged;
  if (raw === "update:busy" || raw === "scan:busy" || raw === "too many cleanup requests") return L.taskBusy;
  if (raw === "update:manual_only_type") return L.updateManualOnlyType;
  if (raw === "update:manual_only_env") return L.updateManualOnlyEnvironment;
  if (raw === "update:download_failed") return L.updateDownloadFailed;
  if (raw === "update:verification_failed") return L.updateVerificationFailed;
  if (raw === "update:portable_failed") return L.updatePortableFailed;
  if (raw === "update:launch_failed") return L.updateLaunchFailed;
  if (raw === "update:version_changed") return L.versionChanged;
  if (raw === "update:network") return L.versionNetwork;
  if (raw === "update:assets") return L.updateAssetsUnavailable;
  if (raw === "update:rate_limited") return L.versionRateLimited;
  if (raw.startsWith("update:")) return L.versionCheckFailed;
  // Corrupt-gate repair: "nothing to repair" and "the rename was blocked" must
  // not collapse into the generic invoke-failed text.
  if (raw === "reboot:gate_not_corrupt") return L.rebootGateNotCorrupt;
  if (raw === "reboot:gate_too_large") return L.rebootGateTooLarge;
  if (raw === "reboot:gate_rename_failed") return L.rebootGateRenameFailed;
  if (raw === "ai:endpoint_userinfo") return L.aiErrEndpointUserInfo;
  if (raw === "ai:endpoint_query_or_fragment" || raw.endsWith("::ai:endpoint_query_or_fragment")) {
    return L.aiErrEndpointQueryOrFragment;
  }
  if (/^ai:config_(?:dir_unavailable|read_failed|write_failed)(?:::|$)/.test(raw)) return L.aiErrConfigStorage;
  // Backup errors may embed the seal code in a per-item failure message.
  if (raw.includes("seal:")) {
    if (raw === NPM_BACKUP_FAILURE_PREFIX + "seal:v2_input_too_large") return L.cliNpmBackupMapTooLarge;
    if (raw.includes("requires_admin")) return L.errSealAdmin;
    if (raw.includes("seal:legacy_manual_restore_only")) return L.errSealLegacy;
    if (raw.includes("seal:file_manifest_too_large")) return L.errSealManifestTooLarge;
    if (raw.includes("seal:file_manifest_")) return L.errSealManifestInvalid;
    return L.errSealInvalid;
  }
  const elev = raw.match(/^elevate:(denied|cancelled|not_found|failed):(\d+)/);
  if (elev) {
    const kind = elev[1];
    const code = Number(elev[2]);
    if (kind === "denied") return L.errElevateDenied;
    if (kind === "cancelled") return L.errElevateCancelled;
    if (kind === "not_found") return L.errElevateNotFound;
    return L.errElevateFailed(code);
  }
  // RemovaError IPC: `code::message` — code must be a known domain prefix.
  const ipc = raw.trim().split("::");
  const head = ipc[0];
  if (head !== undefined && ipc.length >= 2 && isKnownIpcCode(head.toLowerCase().trim())) {
    const code = head.toLowerCase();
    const name = ipc.slice(1).join("::").trim();
    if (code === "manage:protected" || code === "manage:protected_registry") {
      return name ? L.errServiceProtectedNamed(name) : L.errServiceProtected;
    }
    if (code === "manage:startup_changed") return L.wsChanged;
    if (code === "manage:startup_conflict") return L.startupFileConflict;
    if (code === "manage:bad_name") {
      return L.errServiceKey(name || "?");
    }
    if (code === "manage:runonce_no_disable") return L.manageRunOnceNoDisable;
    if (code === "manage:policy_run_no_disable") return L.managePolicyRunNoDisable;
    if (code === "safety:protected") {
      return name ? L.errPathProtectedNamed(name) : L.errPathProtected;
    }
    if (
      code === "backup:failed" ||
      code === "restore:failed" ||
      code.startsWith("backup:") ||
      code.startsWith("restore:") ||
      code.startsWith("path:") ||
      code.startsWith("exec:")
    ) {
      return L.errCleanupFailed(name || code);
    }
    if (code.startsWith("ai:")) {
 // backend now passes the underlying cause in the `::` tail —
 // map the common ones to actionable text instead of one generic string.
      const d = name.toLowerCase();
      if (d.includes("api key empty")) return L.aiErrKeyEmpty;
      if (d.includes("model empty")) return L.aiErrModelEmpty;
      if (d.includes("http failed")) return L.aiErrHttp;
      if (d.includes("empty response")) return L.aiErrEmpty;
      if (d.includes("parse failed")) return L.aiErrParse;
      return L.aiFailed;
    }
  }
 // manage:<kind>:<name>
  const mg = raw.trim().match(/^manage:(access_denied|open_failed|write_failed|protected):(.*)$/i);
  if (mg) {
    const kind = mg[1]?.toLowerCase() ?? "";
    const name = mg[2]?.trim() ?? "";
    if (kind === "access_denied") return L.errAccessAdminNamed(name);
    if (kind === "protected") return L.errServiceProtectedNamed(name);
    if (kind === "open_failed" || kind === "write_failed") {
      return L.errServiceKey(name);
    }
  }
 // open_path:* from open_path_in_explorer
  if (raw === "open_path:empty" || raw.startsWith("open_path:empty:")) {
    return L.errOpenPathEmpty;
  }
  if (raw === "open_path:not_found" || raw.startsWith("open_path:not_found:")) {
    return L.errOpenPathMissing;
  }
  if (raw.startsWith("open_path:failed")) {
    return L.errOpenPathFailed;
  }
  if (raw === "open_path:unsafe") {
    return L.errOpenPathUnsafe;
  }
  // Known backend diagnostics are localized before the generic context
  // wrapper, so a refusal does not surface as raw English
  // ("deep analysis failed: elevated HKCU analysis refused").
  const backend = backendErrorText(raw);
  if (backend !== raw) return backend;
  const detail = raw.replace(/^Error:\s*/i, "").trim() || raw;
  const low = detail.toLowerCase();
  if (
    low.includes("os error 2") ||
    low.includes("系统找不到指定的文件") ||
    low.includes("the system cannot find the file")
  ) {
    return L.errOpenPathMissing;
  }
  if (low.includes("critical system service protected") || low.includes("critical service")) {
    return L.errServiceProtected;
  }
 // Legacy / untranslated leftovers
  if (
    low.includes("open service key failed") ||
    low.includes("write start failed") ||
    low.includes("access is denied") ||
    low.includes("拒绝访问")
  ) {
    const name =
      detail.match(/failed\s+(\S+)/i)?.[1] || detail.match(/for\s+(\S+)/i)?.[1] || "";
    return name ? L.errAccessAdminNamed(name) : L.errAccessAdmin;
  }
  if (ctx === "analyze") return L.errAnalyzeFailed(detail);
  if (ctx === "cleanup") return L.errCleanupFailed(detail);
  if (ctx === "elevate") return L.errElevateFailed(0);
  return L.errInvokeFailed(detail);
}

/** True when the backend said this is an elevation / ACL problem. */
export function isAccessDeniedError(e: unknown): boolean {
  const raw = diagnosticReason(e);
  const low = raw.toLowerCase();
  return (
    low.includes("manage:access_denied") ||
    low.includes("open service key failed") ||
    low.includes("access is denied") ||
    low.includes("拒绝访问")
  );
}

export function escapeHtml(s: string): string {
  return String(s ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function historyDate(raw?: string): Date | null {
  if (!raw?.trim()) return null;
  const value = raw.trim();
  const date = /^\d+$/.test(value) ? new Date(Number(value) * 1000) : new Date(value);
  return Number.isFinite(date.getTime()) ? date : null;
}
