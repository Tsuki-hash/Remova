/** Thin typed wrappers around Tauri invoke — single frontend data layer. */
import { Channel, Resource, invoke as tauriInvoke } from "@tauri-apps/api/core";
import { space, type MeterBatch } from "./spaceMeter";
import { currentLang, t } from "../i18n";
import { toast } from "./toast";
import { trackNativeCall } from "./nativeActivity";
import { watchPendingWrite, vendorChanged } from "./pendingSources";
import {followOperation,observationUnavailable,readOperation,vendorTerminal,watching,unavailable,type Reply as CleanupReply} from "./cleanupObservation";
import { notifyHistoryChanged } from "./historyRevision";
import type { InstallHealth } from "./installHealth";
import type { CachePreview, CacheReport } from "./appCaches";
import type { BackupSession } from "./backupSession";
import type {
  AiConfigView,
  AiExplainInput,
  AiExplainOutput,
  BrokenCleanupReport,
  BrokenInstall,
  CliResidueReport,
  ConsumerSearchResult,
  FirewallCleanupReport,
  FirewallRule,
  FirewallScanResult,
  JunctionScanResult,
  ComponentStoreAnalysis,
  MsiConsistencyReport,
  ProductFamily,
  ShellAssocScanResult,
  TriageScanResult,
  RegenerableScanResult,
  RegenerableCleanupReport,
  CliGlobalScanResult,
  NpmCleanupReport,
  MigrationPlan,
  MigrationCopyReport,
  MigrationCutoverReport,
  MigrationFinishReport,
  MigrationRollbackReport,
  MigrationState,
  MigrationStatus,
  ToolchainAuditResult,
  PortableScanResult,
  CleanupItem,
  CleanupReport,
  DirChildrenResult,
  DirSizeRow,
  FullCleanupReport,
  FolderReferences,
  FolderReferenceSource,
  HistoryEntry,
  HistoryRead,
  IgnoreSuggestion,
  InstalledApp,
  WindowStartup, StartupOutcome,
  WindowChoice, WindowListing, WindowTarget,
  InstallComparisonView,
  InventoryComparison,
  PreviousMatch,
  InventoryScan,
  InstalledAppsSnapshot,
  LockingProcess,
  ManageItem,
  NlIntent,
  OfficialUninstallResult,
  OrphanScanResult,
  RegistryCheckResult,
  ReportBriefRequest,
  RiskBriefRequest,
  ScanResult,
  ScopedScanResult,
} from "../types";

export type CleanupSourceId =
  | "uninstall"
  | "force"
  | "orphan"
  | "monitor"
  | "copilot"
  | "installer"
  | "toolcache";

export type BatchCheck = "ready" | "ignored" | "unverified" | "expired" | "reviewed" | "changed";
export type CopyReport = { folder: string; items: { name: string; state: "saved" | "skipped" | "failed" | "unverified"; reason?: string | null }[] };
export type ConfigGrant = {vendorReview:string} | {batchStamp:string};
export type BatchPreflight = { handoffs?: (string | null)[]; exportable?: boolean[]; account: string; rules: string; stamps: (string | null)[]; states: BatchCheck[] };
export type VendorReview = {
  stamp?: string;
  exportable?: boolean;
  id: string;
  reasons: ("accounts" | "keys" | "connections" | "messages" | "database" | "saves" | "external" | "shared" | "unverified")[];
  locations: string[];
  siblings: { name: string; version: string; source: string; location: string; registration: string }[];
};

export type FullCleanupOptions = {
  vendor_review?: string;
  batch_stamp?: string;
  dry_run: boolean;
  skip_official_uninstall: boolean;
  backup_enabled: boolean;
  /** Gate source: uninstall | orphan | monitor | copilot | installer | toolcache */
  cleanup_source?: CleanupSourceId;
  scope_revision?: number;
  uninstall_review?: number;
  /**
   * Ask Windows for a restore point before deleting. The backend owns the
   * decision when the field is absent (`#[serde(default = "default_true")]`),
   * so every cleanup used to request one with no way to opt out — a request
   * Windows rate-limits to one per 24 hours, which made the (previously
   * undiagnosable) failure look permanent.
   */
  restore_point?: boolean;
};

export type IgnoreLists = { publishers: string[]; names: string[]; paths?: string[] };
export type DiskUsage = { free_gb: number; total_gb: number; drive?: string };
export type DriveInfo = {
  letter: string;
  free_gb: number;
  total_gb: number;
  is_system: boolean;
};
export type MonitorDiff = {
  added_files: string[];
  added_reg_values: string[];
  /** entries beyond the diff caps (honest truncation, backend-filled). */
  files_truncated?: number;
  reg_truncated?: number;
  /** the monitor walk hit its budget/depth cap — the diff may miss entries
   * that never changed; present it as incomplete, not authoritative. */
  walk_degraded?: boolean;
  recovered_read_only?: boolean;
  trial_read_only?: boolean;
  trial_history_save_failed?: boolean;
};
export type InstallMonitorStatus = "idle" | "active" | "recovered" | "unavailable";
export type MonitorEndResult = { diff: MonitorDiff; items: CleanupItem[]; scope_revision?: number };
export type InstallTrialRecord = {
  trial: { id: string; name: string; started_at: number; file_roots: string[]; registry_roots: string[] };
  finished_at: number;
  diff: MonitorDiff;
};
export type AssociationScanProgress = {
  stage: string;
  found: number;
  work?: { completed: number; total: number; unit: "roots" | "folders" };
};
export type BackupMember = { id:string; relative:string; directory:boolean; bytes:number|null };
export type MemberSearchPage = { items: BackupMember[]; page: number; total: number };
export type MemberPage = { items:BackupMember[]; next:string|null };
export type RestorePreview = {
  review_version?: string;
  member_version?: string | null; member_notice?: string | null;
  name: string; files: number; registry: number; path_entries: number;
  path_scopes?: string[];
  existing: number; resumable?: number; unavailable: number;
  manual_file_restore?: boolean;
  files_need_newer_windows?: boolean;
  size_kb?: number | null;
  entries: { target: string; status: "available" | "existing" | "resumable" | "missing" | "blocked" | "unverified"; backup_entry?: string }[];
};

function invoke<T>(command: string, args?: Record<string, unknown>, readOnly = false, onRejection?:()=>void): Promise<T> {
  const changesDisk = !readOnly && (mayChangeDisk.has(command) ||
    (command==="run_full_cleanup" && !(args?.options as FullCleanupOptions|undefined)?.dry_run));
  const call = trackNativeCall(() => {
    if (!changesDisk) return tauriInvoke<T>(command,args);
    const finish=space.write();
    return (async()=>{
      try {return await tauriInvoke<T>(command,args);}
      catch(error){onRejection?.();throw error;}
      finally {finish(); diskChanged();}
    })();
  },command,readOnly);
  return watchPendingWrite(command,call);
}

export type PendingUninstallReview = { review_ref?: string; has_location?: boolean; id: number; name: string; version: string; hidden?: boolean };
export type PendingUninstallReviewStatus = "awaiting_restart" | "installed" | "removed" | "unverified";

export type PendingMigration = {
  source: string;
  target: string;
  state: MigrationState;
  manual_only?: boolean;
  source_restored?: boolean;
  copy_reminder?: string | null;
};
type BrokenInstallInventory = InventoryScan<BrokenInstall> | BrokenInstall[];
type ProductFamilyInventory = (InventoryScan<ProductFamily> & {rules_unavailable?: boolean}) | ProductFamily[];

// A write may change the visible scope, unlock files or start a process even
// when its reply is lost. Retire the observation at dispatch. Read-only modes
// (including a cleanup dry run) leave the observation intact.
const mayChangeDisk = new Set([
  "run_official_uninstall", "restore_session_by_name", "delete_backup_session", "export_config", "retrieve_backup_file",
  "delete_regenerable_layouts", "remove_npm_globals", "manage_yarn_classic",
  "migrate_plan", "migrate_copy", "migrate_cutover", "migrate_finish", "migrate_rollback",
  "apply_ignore_suggestions", "ignore_publisher", "ignore_app_name",
  "unignore_publisher", "unignore_app_name", "unignore_path", "update_install_baseline",
  "delete_cleanup_history", "clear_cleanup_history", "reset_corrupt_uninstall_reviews",
  "dismiss_pending_uninstall_review", "clear_corrupt_reboot_gate", "save_ai_config",
  "set_window_startup_enabled", "set_startup_enabled", "end_locking_process",
  "set_service_start_disabled", "set_service_running", "set_task_enabled",
  "begin_install_monitor", "end_install_monitor", "discard_install_monitor_recovery",
  "delete_firewall_rules", "cleanup_broken_install", "clean_app_cache",
]);

function diskChanged() {
  if (typeof window !== "undefined") window.dispatchEvent(new Event("remova:disk-changed"));
}

/** A panel owns its native reservation until the worker finishes. If it
 * disappears before the ID arrives, cancel the unused reservation as well. */
async function panelRead<T>(signal: AbortSignal | undefined, read: (scanId?: number) => Promise<T>): Promise<T> {
  if (!signal) return read();
  if (signal.aborted) throw new Error("scan:cancelled");
  const scanId = await invoke<number>("begin_association_scan", undefined, true);
  let cancellation: Promise<unknown> | undefined;
  const cancel = () => {
    cancellation ??= invoke<boolean>("cancel_association_scan", { scanId }).catch(() => false);
  };
  try {
    signal.addEventListener("abort", cancel, { once:true });
    if (signal.aborted) throw new Error("scan:cancelled");
    const result = await read(scanId);
    if (signal.aborted) throw new Error("scan:cancelled");
    return result;
  } catch (error) {
    // Also retire a reservation rejected before its worker could claim it.
    cancel();
    throw error;
  } finally {
    signal.removeEventListener("abort", cancel);
  }
}

// Transfer the space reservation before invoke releases its own. A rejected
// IPC can still have produced a history entry and a backup. An operation
// refused before native dispatch has no report and no history to announce.
function recoverReply(app:InstalledApp, id:number, options?:FullCleanupOptions) {
  const release=space.write();
  let notified=false;
  const announce=()=>{if(options&&!notified){notified=true;notifyHistoryChanged();}};
  followOperation(id,()=>api.inspectCleanupRequest(id,app),(state,reply)=>{
    try {
      if(state==="unknown" || state==="terminal")announce();
      if(observationUnavailable(reply))toast.info(t().vendorUnavailable,{sticky:true});
      if(!options)vendorChanged();
      else if(!options.skip_official_uninstall && state==="terminal") {
        const status=reply?.report?.uninstall_status;
        if(reply?.late || (status && status!=="not_run" && status!=="skipped"))vendorTerminal(id);
      }
    } finally {release();}
  },announce);
}

export const api = {
  beginWindowInspection: (opening: string) => invoke<string>("begin_window_inspection", { opening }, true),
  closeWindowInspection: (opening: string, sessionId: string | null) =>
    invoke<void>("close_window_inspection", { opening, sessionId }, true),
  listWindows: (sessionId: string, scanId: number, current?:boolean) =>
    invoke<WindowListing>("list_visible_windows", { sessionId, scanId, ...(current && {current}) }, true),
  pickWindow: (sessionId: string, scanId: number) =>
    invoke<WindowChoice>("pick_window", { sessionId, scanId }, true),
  windowIcon: (sessionId: string, candidateId: string) =>
    invoke<string | null>("window_candidate_icon", { sessionId, candidateId }, true),
  inspectWindow: (sessionId: string, candidateId: string, scanId: number, recheck: boolean) =>
    invoke<WindowTarget>("inspect_window_target", { sessionId, candidateId, scanId, recheck }, true),
  windowStartupEntries: (sessionId: string, candidateId: string, scanId: number) =>
    invoke<WindowStartup>("window_startup_entries", { sessionId, candidateId, scanId }, true),
  setWindowStartupEnabled: (sessionId: string, candidateId: string, entryId: string, enabled: boolean) =>
    invoke<StartupOutcome>("set_window_startup_enabled", { sessionId, candidateId, entryId, enabled }),
  windowReferences: (sessionId: string, candidateId: string, scanId: number) =>
    invoke<FolderReferences>("window_folder_references", { sessionId, candidateId, scanId }, true),
  compareInstallations: (appKey: string, scanId: number) => invoke<InstallComparisonView>("compare_installations", { appKey, scanId }, true),
  compareInventory: (scanId: number) => invoke<InventoryComparison>("compare_install_inventory", { scanId }, true),
  updateBaseline: (comparisonId: string, clear: boolean) => invoke<void>("update_install_baseline", { comparisonId, clear }),
  matchPrevious: (comparisonId: string, rowId: number, scanId: number) =>
    invoke<PreviousMatch>("match_previous_install", { comparisonId, rowId, scanId }, true),
  closeInventory: (comparisonId: string) => invoke<void>("close_inventory", { comparisonId }, true),
  downloadVerifiedUpdate: async (rid: number, version: string, progress: (bytes: number, total?: number) => void) => {
    const channel = new Channel<[number, number | null]>();
    channel.onmessage = ([bytes, total]) => progress(bytes, total ?? undefined);
    const token = await invoke<number>("download_verified_update", { rid, version, progress: channel });
    const payload = new Resource(token);
    return {
      install: () => api.installVerifiedUpdate(token),
      close: () => payload.close(),
    };
  },
  installVerifiedUpdate: (rid: number) => invoke<void>("install_verified_update", { rid }),
  onlineUpdateSupported: () => invoke<boolean>("online_update_supported"),
  setTrayLanguage: (lang: string) => invoke<void>("set_tray_language", { lang }),
  beginCleanupOperation: () => invoke<number>("begin_cleanup_operation"),
  cancelCleanup: (operationId: number) => invoke<boolean>("cancel_cleanup", { operationId }),
  rebootGateStatus: () => invoke<string>("reboot_gate_status"),
  pendingUninstallReviews: () => invoke<PendingUninstallReview[]>("list_pending_uninstall_reviews"),
  checkPendingUninstallReview: (id: number, reviewRef: string | undefined) =>
    invoke<PendingUninstallReviewStatus>("check_pending_uninstall_review", { id, reviewRef }),
  matchPendingInstall: (id: number, reviewRef: string, scanId: number) =>
    invoke<PreviousMatch>("match_pending_install", { id, reviewRef, scanId }, true),
  resetCorruptUninstallReviews: (approved: boolean) =>
    invoke<boolean>("reset_corrupt_uninstall_reviews", { approved }),
  dismissPendingUninstallReview: (id: number, reviewRef: string | undefined) =>
    invoke<void>("dismiss_pending_uninstall_review", { id, reviewRef }),
  // True only when the damaged file was archived. False means no archive was needed.
  clearCorruptRebootGate: () => invoke<boolean>("clear_corrupt_reboot_gate"),
  listApps: () => invoke<InstalledAppsSnapshot>("list_installed_apps"),
  analyze: (app: InstalledApp, scanId?: number, uninstallReview?: number) => invoke<ScanResult>("analyze_associations", { app, scanId,
    ...(uninstallReview !== undefined && { uninstallReview }) }),
  beginAssociationScan: () => invoke<number>("begin_association_scan"),
  cancelAssociationScan: (scanId: number) => invoke<boolean>("cancel_association_scan", { scanId }),
  associationScanProgress: (scanId: number) => invoke<AssociationScanProgress | null>("association_scan_progress", { scanId }),
  dryRun: (
    app: InstalledApp,
    items: CleanupItem[],
    options?: { cleanup_source?: CleanupSourceId; scope_revision?: number; uninstall_review?: number },
  ) => invoke<CleanupReport>("run_cleanup_dry_run", { app, items, cleanupSource: options?.cleanup_source,
    ...(options?.scope_revision !== undefined && { scopeRevision: options.scope_revision }),
    ...(options?.uninstall_review !== undefined && { uninstallReview: options.uninstall_review }) }),
  fullCleanup: async (app: InstalledApp, items: CleanupItem[], options: FullCleanupOptions, operationId?: number) => {
    const id=operationId ?? (options.dry_run ? undefined : await api.beginCleanupOperation());
    try {
      const report = await invoke<FullCleanupReport>("run_full_cleanup",
        {app,items,options,...(id!==undefined && {operationId:id})},false,
        id===undefined?undefined:()=>recoverReply(app,id,options));
      if(report.uninstall_message===unavailable)space.vendorUnconfirmed();
      notifyHistoryChanged();
      return report;
    }catch(error){
      // A caller that reserved an operation owns cancellation of that ID.
      if(operationId===undefined && id!==undefined)void api.cancelCleanup(id).catch(()=>{});
      throw error;
    }
  },
  prepareBatch: (targets: { app: InstalledApp; receipt?: number }[]) =>
    invoke<BatchPreflight>("prepare_batch", { targets }),
  inspectCleanupRequest: (operationId: number, app: InstalledApp) =>
    readOperation(operationId,app,async()=>{
      const reply=await invoke<CleanupReply>("inspect_cleanup_request", { operationId, app });
      if(reply?.operation_id===operationId && observationUnavailable(reply))space.vendorUnconfirmed();
      return reply;
    }),
  previewConfigExport: (app: InstalledApp, grant: ConfigGrant) =>
    invoke<{id:string; name:string; bytes:number}>("preview_config_export", {app,...grant}),
  exportConfig: (previewId:string, selected:string, operationId:string) =>
    invoke<CopyReport>("export_config", {previewId,selected,operationId}),
  scanAppCaches: (app:InstalledApp,signal:AbortSignal)=>panelRead(signal,async scanId=>{
    const preview=await invoke<CachePreview>("scan_app_caches",{app,scanId},true);
    if(signal.aborted) await api.closeAppCache(preview.scope);
    return preview;
  }),
  prepareAppCache: (scope:string,selected:string[],backup:boolean)=>invoke<string>("prepare_app_cache",{scope,selected,backup}),
  closeAppCache: (scope:string):Promise<void>=>invoke<void>("close_app_cache",{scope}),
  cleanAppCache: (token:string,selected:string[],backup:boolean)=>
    invoke<CacheReport>("clean_app_cache",{request:{token,selected,backup}}).finally(notifyHistoryChanged),
  stopAppCache: (token:string)=>invoke<boolean>("stop_app_cache",{token}),
  closeConfigExport: (previewId:string) => invoke<void>("close_config_export", {previewId}),
  cancelCopy: (kind:"config"|"member", operationId:string) => invoke<boolean>("cancel_copy",{kind,operationId}),
  reviewBeforeUninstall: (app: InstalledApp, scanId: number, originalStamp?: string) =>
    invoke<VendorReview>("review_before_uninstall", { app, scanId, ...(originalStamp !== undefined && { originalStamp }) }),
  officialUninstall: async (app: InstalledApp, vendorReview?: string, operationId?: number): Promise<OfficialUninstallResult> => {
    const id = operationId ?? await api.beginCleanupOperation();
    try {
      const result = await invoke<OfficialUninstallResult>("run_official_uninstall",
        { app, ...(vendorReview && { vendorReview }), operationId: id },false,
        operationId===undefined?()=>recoverReply(app,id):undefined);
      if(result.message===unavailable)space.vendorUnconfirmed();
      // Existing batch requests own their observations in the batch session.
      return operationId === undefined && watching(result.message)
        ? { ...result, operation_id: id } : result;
    } catch (error) {
      if (operationId === undefined) void api.cancelCleanup(id).catch(() => {});
      throw error;
    }
  },
  activeReportHistoryId: (reportId: string) => invoke<string | null>("active_report_history_id", { reportId }),
  verifyCleanupReport: (reportId: string, rows: number[], scanId: number) =>
    invoke<{ row: number; state: "removed" | "present" | "unknown" }[]>("verify_cleanup_report", { reportId, rows, scanId }),
  reviewRegistrySources: (reportId: string, sources: string[], scanId: number) =>
    invoke<RegistryCheckResult>("review_registry_sources", { reportId, sources, scanId }),
  closeLeftoverLocator: (candidateId: string) => invoke<void>("close_leftover_locator", { candidateId }, true),
  orphanScan: (scanId?: number, extended?: boolean, candidateId?: string) =>
    invoke<OrphanScanResult | CleanupItem[]>("scan_orphan_leftovers", { scanId, extended, candidateId }),
  /** broken MSI install records (read-only). */
  scanInstallHealth: (signal:AbortSignal,onInventory:(read:InstallHealth)=>void)=>
    panelRead(signal,scanId=>invoke<InstallHealth>("scan_install_health",{scanId,
      onInventory:new Channel<InstallHealth>(read=>{if(!signal.aborted && read.batch===scanId)onInventory(read);})},true)),
  brokenInstalls: () => invoke<BrokenInstallInventory>("scan_broken_installs"),
  /** export then remove a broken record (server re-verifies the record). */
  cleanupBrokenInstall: (record: BrokenInstall) =>
    invoke<BrokenCleanupReport>("cleanup_broken_install", { record }),
  /** orphan firewall rules (read-only). */
  firewallOrphans: () => invoke<FirewallScanResult>("scan_firewall_orphans"),
  /** Disk-space overview: junction ledger under known roots (read-only). */
  junctionLedger: () => invoke<JunctionScanResult>("scan_junction_ledger"),
  /** Disk-space overview: WinSxS analysis via DISM (read-only, elevated). */
  analyzeComponentStore: () => invoke<ComponentStoreAnalysis>("analyze_component_store"),
  auditProfileRoot: () => invoke<string | null>("audit_profile_root"),
  /** Disk-space overview: judgement-table triage of anchored roots (read-only). */
  measureSpace: (signal:AbortSignal) => panelRead(signal,scanId=>invoke<MeterBatch>("measure_space",{scanId})),
  spaceTriage: () => invoke<TriageScanResult>("scan_space_triage"),
  /** Read-only: an optional path narrows the scan to an exact fixed layout. */
  regenerableLayouts: (path?: string, probe?: boolean) => invoke<RegenerableScanResult>("scan_regenerable_layouts", probe ? { path, probe } : { path }),
  /** Delete the contents of regenerable layouts (one-use stamp binds the scanned objects and rules). */
  deleteRegenerableLayouts: (paths: string[], rulesStamp: string) =>
    invoke<RegenerableCleanupReport>("delete_regenerable_layouts", { paths, rulesStamp }),
  /** Global CLI package inventory, npm/pnpm/yarn (read-only). */
  cliGlobals: (scanId?: number, onInventory?: (inventory: CliGlobalScanResult) => void) =>
    invoke<CliGlobalScanResult>("scan_cli_globals", {
      scanId, ...(onInventory && { onInventory: new Channel<CliGlobalScanResult>(onInventory) }),
    }),
  estimateCliGlobalSize: (path: string) =>
    invoke<{ kb: number; capped: boolean }>("estimate_cli_global_size", { path }),
  /** Remove npm global packages (server re-admits; Safety Vault backup first). */
  removeNpmGlobals: (packages: { name: string; path: string; version: string | null; object_id: string }[]) =>
    invoke<NpmCleanupReport>("remove_npm_globals", { packages }),
  manageYarnClassic: (action: { kind: "status" | "restore" | "discard" } | { kind: "remove"; name: string; path: string; object_id: string; version?: string | null }) =>
    invoke<"unavailable" | "ready" | "backup" | "recovery" | "discard_pending">("manage_yarn_classic", { action }, action.kind === "status"),
  /** Junction migration: plan / copy / cutover / finish / rollback. */
  migratePlan: (source: string, target: string, operationId?: number) =>
    invoke<MigrationPlan>("migrate_plan", { source, target, operationId }, operationId === undefined),
  beginMigrateCopy: (source: string, target: string) =>
    invoke<number>("begin_migrate_copy", { source, target }),
  migrateCopy: (operationId: number) =>
    invoke<MigrationCopyReport>("migrate_copy", { operationId }),
  migrateCutover: (source: string, target: string) =>
    invoke<MigrationCutoverReport>("migrate_cutover", { source, target }),
  migrateFinish: (source: string, target: string, confirmed: boolean) =>
    invoke<MigrationFinishReport>("migrate_finish", { source, target, confirmed }),
  migrateRollback: (source: string, target: string) =>
    invoke<MigrationRollbackReport>("migrate_rollback", { source, target }),
  migrateRecover: (source: string, target: string) =>
    invoke<MigrationRollbackReport>("migrate_rollback", { source, target, recoverInterrupted: true }),
  migrateStatus: (source: string, target: string) =>
    invoke<MigrationStatus>("migrate_status", { source, target }),
  pendingMigrations: () => invoke<{ entries: PendingMigration[]; incomplete: boolean }>("list_pending_migrations"),
  dismissMigrationReminder: (source: string, target: string, revision: string) =>
    invoke<void>("dismiss_migration_reminder", { source, target, revision }),
  installVectors: (signal?: AbortSignal) => panelRead(signal, scanId => invoke<ProductFamilyInventory>("scan_install_vectors", { scanId })),
  msiConsistency: (signal?: AbortSignal) => panelRead(signal, scanId => invoke<MsiConsistencyReport>("scan_msi_consistency", { scanId })),
  cliResidue: () => invoke<CliResidueReport>("scan_cli_residue"),
  shellAssocOrphans: (signal?:AbortSignal,progress?:(data:ShellAssocScanResult)=>void) =>
    panelRead(signal,scanId=>invoke<ShellAssocScanResult>("scan_shell_assoc_orphans",{
      scanId,...(progress && {onInventory:new Channel<ShellAssocScanResult>(progress)}),
    })),
  auditToolchains: (signal?: AbortSignal) => panelRead(signal, scanId => invoke<ToolchainAuditResult>("audit_toolchains", { scanId })),
  findProjectConsumers: (roots: string[], signal?: AbortSignal) =>
    panelRead(signal, scanId => invoke<ConsumerSearchResult>("find_project_consumers", { roots, scanId })),
  /** portable-app candidates (read-only cross-reference). */
  portableCandidates: (signal?: AbortSignal) => panelRead(signal, scanId => invoke<PortableScanResult>("scan_portable_candidates", { scanId })),
  cancelMigrateCopy: (operationId: number) => invoke<void>("cancel_migrate_copy", { operationId }),
  /** export then delete rule values (server re-verifies each orphan). */
  deleteFirewallRules: (selections: Pick<FirewallRule, "value_name" | "revision">[]) =>
    invoke<FirewallCleanupReport>("delete_firewall_rules", { selections }),
  /** name the processes holding a path (read-only). */
  diagnoseLockedPath: (path: string) =>
    invoke<LockingProcess[]>("diagnose_locked_path", { path }),
  /** end one confirmed process after server-side image verification. */
  endLockingProcess: (pid: number, expectedPath: string, targetPath: string, confirmation: string) =>
    invoke<void>("end_locking_process", { pid, expectedPath, targetPath, confirmation }),
  /** bounded read-only registry key search. */
  deepRegistryCheck: (appName: string) =>
    invoke<RegistryCheckResult>("deep_registry_check", { appName }),
  scanInstallerCaches: (scanId?: number) => invoke<ScopedScanResult>("scan_installer_caches", { scanId }),
  scanToolCaches: (scanId?: number) => invoke<ScopedScanResult>("scan_tool_caches", { scanId }),
  listLocalDrives: () => invoke<DriveInfo[]>("list_local_drives"),
  diskRadarVolumeId: (drive: string) => invoke<string | null>("disk_radar_volume_id", { drive }),
  listTopDirSizes: (drive?: string, scanId?: number) =>
    invoke<DirSizeRow[]>("list_top_dir_sizes", { drive: drive ?? null, scanId }),
  listDirChildren: (path: string, scanId?: number) => invoke<DirChildrenResult>("list_dir_children", { path, scanId }),
  inspectFolderReferences: (path: string, scanId: number) =>
    invoke<FolderReferences | { checked: FolderReferenceSource[] }>("inspect_folder_references", { path, scanId }),
  pickReferenceFolder: () => invoke<string | null>("pick_reference_folder"),
  isElevated: () => invoke<boolean>("is_elevated"),
  elevateRestart: (approved = false) => invoke("elevate_restart", { approved }),
  openPath: (path: string) => invoke("open_path_in_explorer", { path }),
  checkGithubLatest: () =>
    invoke<{ version: string; url: string; download_url?: string | null; update_assets_available?: boolean;
      channel?: import("./updateCheck").UpdateChannel | null;
      manual_reason?: import("./updateCheck").ManualReason | null } | null>(
      "check_github_latest",
    ),
  getAiConfig: () => invoke<AiConfigView>("get_ai_config"),
  saveAiConfig: (args: {
    enabled: boolean;
    provider: string;
    baseUrl: string;
    model: string;
    allowCloudPaths: boolean;
    apiKey: string | null;
  }) => invoke<AiConfigView>("save_ai_config", args),
  aiRiskBrief: (request: RiskBriefRequest, target: InstalledApp, recipient: import("./modelTarget").NarrativeTarget, monitor?: { scopeRevision?:number; selection: [string,string][] }) =>
    invoke<string | null>("ai_risk_brief", { request, target, recipient, ...monitor, locale: currentLang() }),
  aiExplain: (appName: string, publisher: string, items: AiExplainInput[], target: InstalledApp, recipient: import("./modelTarget").NarrativeTarget, scopeRevision?: number) =>
    invoke<AiExplainOutput[]>("ai_explain_items", { appName, publisher, items, target, recipient, scopeRevision, locale: currentLang() }),
  aiSummarizeReport: (request: ReportBriefRequest, target: InstalledApp, recipient: import("./modelTarget").NarrativeTarget, reportId?: string) =>
    invoke<string | null>("ai_summarize_report", { request, target, recipient, reportId, locale: currentLang() }),
  aiParseIntent: (text: string, appNames: string[], target: import("./modelTarget").ModelTarget) =>
    invoke<NlIntent>("ai_parse_intent", { text, appNames, target, locale: currentLang() }),
  history: (all = false) => invoke<HistoryEntry[] | HistoryRead>("list_cleanup_history", all ? { all } : undefined),
  exportHistoryCsv: () => invoke<string>("export_history_csv"),
  deleteHistory: (ids: string[]) => invoke<number>("delete_cleanup_history", { ids }),
  clearHistory: () => invoke("clear_cleanup_history"),
  backupSessions: () => invoke<BackupSession[]>("list_backup_sessions"),
  listBackupMembers: (version:string,parent:string|undefined,cursor:string|undefined,signal:AbortSignal) =>
    panelRead(signal,scanId=>invoke<MemberPage>("list_backup_members",{version,parent,cursor,scanId})),
  searchBackupMembers: (version: string, query: string, page: number, signal: AbortSignal) =>
    panelRead(signal, scanId => invoke<MemberSearchPage>("search_backup_members", { version, query, page, scanId }, true)),
  closeBackupMembers: (version:string) => invoke<void>("close_backup_members",{version}),
  retrieveBackupFile: (version:string,member:string,operationId:string) =>
    invoke<CopyReport>("retrieve_backup_file",{version,member,operationId}),
  previewRestore: (name: string, operationId: string) =>
    invoke<RestorePreview>("preview_restore_session", { name, operationId }),
  cancelRestorePreview: (operationId: string) => invoke<boolean>("cancel_restore_preview", { operationId }),
  deleteBackupSession: (name: string, expectedStatus: "verified" | "unsealed", reviewVersion: string) =>
    invoke("delete_backup_session", { name, expectedStatus, reviewVersion }),
  restoreSessionByName: (name: string, operationId: string, reviewVersion: string) =>
    invoke<string[]>("restore_session_by_name", { name, operationId, reviewVersion }),
  cancelRestore: (operationId: string) => invoke<boolean>("cancel_restore", { operationId }),
  suggestIgnoreRules: (publisher: string, paths: string[]) =>
    invoke<IgnoreSuggestion[]>("suggest_ignore_rules", { publisher, paths }),
  applyIgnoreSuggestions: (suggestions: IgnoreSuggestion[], expected?: IgnoreLists) =>
    invoke<IgnoreLists>("apply_ignore_suggestions", { suggestions, expected }),
  ignorePublisher: (name: string) => invoke<IgnoreLists>("ignore_publisher", { name }),
  ignoreAppName: (name: string) => invoke<IgnoreLists>("ignore_app_name", { name }),
  unignorePublisher: (name: string) => invoke<IgnoreLists>("unignore_publisher", { name }),
  unignoreAppName: (name: string) => invoke<IgnoreLists>("unignore_app_name", { name }),
  unignorePath: (path: string) => invoke<IgnoreLists>("unignore_path", { path }),
  loadIgnore: () => invoke<IgnoreLists>("load_ignore"),
  ignoredPathFlags: (paths: string[], expected: string[]) =>
    invoke<boolean[]>("ignored_path_flags", { paths, expected }),
  diskUsage: () => invoke<DiskUsage>("disk_usage"),
  beginSizeEstimate: () => invoke("begin_size_estimate"),
  cancelSizeEstimate: () => invoke("cancel_size_estimate"),
  estimateDirSizeKb: (path: string) =>
    invoke<{ kb: number; capped: boolean }>("estimate_dir_size_kb", { path }),
  takePendingAnalyze: () => invoke<string | null>("take_pending_analyze"),
  beginInstallMonitor: (scanId?: number, trialName?: string) => invoke<void>("begin_install_monitor", { scanId, trialName }),
  endInstallMonitor: (scanId?: number) => invoke<MonitorEndResult>("end_install_monitor", { scanId }),
  installTrialRecords: () => invoke<InstallTrialRecord[]>("list_install_trial_records"),
  installMonitorStatus: () => invoke<InstallMonitorStatus>("install_monitor_status"),
  discardInstallMonitorRecovery: () => invoke<void>("discard_install_monitor_recovery"),
  setStartupEnabled: (location: string, enabled: boolean, sourceId?: string) =>
    invoke("set_startup_enabled", { location, enabled, sourceId }),
  setServiceStartDisabled: (name: string, disable: boolean) =>
    invoke("set_service_start_disabled", { name, disable }),
  /** Stop/start a Windows service (not the same as disable start type). */
  setServiceRunning: (name: string, run: boolean) =>
    invoke("set_service_running", { name, run }),
  setTaskEnabled: (name: string, enabled: boolean) =>
    invoke("set_task_enabled", { name, enabled }),
  listStartupItems: (scanId?: number) => invoke<ManageItem[]>("list_startup_items", { scanId }),
  listServices: (scanId?: number) => invoke<ManageItem[]>("list_services", { scanId }),
  listScheduledTasks: (scanId?: number) => invoke<ManageItem[]>("list_scheduled_tasks", { scanId }),
  appIconData: (displayIcon: string | null | undefined, embeddedOnly = false, installedAppKey?: string,
    related?: { path: string; appUserModelId: string }) =>
    invoke<string | null>("app_icon_data", { displayIcon: displayIcon ?? null, embeddedOnly, installedAppKey, related }),
};
