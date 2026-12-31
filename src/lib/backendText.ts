import { t } from "../i18n";

export const NPM_BACKUP_FAILURE_PREFIX = "backup failed; npm packages kept: ";

export function isNamedStreamRefusal(raw: string) {
  return raw.trimEnd().endsWith("named data streams cannot be backed up or restored");
}

// Only the native status grammar is safe to project. Unknown vendor classes
// may describe private details, so keep just the numeric code in that case.
// A vendor may return an MSI number without having MSI semantics.
const installerClasses = new Map<string,string>([
  ["1602","user_cancelled"], ["1603","fatal_or_source_missing"],
  ["1605","product_absent"], ["1610","config_corrupt"],
  ["1612","install_source_missing"], ["1614","product_not_installed"],
  ["1618","another_install_running"],
]);

export function uninstallExit(raw: string) {
  const match = /^uninstaller exited with (?:Some\((-?\d{1,10})\)|None)(?: \[([a-z_]+)\])?$/.exec(raw);
  if (!match || match[0] !== raw) return;
  const code = match[1];
  if (code !== undefined && (String(Number(code)) !== code ||
      Number(code) < -2147483648 || Number(code) > 2147483647)) return;
  const cls = code !== undefined && installerClasses.get(code) === match[2] ? match[2] : undefined;
  const value = code === undefined ? "None" : "Some(" + code + ")";
  const message = "uninstaller exited with " + value + (cls ? " [" + cls + "]" : "");
  return {code: code ?? "?", cls, message};
}

export function uninstallWasCancelled(raw: string) {
  return uninstallExit(raw)?.cls === "user_cancelled";
}

export function uninstallNeedsRestart(raw: string) {
  return raw === "uninstall requires reboot before verification" ||
    raw.startsWith("uninstaller finished (reboot required): ");
}

/** Localize backend diagnostics without treating unknown text as success. */
export function backendText(raw: string, context: "cleanup" | "scan" = "cleanup"): string {
  const L = t();
  if (raw === "manage:query_timeout") return L.manageQueryTimeout;
  if (raw === "manage:query_truncated") return L.manageQueryTruncated;
  if (raw === "manage:query_failed") return L.manageQueryFailed;
  if (!raw) return "";
  if (raw === "batch:state") return L.batchBusy;
  if (raw === "batch:partial") return L.batchPartial;
  if (raw === "batch:running") return L.batchPending;
  if (raw === "registry entry missing") return L.reasonPathMissing;
  if (raw === "batch:expired") return L.batchMissing;
  if (raw === "vendor:unavailable") return L.vendorUnavailable;
  if (raw === "vendor:timeout") return L.batchMonitor;
  if (raw === "vendor:wait") return L.batchUnclear;
  if (raw === "personal:identity") return L.reviewIdentity;
  if (raw === "personal:review") return L.reviewNeeded;
  if (raw.includes("partial removal; ownership changed") || raw.includes("partial removal; cleanup interrupted")) return L.partialOwnershipChange;
  if (raw === "personal:changed" || raw === "protected scope changed") return L.reviewChanged;
  if (raw === "personal data check incomplete") return L.reviewUnknown;
  if (raw === "protected personal data") return L.reviewProtected;
  if (raw === "another installation uses this location") return L.reviewShared;
  const buckets: Record<string, string> = { programFiles: L.linkedProgramFiles,
    configFiles: L.linkedConfigFiles, registry: L.linkedRegistry, shortcuts: L.linkedShortcuts,
    startup: L.linkedStartup, other: L.linkedOther,
    // Specialty-scan buckets. These are the values `push_*_item` writes, and a
    // missing entry here means the row silently renders as "no localized
    // description" — which is exactly what happened before.
    updater_cache: L.installerTitle, download_pkg: L.installerTitle,
    dev: L.toolcacheDomainDev, game: L.toolcacheDomainGame, browser: L.toolcacheDomainBrowser };
  if (context === "scan") {
    if (Object.hasOwn(buckets, raw)) return buckets[raw]!;
    const rules: Array<[string, string]> = [["Install location", L.linkedProgramFiles],
      ["Product dir under ", L.linkedProgramFiles], ["Other-drive product folder: ", L.linkedProgramFiles],
      ["Software key: ", L.linkedRegistry], ["Uninstall registry key", L.linkedRegistry],
      ["Shell/Classes leftover: ", L.linkedRegistry], ["CLSID leftover: ", L.linkedRegistry],
      ["Driver leftover: ", L.backendDriver], ["Windows service leftover: ", L.backendService],
      ["Scheduled task leftover: ", L.backendTask], ["App Paths: ", L.backendAppPath],
      ["PATH entry (", L.backendPathEntry], ["Shortcut", L.linkedShortcuts],
      ["TEMP name match", L.backendTempMatch], ["AppData folder matching product name", L.linkedConfigFiles],
      ["WebView2 / Electron cache folder", L.linkedConfigFiles], ["Run startup: ", L.linkedStartup],
      ["installer package", L.installerTitle],
      ["possible installer package", L.installerMaybeTitle],
      ["updater cache", L.installerTitle],
      ["shared tool cache", L.toolcacheSharedTitle],
      ["tool cache (", L.toolcacheTitle], ["Orphan app-like folder", L.orphanScan],
      ["Install monitor: new registry entry", L.linkedRegistry],
      ["Install monitor: cache/log-like path", L.linkedConfigFiles], ["Install monitor: new path", L.monitorDiff],
      ["MuiCache trace", L.muicacheReason], ["Home dot-directory", L.homeDotReason]];
    const rule = rules.find(([prefix]) => raw.startsWith(prefix));
    return rule ? rule[1] : L.backendDetailUnavailable;
  }
  const exact: Record<string, string> = {
    skipped: L.backendOfficialSkipped, "no items": L.backendNoItems,
    "no uninstall string": L.uninstallNoCmd,
    "uninstall registration still present": L.backendUninstallStillRegistered,
    "uninstall registration could not be verified": L.backendUninstallUnverified,
    "uninstall requires reboot before verification": L.backendUninstallRebootBeforeVerify,
    "app is not from the latest scan": L.backendAppStale,
    "app is ignored": L.backendAppIgnored,
    "analysis must run before cleanup": L.backendAnalysisRequired,
    "cleanup object no longer matches the scan; scan again": L.backendCleanupObjectChanged,
    "orphan directory now has an installed owner; scan again": L.backendOrphanOwnerChanged,
    "orphan ownership could not be verified; scan again": L.backendOrphanOwnerUnverified,
    "uninstall command uses a relative executable; refused": L.uninstallRelativeRefused,
    "uninstall command not from latest app scan": L.backendScanExpired,
    "uninstall launch failed": L.backendLaunchFailed, "uninstall wait failed": L.backendWaitFailed,
    "elevated HKCU uninstall refused": L.uninstallElevatedHkcu,
    "elevated HKCU analysis refused": L.elevatedHkcuBlocked,
    "elevated HKCU cleanup refused": L.elevatedHkcuBlocked,
    "backup session failed": L.backendBackupFailed, "backup failed": L.backendBackupFailed,
    "dry-run: official uninstaller not launched": L.backendDryRun,
    "PATH scope unreadable": L.backendPathScopeUnreadable,
    "[dry-run]": L.backendDryRun, "PATH entry removed": L.backendPathRemoved,
    "PATH scope could not be verified against backup; kept": L.backendPathScopeKept,
    "PATH entry removed in backed-up scope; unverified scopes kept": L.backendPathPartlyRemoved,
    "reparse point": L.backendReparse,
    // NtCreateFile can reject a redirected component before metadata is available.
    "relative open NTSTATUS c000050b": L.backendReparse,
    "SRSetRestorePointW failed": L.restorePointFail, "not windows": L.backendUnsupported,
  };
  if (Object.hasOwn(exact, raw)) return exact[raw]!;
  if (isNamedStreamRefusal(raw)) return L.backendBackupNamedStreams;
  if (raw.startsWith("backup source could not be verified: ")) return L.backendBackupSourceUnverified;
  if (raw.startsWith("backup copy could not be verified: ")) return L.backendBackupCopyUnverified;
  if (uninstallNeedsRestart(raw)) return L.backendRebootRequired;
  if (
    raw === "official uninstaller initiated reboot; residual cleanup skipped" ||
    raw === "system reboot pending; residual cleanup postponed"
  )
    return L.backendRebootInitiated;
  if (raw === "system reboot pending; uninstall skipped") return L.backendRebootBlocked;
  if (raw.startsWith("cleanup item not from the latest analysis: ")) {
    return L.backendCleanupItemStale(
      raw.slice("cleanup item not from the latest analysis: ".length),
    );
  }
  if (raw === "cleanup:interrupted") return L.writerInterrupted;
  if (raw === "cleanup cancelled") return L.backendCleanupCancelled;
  if (raw === "cleanup cancelled during backup") return L.backendCleanupCancelledBackup;
  if (raw === "yarn:insufficient_space") return L.cliYarnSpaceLow;
  if (raw === "yarn:space_unavailable") return L.cliYarnSpaceUnknown;
  if (raw === "npm:package_changed" || raw === "yarn:package_changed") return L.cliPackageChanged;
  if (raw === "migrate:cancelled") return L.migrateCancelled;
  if (raw === "migrate:copy_busy") return L.migrateCopyBusy;
  if (raw === "migrate:copy_required") return L.migrateCopyRequired;
  if (raw === "target_not_enough_space") return L.migrateRejNoSpace;
  if (raw === "target_space_unknown") return L.migrateRejSpaceUnknown;
  if (raw === "migration_record_store") return L.migrateRecordStore;
  if (raw === "target_migration_capacity") return L.migrateHistoryFull;
  if (raw === "target_publication_unsupported") return L.migrateRejPublicationUnsupported;
  if (raw === "source_directory_streams_unsupported") return L.migrateRejDirectoryStreams;
  if (raw === "source_efs_unsupported") return L.migrateRejEfs;
  if (raw.startsWith("migrate:copy_conflict: ")) return L.migrateCopyConflict(raw.slice("migrate:copy_conflict: ".length));
  if (raw.startsWith("migrate:rollback_conflict: ")) return L.migrateRollbackConflict(raw.slice("migrate:rollback_conflict: ".length));
  if (raw === "migrate:recovery_refused") return L.migrateRecoveryRefused;
  for (const prefix of ["pre-rename verification failed: ", "migrate:transition_receipt_failed: ", "finish refused: "]) {
    if (!raw.startsWith(prefix)) continue;
    const detail = raw.slice(prefix.length);
    if (detail === "migration_record_store") return L.migrateRecordStore;
    const owner = detail === "target_migration_conflict" ? L.migrateOwnerConflict
      : detail === "target_migration_unverified" ? L.migrateOwnerUnknown
      : detail === "target_migration_capacity" ? L.migrateHistoryFull : undefined;
    if (prefix === "pre-rename verification failed: ") return owner ?? raw;
    if (owner) return L.migrateTransitionReceiptFailed(owner);
    return prefix === "finish refused: " ? L.migrateFinishConflict(detail) : L.migrateTransitionReceiptFailed(detail);
  }
  if (raw.startsWith("not a regenerable layout: ")) {
    return L.backendNotRegenerable(raw.slice("not a regenerable layout: ".length));
  }
  if (raw.startsWith("migration is not in the cutover state")) return L.backendMigrateState;
  if (raw.startsWith(NPM_BACKUP_FAILURE_PREFIX)) return L.backendNpmBackupFailed;
  if (raw.startsWith("package is no longer listed by the fresh scan: ")) {
    return L.backendNpmStale(raw.slice("package is no longer listed by the fresh scan: ".length));
  }
  if (raw === "npm global folder not found") return L.backendNpmNoRoot;
  if (raw.startsWith("not an admitted npm global package: ")) {
    return L.backendNpmNotAdmitted(raw.slice("not an admitted npm global package: ".length));
  }
  if (raw.startsWith("uninstaller finished: ")) return L.uninstallOk;
  if (raw === "uninstall review expired") return L.uninstallReviewExpired;
  if (raw === "uninstall review found an installed application") return L.uninstallReviewInstalled;
  if (raw === "uninstall review could not verify installation") return L.uninstallReviewUnverified;
  if (raw.startsWith("specialty cleanup scan expired") || raw.startsWith("specialty cleanup item not authorized") ||
      raw.startsWith("specialty cleanup object changed")) return L.specialtyCleanupRescan;
  if (raw.startsWith("uninstaller timed out (5m): ")) return L.backendTimeout;
  if (raw.startsWith("uninstaller exited with ")) {
    const { code, cls } = uninstallExit(raw) ?? {code:"?", cls:undefined};
    if (cls === "user_cancelled") return L.uninstallCancelled;
    const reasons: Record<string, string> = {
      product_absent: L.backendExitProductAbsent,
      config_corrupt: L.backendExitConfigCorrupt,
      install_source_missing: L.backendExitSourceMissing,
      another_install_running: L.backendExitAnotherInstall,
      fatal_or_source_missing: L.backendExitFatal,
      product_not_installed: L.backendExitProductAbsent,
    };
    if (cls && Object.hasOwn(reasons, cls)) return L.backendUninstallExitReason(code, reasons[cls]!);
    return L.backendUninstallExit(code);
  }
  if (raw.includes("process image changed")) return L.lockImageChanged;
  if (raw.includes("process no longer holds this path")) return L.lockNoLongerHolds;
  if (raw.includes("process did not exit in time")) return L.lockExitTimeout;
  if (raw.includes("process image is outside the install directory") ||
      raw.includes("process image is not a program under the install directory")) return L.lockOutsideRoot;
  if (raw.includes("path is not from the latest cleanup")) return L.lockTargetStale;
  if (raw === "already absent") return L.firewallAlreadyAbsent;
  if (raw.includes("firewall rule is no longer an orphan")) return L.firewallRuleStale;
  if (raw === "broken:unverified") return L.brokenOwnerUnverified;
  if (raw === "broken:backup_changed") return L.brokenBackupChanged;
  if (raw.includes("broken install record no longer present")) return L.brokenInstallsGone;
  if (raw.startsWith("backup failed for ")) return L.backendBackupFailed;
  if (raw.startsWith("restore point seq=")) return L.restorePointOk;
  if (/^(sc|schtasks) delete .+: ok$/.test(raw)) return L.backendNativeDeleted;
  if (/^(sc|schtasks) delete .+: failed or not found$/.test(raw)) return L.backendNativeDeleteFailed;
  return L.backendDetailUnavailable;
}

/** Localize known backend diagnostics, preserving unknown raw text verbatim. */
export function backendErrorText(raw: string, context: "cleanup" | "scan" = "cleanup"): string {
  const L = t();
  const localized = backendText(raw, context);
  return localized === L.backendDetailUnavailable ? raw : localized;
}
