import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../lib/api";
import { invoke } from "@tauri-apps/api/core";
import { blocksReadNavigation, acquireUpdateSlot, hasPendingNativeWrites, trackNativeCall, UPDATE_BUSY, withNativeExit } from "../lib/nativeActivity";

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
    for (const command of ["preview_restore_session", "list_installed_apps", "list_local_drives", "list_top_dir_sizes", "list_dir_children", "begin_window_inspection", "close_window_inspection", "list_visible_windows", "pick_window", "window_candidate_icon", "inspect_window_target", "window_folder_references", "window_startup_entries", "compare_installations", "compare_install_inventory", "match_previous_install", "close_inventory", "app_icon_data", "estimate_dir_size_kb", "list_startup_items", "list_services", "list_scheduled_tasks", "verify_cleanup_report", "review_registry_sources", "prepare_batch", "inspect_cleanup_request"]) {
      await expect(trackNativeCall(async () => "apps", command)).resolves.toBe("apps");
    }
    for (const command of ["scan_orphan_leftovers", "take_pending_analyze", "analyze_associations", "begin_association_scan"]) {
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
    expect(acquireUpdateSlot()).not.toBeNull();
    release?.();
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
