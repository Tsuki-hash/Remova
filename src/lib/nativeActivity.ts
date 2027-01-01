// Share an exclusive update slot with every native operation (including restore
// and service management, which do not all use the software page's busyRef).

/** Stable token thrown when the update slot is held — callers and the error
 * formatter both match on this exact string (unified IPC error contract). */
export const UPDATE_BUSY = "update:busy";

/** Read-only commands that stay available while an update is in flight —
 * the shell keeps rendering (app list, disk meter, history) even though
 * every mutating operation is blocked by the update slot. */
const READ_ONLY_COMMANDS = new Set([
  "list_installed_apps",
  "list_pending_uninstall_reviews",
  "list_pending_migrations",
  "list_install_trial_records",
  "check_pending_uninstall_review",
  "cancel_association_scan",
  "association_scan_progress",
  "is_elevated",
  "disk_usage",
  "get_ai_config",
  "load_ignore",
  "ignored_path_flags",
  "list_cleanup_history",
  "list_backup_sessions",
  "preview_restore_session", "list_backup_members", "close_backup_members",
  "cancel_restore", "cancel_copy", "close_config_export",
  "check_github_latest",
  "online_update_supported",
  "list_local_drives",
  "disk_radar_volume_id",
  "list_top_dir_sizes",
  "list_dir_children",
  "inspect_folder_references",
  "begin_window_inspection", "close_window_inspection", "list_visible_windows", "pick_window", "window_candidate_icon", "inspect_window_target", "window_folder_references", "window_startup_entries", "compare_installations", "compare_install_inventory",
  "close_leftover_locator",
  "close_inventory",
  "app_icon_data",
  "estimate_dir_size_kb",
  "estimate_cli_global_size",
  "list_startup_items",
  "scan_install_vectors",
  "scan_msi_consistency", "scan_install_health",
  "scan_shell_assoc_orphans",
  "audit_toolchains",
  "find_project_consumers",
  "scan_portable_candidates",
  "list_services",
  "list_scheduled_tasks",
  "active_report_history_id",
  "verify_cleanup_report",
  "review_registry_sources",
  "prepare_batch",
  "inspect_cleanup_request",
  "review_before_uninstall", "close_app_cache", "stop_app_cache",
]);

// These probes can occupy a worker or update a temporary scan snapshot.
// They must finish before an update starts, and cannot start at handoff.
// Unlike disk writes they do not require a busy-exit prompt or block navigation.
const GUARDED_READS = new Set([
  "search_backup_members", "match_pending_install", "match_previous_install", "begin_association_scan", "analyze_associations", "run_cleanup_dry_run",
  "begin_size_estimate", "cancel_size_estimate", "cancel_restore_preview",
  "migrate_status", "install_monitor_status", "audit_profile_root",
  "scan_junction_ledger", "analyze_component_store", "scan_space_triage", "measure_space",
  "scan_regenerable_layouts", "scan_installer_caches", "scan_tool_caches",
  "scan_broken_installs", "scan_firewall_orphans", "scan_orphan_leftovers",
  "scan_cli_globals", "scan_cli_residue", "diagnose_locked_path",
  "deep_registry_check", "suggest_ignore_rules", "preview_config_export", "scan_app_caches", "prepare_app_cache",
]);

let active = 0;
let writes = 0;
let restartChecks = 0;
let updating = false;
let exiting = false;
let writeGeneration = 0;

export const nativeWriteGeneration = () => writeGeneration;

/** Keep the final window handoff synchronous with respect to new writes. */
export async function withNativeExit(close: () => Promise<void>) {
  if (exiting) throw new Error(UPDATE_BUSY);
  exiting = true;
  try {
    await close();
  } finally {
    exiting = false;
  }
}

export function hasPendingNativeWrites(): boolean {
  return updating || writes > 0;
}

/** A status check can retire a stale record, so it still participates in
 * update/exit exclusion. It need not block opening another read-only view. */
export function blocksReadNavigation(): boolean {
  return updating || exiting || writes > restartChecks;
}

export async function trackNativeCall<T>(
  call: () => Promise<T>,
  command?: string,
  readOnly = false,
): Promise<T> {
  // Planning for a reserved copy is part of that operation. Only a standalone
  // plan is a probe. Unclassified calls retain full write protection.
  const guarded = command === "migrate_plan" ? readOnly : !!command && GUARDED_READS.has(command);
  const writing = !guarded && !readOnly && (!command || !READ_ONLY_COMMANDS.has(command));
  const transfer = command === "download_verified_update" || command === "install_verified_update";
  if (transfer ? (!updating || exiting) : ((updating || exiting) && (writing || guarded))) throw new Error(UPDATE_BUSY);
  active++;
  if (writing) {
    writes++;
    if (command === "reboot_gate_status") restartChecks++;
    writeGeneration++;
  }
  try {
    return await call();
  } finally {
    active--;
    if (writing) {
      writes--;
      if (command === "reboot_gate_status") restartChecks--;
    }
  }
}

export function updateSlotAvailable(): boolean {
  return !updating && !exiting && active === 0;
}

const updateFinished = new Set<() => void>();

/** Resume deferred shell requests if an approved update returns to the app. */
export function onUpdateFinished(listener: () => void) {
  updateFinished.add(listener);
  return () => { updateFinished.delete(listener); };
}

export function acquireUpdateSlot(): (() => void) | null {
  if (!updateSlotAvailable()) return null;
  updating = true;
  writeGeneration++;
  let held = true;
  return () => {
    if (!held) return;
    held = false;
    updating = false;
    updateFinished.forEach(listener => listener());
  };
}
