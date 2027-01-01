import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../lib/api";
import { invoke } from "@tauri-apps/api/core";
import { nativeWriteGeneration, blocksReadNavigation, acquireUpdateSlot, hasPendingNativeWrites, trackNativeCall, UPDATE_BUSY, withNativeExit } from "../lib/nativeActivity";

const sample = {name:"Example", version:"1", publisher:"Example", install_location:"", source:"Win32",
  uninstall_string:"", quiet_uninstall_string:"", registry_key:"sample", estimated_size_kb:0, install_date:"", display_icon:""};
const foregroundReads: [string, () => Promise<unknown>][] = [
  ["analyze_associations", () => api.analyze(sample)],
  ["run_cleanup_dry_run", () => api.dryRun(sample, [])],
  ["migrate_status", () => api.migrateStatus("from", "to")],
  ["migrate_plan", () => api.migratePlan("from", "to")],
  ["scan_broken_installs", api.brokenInstalls],
  ["scan_firewall_orphans", api.firewallOrphans],
  ["scan_junction_ledger", api.junctionLedger],
  ["analyze_component_store", api.analyzeComponentStore],
  ["audit_profile_root", api.auditProfileRoot],
  ["scan_space_triage", api.spaceTriage],
  ["scan_regenerable_layouts", api.regenerableLayouts],
  ["scan_cli_globals", api.cliGlobals],
  ["scan_cli_residue", api.cliResidue],
  ["scan_installer_caches", api.scanInstallerCaches],
  ["scan_tool_caches", api.scanToolCaches],
  ["install_monitor_status", api.installMonitorStatus],
  ["diagnose_locked_path", () => api.diagnoseLockedPath("sample")],
  ["deep_registry_check", () => api.deepRegistryCheck("sample")],
  ["suggest_ignore_rules", () => api.suggestIgnoreRules("sample", [])],
  ["match_pending_install", () => api.matchPendingInstall(1, "ref", 2)],
  ["match_previous_install", () => api.matchPrevious("session", 1, 2)],
  ["scan_orphan_leftovers", api.orphanScan],
  ["begin_association_scan", api.beginAssociationScan],
  ["begin_size_estimate", api.beginSizeEstimate],
  ["cancel_size_estimate", api.cancelSizeEstimate],
  ["cancel_restore_preview", () => api.cancelRestorePreview("sample")],
];

it.each(foregroundReads)("keeps navigation free during %s without admitting new work at handoff", async (command, read) => {
  const native = vi.mocked(invoke);
  native.mockClear();
  const generation = nativeWriteGeneration();
  let finish!: () => void;
  native.mockImplementationOnce(() => new Promise(resolve => { finish = () => resolve(null); }));
  const pending = read();
  const release = acquireUpdateSlot();
  const observed = [blocksReadNavigation(), hasPendingNativeWrites(), release === null, nativeWriteGeneration() === generation];
  release?.();
  finish();
  await pending;
  expect(native.mock.calls.map(([name]) => name)).toEqual([command]);
  expect(observed).toEqual([false, false, true, true]);
  native.mockRejectedValueOnce(new Error("read failed"));
  await expect(read()).rejects.toThrow("read failed");
  expect(nativeWriteGeneration()).toBe(generation);
  const update = acquireUpdateSlot();
  expect(update).not.toBeNull();
  try {
    await expect(read()).rejects.toThrow(UPDATE_BUSY);
  } finally { update?.(); }
  await withNativeExit(async () => { await expect(read()).rejects.toThrow(UPDATE_BUSY); });
  expect(native).toHaveBeenCalledTimes(2);
});

it("keeps real operations protected while a status query completes or fails", async () => {
  let resolveRead!: () => void;
  let resolveWrite!: () => void;
  const native = vi.mocked(invoke);
  for (const start of [() => api.beginMigrateCopy("from", "to"), () => api.migratePlan("from", "to", 8),
    () => api.migrateCopy(8), () => api.migrateCutover("from", "to"), () => api.migrateFinish("from", "to", true),
    () => api.migrateRollback("from", "to"), () => api.migrateRecover("from", "to"),
    () => api.discardInstallMonitorRecovery(), () => api.applyIgnoreSuggestions([])]) {
    const generation = nativeWriteGeneration();
    native.mockImplementationOnce(() => new Promise(resolve => { resolveRead = () => resolve("idle"); }))
      .mockImplementationOnce(() => new Promise(resolve => { resolveWrite = () => resolve(null); }));
    const read = api.migrateStatus("from", "to");
    const write = start();
    resolveRead();
    await read;
    const observed = [hasPendingNativeWrites(), blocksReadNavigation(), nativeWriteGeneration() - generation];
    resolveWrite();
    await write;
    expect(observed).toEqual([true, true, 1]);
    expect(hasPendingNativeWrites()).toBe(false);
  }
});

it("reserves the last quit step and releases it when closing fails", async () => {
  await expect(withNativeExit(async () => {
    expect(acquireUpdateSlot()).toBeNull();
    await expect(trackNativeCall(async () => 1, "run_full_cleanup")).rejects.toThrow(UPDATE_BUSY);
    await expect(trackNativeCall(async () => 2, "list_services")).resolves.toBe(2);
    throw new Error("window still open");
  })).rejects.toThrow("window still open");
  await expect(trackNativeCall(async () => 3, "run_full_cleanup")).resolves.toBe(3);
});

it.each(["scan_install_vectors", "scan_msi_consistency", "scan_shell_assoc_orphans", "audit_toolchains", "find_project_consumers", "scan_portable_candidates"])("does not hold navigation while reading %s", async command => {
  let end!: () => void;
  const pending = trackNativeCall(() => new Promise<void>(resolve => { end = resolve; }), command);
  const observed = [blocksReadNavigation(), hasPendingNativeWrites(), acquireUpdateSlot() === null];
  end();
  await pending;
  expect(observed).toEqual([false, false, true]);
});

it("keeps navigation available throughout a pending read reservation", async () => {
  const native = vi.mocked(invoke);
  let issue!: () => void;
  native.mockImplementationOnce(() => new Promise(resolve => { issue = () => resolve(45); }));
  const pending = new AbortController();
  const request = api.findProjectConsumers(["D:/fixture"],pending.signal);
  const before = [blocksReadNavigation(),hasPendingNativeWrites(), acquireUpdateSlot() === null];
  pending.abort();
  const after = [blocksReadNavigation(),hasPendingNativeWrites(), acquireUpdateSlot() === null];
  issue();
  await expect(request).rejects.toThrow("scan:cancelled");
  expect(before).toEqual([false, false, true]);
  expect(after).toEqual([false, false, true]);
  const release = acquireUpdateSlot();
  expect(release).not.toBeNull();
  try {
    await expect(api.findProjectConsumers(["D:/fixture"], new AbortController().signal)).rejects.toThrow(UPDATE_BUSY);
  } finally {
    release?.();
  }
  await withNativeExit(async () => {
    await expect(api.auditToolchains(new AbortController().signal)).rejects.toThrow(UPDATE_BUSY);
  });
});

it("cancels the exact native read on abandonment, even during reservation", async () => {
  const native = vi.mocked(invoke);
  native.mockClear();
  const pending = new AbortController();
  let issue!: () => void;
  native.mockImplementationOnce(() => new Promise(resolve => { issue = () => resolve(91); }));
  const request = api.findProjectConsumers(["D:/fixture"], pending.signal);
  pending.abort();
  issue();
  await expect(request).rejects.toThrow("scan:cancelled");
  expect(native.mock.calls.map(([command]) => command)).toEqual(["begin_association_scan", "cancel_association_scan"]);
  expect(native).toHaveBeenLastCalledWith("cancel_association_scan", {scanId:91});
  native.mockClear();
  let finish!: () => void;
  native.mockResolvedValueOnce(92).mockImplementationOnce(() => new Promise(resolve => { finish=() => resolve({ hits:[] }); }));
  const active = new AbortController();
  const read = api.findProjectConsumers(["D:/fixture"], active.signal);
  await vi.waitFor(() => expect(native).toHaveBeenCalledWith("find_project_consumers", { roots:["D:/fixture"], scanId:92 }));
  active.abort();
  expect(native).toHaveBeenLastCalledWith("cancel_association_scan", {scanId:92});
  finish();
  await expect(read).rejects.toThrow("scan:cancelled");
  expect(native.mock.calls.filter(([command])=>command==="cancel_association_scan")).toHaveLength(1);
});

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => "ready") }));

afterEach(() => {
  // release the slot even if an assertion fired
  vi.resetModules();
});

describe("update slot vs read-only commands", () => {
  it("tracks critical writes through rejection and keeps read-only calls distinct", async () => {
    let finish!: () => void;
    const read = trackNativeCall(() => new Promise<void>(resolve => { finish = resolve; }), "disk_usage");
    expect(hasPendingNativeWrites()).toBe(false);
    finish(); await read;
    let reject!: (error: Error) => void;
    const write = trackNativeCall(() => new Promise<void>((_, no) => { reject = no; }), "restore_session_by_name");
    expect(hasPendingNativeWrites()).toBe(true);
    const failed = expect(write).rejects.toThrow("failed");
    reject(new Error("failed")); await failed;
    expect(hasPendingNativeWrites()).toBe(false);
    const release = acquireUpdateSlot();
    try { expect(hasPendingNativeWrites()).toBe(true); } finally { release?.(); }
    expect(hasPendingNativeWrites()).toBe(false);
  });
  it("lets read-only commands through while mutating ones see update:busy", async () => {
    const release = acquireUpdateSlot();
    expect(release).not.toBeNull();
    for (const command of ["preview_restore_session", "list_installed_apps", "list_local_drives", "list_top_dir_sizes", "list_dir_children", "begin_window_inspection", "close_window_inspection", "list_visible_windows", "pick_window", "window_candidate_icon", "inspect_window_target", "window_folder_references", "window_startup_entries", "compare_installations", "compare_install_inventory", "close_leftover_locator", "close_inventory", "app_icon_data", "estimate_dir_size_kb", "list_startup_items", "list_services", "list_scheduled_tasks", "verify_cleanup_report", "review_registry_sources", "prepare_batch", "inspect_cleanup_request"]) {
      await expect(trackNativeCall(async () => "apps", command)).resolves.toBe("apps");
    }
    for (const command of ["search_backup_members", "match_pending_install", "match_previous_install", "scan_orphan_leftovers", "take_pending_analyze", "analyze_associations", "begin_association_scan"]) {
      await expect(trackNativeCall(async () => 1, command)).rejects.toThrow(UPDATE_BUSY);
    }
    await expect(trackNativeCall(async () => 1, "delete_cleanup_history")).rejects.toThrow(UPDATE_BUSY);
    for (const command of ["cancel_association_scan", "association_scan_progress"]) {
      await expect(trackNativeCall(async () => 1, command)).resolves.toBe(1);
    }
    await expect(trackNativeCall(async () => 1)).rejects.toThrow(UPDATE_BUSY);
    release?.();
    await expect(trackNativeCall(async () => 1, "delete_cleanup_history")).resolves.toBe(1);
  });

  it("keeps Yarn status and CLI sizing available through the IPC wrapper during an update", async () => {
    const release = acquireUpdateSlot();
    expect(release).not.toBeNull();
    try {
      vi.mocked(invoke).mockClear();
      await api.manageYarnClassic({ kind: "status" });
      await api.estimateCliGlobalSize("C:\\npm\\node_modules\\tool");
      await expect(api.manageYarnClassic({ kind: "remove", name: "tool", path: "C:\\Yarn\\node_modules\\tool", object_id: "fixture" })).rejects.toThrow(UPDATE_BUSY);
      await expect(api.manageYarnClassic({ kind: "restore" })).rejects.toThrow(UPDATE_BUSY);
      await expect(api.manageYarnClassic({ kind: "discard" })).rejects.toThrow(UPDATE_BUSY);
      await expect(api.resetCorruptUninstallReviews(true)).rejects.toThrow(UPDATE_BUSY);
      expect(vi.mocked(invoke).mock.calls.map(([command]) => command)).toEqual([
        "manage_yarn_classic", "estimate_cli_global_size",
      ]);
    } finally {
      release?.();
    }
    await expect(api.manageYarnClassic({ kind: "restore" })).resolves.toBe("ready");
  });

  it("refuses a second slot while one is held or calls are active", async () => {
    const release = acquireUpdateSlot();
    expect(acquireUpdateSlot()).toBeNull();
    release?.();
    const next = acquireUpdateSlot();
    try {
      expect(next).not.toBeNull();
      // A late cleanup from the old owner must not release its successor.
      release?.();
      expect(acquireUpdateSlot()).toBeNull();
    } finally { next?.(); }
  });
});

it("each read-only panel owns its reservation and releases failed dispatches", async () => {
  const native = vi.mocked(invoke);
  for (const [command, read] of [
    ["scan_install_vectors", api.installVectors],
    ["scan_msi_consistency", api.msiConsistency],
    ["scan_shell_assoc_orphans", api.shellAssocOrphans],
    ["audit_toolchains", api.auditToolchains],
    ["scan_portable_candidates", api.portableCandidates],
  ] as const) {
    native.mockClear();
    native.mockResolvedValueOnce(63).mockResolvedValueOnce({ complete: true });
    const finished = new AbortController();
    await read(finished.signal);
    finished.abort();
    expect(native.mock.calls.map(([name])=>name)).toEqual(["begin_association_scan", command]);
    expect(native).toHaveBeenLastCalledWith(command, {scanId:63});
    native.mockResolvedValueOnce(64).mockRejectedValueOnce(new Error("dispatch failed"));
    await expect(read(new AbortController().signal)).rejects.toThrow("dispatch failed");
    expect(native).toHaveBeenLastCalledWith("cancel_association_scan", {scanId:64});
  }
});

it("reserves a cancellable search and keeps update handoff blocked until its native reply", async () => {
  const native = vi.mocked(invoke);
  native.mockClear();
  let finish!: () => void;
  native.mockResolvedValueOnce(76).mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({ items: [], total: 0, page: 0 });
  })).mockResolvedValueOnce(true);
  const owner = new AbortController();
  const search = api.searchBackupMembers("version", "sample", 0, owner.signal);
  await vi.waitFor(() => expect(native).toHaveBeenCalledWith("search_backup_members",
    { scanId: 76, version: "version", query: "sample", page: 0 }));
  expect(acquireUpdateSlot()).toBeNull();
  expect(hasPendingNativeWrites()).toBe(false);
  owner.abort();
  expect(native).toHaveBeenLastCalledWith("cancel_association_scan", { scanId: 76 });
  finish();
  await expect(search).rejects.toThrow("scan:cancelled");
  const release = acquireUpdateSlot();
  expect(release).not.toBeNull();
  release?.();
});
