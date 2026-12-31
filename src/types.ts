export type InstalledApp = {
  sampleBlocked?: boolean;
  name: string;
  version: string;
  publisher: string;
  install_location: string;
  uninstall_string: string;
  quiet_uninstall_string: string;
  source: string;
  registry_key: string;
  estimated_size_kb: number;
  install_date: string;
  display_icon: string;
};

export type FolderReferenceSource = "installation" | "shortcut" | "service";

export type FolderReferences = {
  references: {
    source: FolderReferenceSource;
    name: string;
    location: string;
    target: string;
    app_source?: string;
  }[];
  incomplete: FolderReferenceSource[];
  omitted: number;
};

export type Evidence = {
  code: string;
  label: string;
  weight: number;
  detail: string;
};

export type CleanupItem = {
  path: string;
  kind: "file" | "dir" | "registry" | "path";
  score: number;
  confidence: "confirmed" | "suspected";
  risk: "low" | "medium" | "high";
  reason: string;
  evidence: Evidence[];
  shared?: boolean;
  /** Hosts a registered Windows service image — keep-class, never default-select. */
  service_bound?: boolean;
  /** Likely user documents/downloads — never auto-select. */
  user_data?: boolean;
  /** Under a user library folder but not the root — confirm only, never default-select. */
  user_library?: boolean;
  /** Best-effort size in KB (file/dir only; null/omitted for registry/path). */
  size_kb?: number | null;
  /** `size_kb` hit a walk bound and is a verified floor — display `>= N`, never as exact. */
  size_capped?: boolean;
  /** Display bucket from backend (programFiles/configFiles/…). */
  bucket?: string | null;
};

export type ScanResult = {
  /** Local review mode. It cannot grant any additional native permissions. */
  forceOnly?: boolean;
  app_name: string;
  scope_revision?: number;
  /** Backend-built `source\0registry_key\0name` identity; absent on synthetic
   * scans (monitor diff / orphan) which fall back to name comparison. */
  app_key?: string;
  items: CleanupItem[];
  /** Stable codes for bounded scans that dropped matches. */
  degraded?: string[];
};

export type ItemDetail = {
  disposition?: "partial" | "unverified";
  scope?: "User" | "Machine";
  path: string;
  kind: string;
  status: string;
  message: string;
};

/**
 * Result of a scoped specialty scan (`scan_installer_caches` / `scan_tool_caches`).
 *
 * `omitted` is the number of rows the backend phase cap dropped — without it the
 * panel implies the list is exhaustive. `degraded` names the roots the scanner
 * could not read, which is what separates "nothing found" from "could not look".
 */
export type ScopedScanResult = {
  /** Excluded by the identity check, independent of scan caps. */
  unverified?: number;
  items: CleanupItem[];
  scope_revision?: number;
  omitted: number;
  degraded: string[];
};

/** Shared completeness contract for bounded read-only scans. */
export type ScanStatus = "complete" | "partial" | "cancelled" | "failed" | "unknown";
export type ScanCompleteness = {
  status: ScanStatus;
  roots_scanned: number;
  failed_roots: string[];
};

export type InstalledAppsSnapshot = {
  sample_exclusions?: string[];
  apps: InstalledApp[];
  completeness: ScanCompleteness;
};

export type InventoryScan<T> = { items: T[]; completeness: ScanCompleteness };

/** Orphan scans report how many candidates exceeded their cap. */
export type InventoryAnchor = { previous: number; entry: InventoryEntry };
export type LeftoverRequest = { id: string; source: "inventory" | "review" };
export type OrphanScanResult = {
  location?: { state: "located"; item_index: number } | { state: "stale" | "no_match" | "occupied" | "incomplete" };
  items: CleanupItem[];
  scope_revision?: number;
  omitted: number;
  completeness: ScanCompleteness;
  cleanup_allowed?: boolean;
};

/** An MSI product whose install directory is gone but whose record remains. */
export type BrokenInstall = {
  retry_stamp?: string | null;
  cleanup?: {path: string; stamp: string}[] | null;
  observing?: boolean;
  app: InstalledApp;
  guid: string;
  reason: string;
};

/** keys removed by the broken-record cleanup, and where the export lives. */
export type BrokenCleanupReport = {
  removed: string[];
  failed: string[];
  backup_dir: string;
};

/** a firewall rule whose App= executable no longer exists. */
export type FirewallRule = {
  value_name: string;
  revision: string;
  rule_name: string;
  app_path: string;
  direction: string;
  action: string;
  protocol: string;
  reason: string;
};
export type FirewallScanResult = { rules: FirewallRule[]; omitted: number; completeness: ScanCompleteness };
export type FirewallCleanupReport = {
  removed: string[];
  failed: string[];
  backup_dir: string;
};

/** Disk-space overview: one directory reparse point (the link, not its target). */
export type JunctionEntry = {
  path: string;
  target: string | null;
  reachable: boolean;
};
export type JunctionScanResult = {
  entries: JunctionEntry[];
  omitted: number;
  degraded_roots: string[];
};

/** Disk-space overview: DISM component-store analysis (read-only). */
export type ComponentStoreAnalysis = {
  cleanup_recommended: boolean | null;
  explorer_size_bytes: number | null;
  actual_size_bytes: number | null;
};

/** Disk-space overview: judgement-table triage (read-only). */
export type TriageClass =
  | "delete_regenerable"
  | "via_dism"
  | "migrate_candidate"
  | "leave"
  | "show_only";
export type TriageEntry = {
  path: string;
  class: TriageClass;
  reason: string;
  size_kb: number | null;
  size_capped: boolean;
};
export type TriageScanResult = { entries: TriageEntry[]; truncated: boolean; anchor_budget_exhausted?: boolean };

/** Disk-space overview: regenerable-layout cleanup (invariant 7, no backup). */
export type RegenerableItem = {
  path: string;
  reason: string;
  size_kb: number;
  size_capped: boolean;
  deletable: boolean;
  block_reason: string | null;
};
export type RegenerableScanResult = {
  items: RegenerableItem[]; omitted: number; resolved_path?: string;
  unverified?: number; rules_stamp?: string;
};
export type RegenerableSkipped = { path: string; message: string };
export type RegenerableCleanupReport = {
  cleaned: string[];
  skipped: RegenerableSkipped[];
  reclaimed_kb: number | null;
  volume_changes?: import("./lib/spaceMeter").VolumeChange[];
};

/** global CLI package inventory (read-only; npm/pnpm/yarn). */
export type CliGlobalItem = {
  manager: string;
  name: string;
  version: string | null;
  path: string;
  size_kb: number;
  size_capped: boolean;
  yarn_direct?: boolean;
  object_id?: string;
};
export type CliGlobalScanResult = {
  items: CliGlobalItem[];
  omitted: number;
  notes: string[];
  completeness: ScanCompleteness;
};
export type NpmCleanupReport = {
  removed: string[];
  failed: string[];
  backup_dir: string;
};

/** junction directory migration (four gated phases). */
export type MigrationPlan = {
  source: string;
  target: string;
  ok: boolean;
  rejections: string[];
  source_kb: number;
  /** the size estimate hit the walk cap: a lower bound, not a confirmed figure */
  source_kb_capped: boolean;
  file_count: number;
  target_free_kb: number;
  /** false when the free-space query failed; the backend refuses the plan then */
  free_space_known: boolean;
  /** Root directory permissions are deferred until copy. */
  root_permissions_pending?: boolean;
};
export type MigrationCopyReport = {
  files: number;
  source_kb: number;
  files_capped: boolean;
  reparse_skipped: string[];
};
export type MigrationCutoverReport = {
  ok: boolean;
  junction: string;
  backup: string;
  rolled_back: boolean;
  error: string | null;
};
export type MigrationFinishReport = {
  notice_paths?: [string, string];
  removed_bak: boolean;
  missing_in_target: string[];
};
export type MigrationRollbackReport = {
  notice_paths?: [string, string];
  ok: boolean;
  message: string | null;
  recovery?: { restored: boolean; backup: string; target: string };
};
export type MigrationState =
  | "absent"
  | "idle"
  | "copy_pending"
  | "copied"
  | "cutover"
  | "finished"
  | "inconsistent"
  | "cleanup_pending"
  | "recovery_pending";

/** A source suggestion is read-only. Recheck the edited pair before offering any action. */
export type MigrationStatus = MigrationState | { source_restored: boolean } | { original_source: string }
  | { reason: "migration_record_store" | "target_migration_unverified" };

/** M4E.2: one install vector of a product family (read-only). */
export type InstallationVector = {
  vector_id: string;
  source: string;
  name: string;
  version: string;
  install_location: string;
  registry_key: string;
  estimated_size_kb: number;
  per_user: boolean;
};
export type ProductFamily = { family: string; vectors: InstallationVector[] };

/** M4E.3: MSI database cross-check diagnosis (read-only). */
export type MsiDiagnosis = {
  hidden?: boolean;
  product_code: string;
  display_name: string;
  install_location: string;
  location_exists: boolean | null;
  has_uninstall_record: boolean;
  has_installer_key: boolean;
  in_msi_db: boolean;
  class: string;
};
export type MsiConsistencyReport = {
  rules_unavailable?: boolean;
  products: MsiDiagnosis[];
  notes: string[];
  completeness: ScanCompleteness;
};

/** M4E.4: CLI residue evidence (read-only; credential values never leave the backend). */
export type CliResidueEntry = {
  manager: string;
  kind: string;
  name: string;
  detail: string;
  redacted: boolean;
};
export type CliResidueReport = {
  entries: CliResidueEntry[];
  completeness: ScanCompleteness;
};

/** M4E.5: shell-association orphan (read-only). */
export type ShellAssocOrphan = {
  class: string;
  key: string;
  exe_path: string;
};
export type ShellAssocOrigin = {
  view:string;key:string;target:string;alternate:string|null;reason:string|null;
  exists:boolean|null;referenced:boolean;
};
type SourceGap = {at:number;reason:string};
export type ShellAssocScanResult = {
  counts?: {missing:number;conflict:number;unknown:number;present:number;used:number};
  details?: {class:string;entry:string;status:string;origins:ShellAssocOrigin[]}[];
  sources?: {kind:string;view:string;enumerated:number;enum_limit:number;targets:number;target_limit:number;
    displayed_by_status?:Record<string,number>;shared_missing?:number;
    shown:number;merged?:number;omitted:number;display_limit:number;stop:SourceGap|null;errors:number;first_error:SourceGap|null}[];
  orphans: ShellAssocOrphan[];
  omitted: number;
  completeness: ScanCompleteness;
};

/** M4E.6: toolchain audit (read-only). */
export type VsInstance = {
  display_name: string;
  installation_path: string;
  installation_version: string;
  product_id: string;
  has_msvc: boolean;
  has_msbuild: boolean;
  has_ide: boolean;
  size_kb: number;
  size_capped: boolean;
};
export type SdkProbe = {
  /** `dotnet` | `rustup` | `java` */
  tool: string;
  present: boolean;
  /** An unreadable search location prevented a definitive negative result. */
  incomplete?: boolean;
  /** Verified path, or empty when no executable was found. No tool is run. */
  detail: string;
};
export type ToolchainAuditResult = {
  vswhere_available: boolean;
  instances: VsInstance[];
  /** Read-only SDK presence probes. Older payloads omit this field. */
  sdks?: SdkProbe[];
  /** Shared Package Cache footprint in KB (lower bound when capped). */
  package_cache_kb: number;
  package_cache_capped: boolean;
  notes: string[];
  completeness: ScanCompleteness;
};
export type ConsumerHit = { root: string; path: string };
export type ConsumerSearchResult = {
  hits: ConsumerHit[];
  omitted: number;
  completeness: ScanCompleteness;
};

/** portable-app candidates (read-only). */
export type PortableCandidate = {
  exe_path: string;
  rule_name: string;
};
export type PortableScanResult = {
  incomplete?: boolean;
  candidates: PortableCandidate[];
  omitted: number;
};

/** processes the Restart Manager reports as holding a path. */
export type LockingProcess = { pid: number; name: string; path?: string; confirmation?: string | null };

/** bounded, read-only registry key matches. */
export type RegistryCheckHit = { key: string; name: string; detail: string };
export type RegistryCoverage = { root: string; scanned: number; state: "complete" | "failed" | "truncated" | "timeout" | "cancelled" };
export type RegistryCheckResult = {
  sources?: RegistryCoverage[];
  hits: RegistryCheckHit[];
  scanned: number;
  truncated: boolean;
  timed_out: boolean;
};

export type CleanupReport = {
  app_name: string;
  /** Stable scan identity; absent on older/synthetic reports. */
  app_key?: string;
  dry_run: boolean;
  uninstall_command: string[];
  uninstall_message: string;
  deleted_planned: number;
  skipped: number;
  errors: string[];
  item_details: ItemDetail[];
};

export type FullCleanupReport = {
  processed?: import("./lib/spaceMeter").Processed | null;
  partial_removal?: boolean;
  uninstall_status?: "not_run" | "skipped" | "observing" | "reboot_required" | "reboot_initiated" | "ok" | "failed" | "unknown";
  backup_cancelled?: boolean;
  report_id?: string;
  app_name: string;
  /** Stable scan identity; absent on older/synthetic reports. */
  app_key?: string;
  dry_run: boolean;
  backup_dir: string;
  /** The backup was published and verified before cleanup continued. */
  backup_verified?: boolean;
  uninstall_ok: boolean;
  uninstall_review?: number;
  uninstall_message: string;
  deleted: number;
  failed: number;
  skipped: number;
  /** Reboot-delayed deletes (not in `deleted`). */
  delayed?: number;
  /** size actually deleted, kept by the gate, and scheduled for reboot. */
  reclaimed_kb?: number;
  kept_kb?: number;
  size_incomplete?: { reclaimed: boolean; kept: boolean; delayed: boolean };
  delayed_kb?: number;
  aborted: boolean;
  /** MSI 1641 / global reboot gate: deletion postponed until restart. */
  reboot_pending?: boolean;
  reboot_gate_persisted?: boolean;
  review_record_failed?: boolean;
  restore_point_ok: boolean;
  restore_point_msg: string;
  history_save_failed?: boolean;
  errors: string[];
  item_details: ItemDetail[];
};

export type OfficialUninstallResult = {
  /** Client-side handle for a pending, read-only follow-up. */
  operation_id?: number;
  ok: boolean;
  message: string;
  had_command: boolean;
  uninstall_review?: number;
  /** MSI 1641: the uninstaller already initiated a restart. */
  reboot_initiated?: boolean;
  /** False when the 1641 gate could not be persisted across a relaunch. */
  reboot_gate_persisted?: boolean;
  review_record_failed?: boolean;
};

export type AiConfigView = {
  /** Native validation of the saved endpoint, model and any required credential. */
  ready?: boolean;
  enabled: boolean;
  provider: string;
  base_url: string;
  model: string;
  allow_cloud_paths: boolean;
  has_api_key: boolean;
};

export type AiExplainOutput = {
  path: string;
  summary: string;
  suggest_check: boolean;
};

export type NlFilter = {
  name_like?: string | null;
  publisher?: string | null;
  size_gt_kb?: number | null;
  installed_after?: string | null;
};

/** Copilot / AI intent actions the UI knows how to plan for. */
export type NlIntentAction = "list" | "analyze";

/**
 * Copilot / AI intent payload (single type for frontend + IPC).
 * The `action` crosses a model boundary, so an unrecognised value must stay representable —
 * `NlIntentAction | (string & {})` keeps literal autocomplete without claiming any string is valid.
 */
export type NlIntent = {
  action: NlIntentAction | (string & {});
  filter: NlFilter;
  include_leftovers: boolean;
  note: string;
};

export type IgnoreSuggestion = {
  kind: string;
  value: string;
  reason: string;
};

export type DirSizeRow = {
  path: string;
  name: string;
  size_kb: number;
  parent: string;
  /** the walk was cut short (budget, depth cap, queue cap, unreadable level) —
   * size is a floor, not a total. A cancelled scan also marks rows this way
   * internally, but a cancelled call rejects before any row reaches the
   * caller, so `capped` only arrives on successful returns. */
  capped?: boolean;
  /** entries actually inspected; with `capped`, the floor was taken here */
  scanned?: number;
  /** a listed root's own total rather than one child directory */
  aggregate?: boolean;
};

/** Drill-down result: the ranked children plus what the list does not show. */
export type DirChildrenResult = {
  rows: DirSizeRow[];
  /** rows the caller will not see: rows dropped by the row cap, including
   * 0-byte floor rows that no longer fit once measured rows filled it. A
   * floor row that does fit appears as a 0-byte row; a level cut by the
   * queue cap is reported through `capped` (its count is unknown). */
  omitted?: number;
  /** the listing is not the whole story: the parent scan was cut short, or a
   * child could not be measured in full (its number is a floor) */
  capped?: boolean;
};

export type HistoryEntry = {
  partial_cache?: { removed: number; reason: string };
  processed?: import("./lib/spaceMeter").Processed;
  /** Persistent record ID, or a snapshot-bound ID for legacy rows. */
  id: string;
  app_name: string;
  deleted: number;
  failed: number;
  skipped: number;
  delayed?: number;
  aborted: boolean;
  dry_run: boolean;
  backup_dir: string;
  created_at: string;
};

export type HistoryRead = { entries: HistoryEntry[]; corrupt_rows: number };

export type ManageStartType = "auto" | "manual" | "disabled" | "other";
export type ManageKind = "startup" | "service" | "task";

export type ManageItem = {
  source_id?: string;
  name: string;
  detail: string;
  location: string;
  enabled: boolean;
  /** Which manage tab this row belongs to (presentation). */
  kind?: ManageKind | null;
  /** Live process/service run state — not the same as enabled/start type. */
  running?: boolean | null;
  /** Service Start type only. */
  start_type?: ManageStartType | null;
  /** Visible label. The name above stays the service ID or full task path. */
  display_name?: string | null;
  display_icon?: string | null;
  app_user_model_id?: string | null;
  system_service?: boolean | null;
  task_action?: { kind: "program"; program: string; script_host: boolean } | { kind: "multiple" } | null;
  last_run?: string | null;
  next_run?: string | null;
  path?: string | null;
};

/** Matches ai.rs ExplainInput (string enums for IPC). */
export type AiExplainInput = {
  path: string;
  kind: string;
  confidence: string;
  risk: string;
  reason: string;
  evidence_labels: string[];
};

/**
 * Request body for `ai_risk_brief` — mirrors `ai.rs::RiskBriefInput`
 * (`#[serde(rename_all = "camelCase")]`).
 *
 * This payload used to be `Record<string, unknown>`, the only IPC body in
 * the project that bypassed the type system, so a Rust-side field rename only
 * surfaced at runtime (the field silently vanished from the JSON and the model
 * got a prompt with a hole in it). `apiContract.test.ts` now parses both sides
 * and fails on drift.
 */
export type RiskBriefRequest = {
  appName: string;
  publisher: string;
  action: string;
  itemCount: number;
  kindCounts: Record<string, number>;
  hasService: boolean;
  hasRunKey: boolean;
  hasSharedHint: boolean;
};

/** Request body for `ai_summarize_report` — mirrors `ai.rs::ReportBriefInput`. */
export type ReportBriefRequest = {
  appName: string;
  deleted: number;
  failed: number;
  skipped: number;
  aborted: boolean;
  backupDir: string;
  restorePointOk: boolean;
  topFailed: string[];
};

export type InventoryEntry = {
  name: string; publisher: string; version: string; location: string;
  source: string; registry_key: string; aliases: string[];
};
export type InventoryChange = {
  kind: "new" | "missing" | "changed" | "information" | "review";
  before: InventoryEntry | null;
  after: InventoryEntry | null;
  version_changed: boolean;
  moved: boolean;
};
export type StartupEntry = {
  id: string | null; label: string; enabled: boolean | null; reason: "missing" | "denied" | "invalid" | null;
};
export type WindowStartup = {
  entries: StartupEntry[]; limited: boolean; missing: number; denied: number; invalid: number; legacy: number;
};
export type StartupOutcome = "verified" | "unchanged" | "changed" | "denied" | "invalid" | "missing" | "unconfirmed";

export type WindowChoice = { id: string; label: string; title: string | null; denied: boolean };
export type WindowListing = { items: WindowChoice[]; omitted: number };
export type WindowTarget = InstallComparisonView & { candidate_id: string; image_path: string };

export type InstallComparisonView = {
  state: "matched" | "ambiguous" | "host_only" | "unregistered" | "unknown";
  app_key: string | null;
  coverage: ScanCompleteness;
  hidden_conflict: boolean;
  unresolved: boolean;
  installs: Array<{ name: string; version: string; publisher: string; source: string; registration: string;
    location: string; relation: "matches" | "other" | "conflict" | "selected" }>;
};

export type InventoryComparison = {
  id: string; state: "first" | "ready" | "different" | "damaged";
  captured_at: number; previous: number | null; path: string;
  coverage: ScanCompleteness; items: InventoryEntry[]; changes: InventoryChange[];
};
export type PreviousMatch = { match: { candidate_id: string } } | "no_match" | "incomplete" | "occupied";
