// @vitest-environment jsdom
// money-path orchestration — confirm pipeline + busyRef gate.
import { useState } from "react";
import { useAnalyzeFlow } from "../hooks/useAnalyzeFlow";
import { confirmVendor } from "../lib/vendorReview";
import { cleanupItemKey } from "../lib/cleanupPlan";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderHook, act, waitFor } from "@testing-library/react";
import type { FullCleanupReport, InstalledApp, ScanResult } from "../types";
import type { CleanupFlowSetters } from "../hooks/useCleanupHandlers";

const requestConfirmEx = vi.fn();
const fullCleanup = vi.fn();
const analyze = vi.fn();

vi.mock("../lib/vendorReview", () => ({ confirmVendor: vi.fn(async () => "reviewed") }));
vi.mock("../lib/confirm", async load => ({
  ...await load<typeof import("../lib/confirm")>(),
  requestConfirmEx: (...a: unknown[]) => requestConfirmEx(...a),
  requestConfirm: vi.fn(),
}));

vi.mock("../lib/api", () => ({
  api: {
    fullCleanup: (...a: unknown[]) => fullCleanup(...a),
    analyze: (...a: unknown[]) => analyze(...a),
    associationScanProgress: vi.fn(async () => null),
    beginAssociationScan: vi.fn(async () => 1),
    cancelAssociationScan: vi.fn(async () => true),
    aiRiskBrief: vi.fn(),
    verifyLeftovers: vi.fn(async () => []),
    dryRun: vi.fn(),
    prepareBatch: vi.fn(async (targets: unknown[]) => ({states: targets.map(() => "ready"), stamps: targets.map(() => "133900000000000001"), account:"current", rules:"unchanged"})),
    beginCleanupOperation: vi.fn(async () => 51),
    cancelCleanup: vi.fn(async () => true),
  },
}));

vi.mock("../lib/toast", () => ({
  toast: { info: vi.fn(), error: vi.fn(), success: vi.fn() },
}));

vi.mock("../lib/batchEngine", () => ({
  runBatchCleanup: vi.fn(),
}));

const modelSetup = {provider:"ollama", model:"test", base_url:"http://localhost:11434/v1", allow_cloud_paths:false};
import { useCleanupHandlers } from "../hooks/useCleanupHandlers";
import { useAppCoreState } from "../hooks/useAppCoreState";
import { runBatchCleanup } from "../lib/batchEngine";
import { toast } from "../lib/toast";
import { api } from "../lib/api";

const runBatchCleanupMock = vi.mocked(runBatchCleanup);
import { setLang, t } from "../i18n";
import { appKey } from "../lib/appKey";

function app(): InstalledApp {
  return {
    name: "DemoApp",
    version: "1",
    publisher: "P",
    install_location: "C:\\Program Files\\DemoApp",
    uninstall_string: "",
    quiet_uninstall_string: "",
    source: "HKLM64",
    registry_key: "k",
    estimated_size_kb: 0,
    install_date: "",
    display_icon: "",
  };
}

function scan(): ScanResult {
  return {
    app_name: "DemoApp",
    items: [
      {
        path: "C:\\Program Files\\DemoApp\\x",
        kind: "dir",
        score: 90,
        confidence: "confirmed",
        risk: "low",
        reason: "install",
        evidence: [],
        shared: false,
        user_data: false,
      },
    ],
  };
}

function report(partial: Partial<FullCleanupReport> = {}): FullCleanupReport {
  return {
    app_name: "DemoApp",
    dry_run: false,
    backup_dir: "",
    uninstall_ok: true,
    uninstall_message: "",
    deleted: 1,
    failed: 0,
    skipped: 0,
    delayed: 0,
    aborted: false,
    restore_point_ok: false,
    restore_point_msg: "",
    errors: [],
    item_details: [],
    ...partial,
  };
}

const noop = () => {};
const flow: CleanupFlowSetters = {
  setMulti: noop,
  setUninstallReview: noop,
  updateUninstallRescan: noop,
  setAiRisk: noop,
  setReport: noop,
  setAiReportNote: noop,
  setError: noop,
};

function setupForce() {
  const busyRef = { current: false };
  const target = app();
  const hook = renderHook(() => {
    const core = useAppCoreState();
    const [picked, setPicked] = useState(new Set<string>());
    const analysis = useAnalyzeFlow({
      busyRef, apps: [target], goNav: noop, refreshApps: async () => {},
      flow: {
        setSelected: core.setSelected, setScanning: core.setScanning, setScan: core.setScan,
        setReport: core.setReport, setError: core.setError, setSelectedPaths: setPicked,
        setAiNotes: noop, setAiRisk: noop, setIgnoreSuggestions: noop, setUninstallReview: noop,
        updateUninstallRescan: noop, setUninstallingKey: noop, setUninstallStage: noop, setEvidence: noop,
      },
    });
    const cleanup = useCleanupHandlers({
      L: t(), selected: core.selected, scan: core.scan, scanTarget: core.scanTarget, selectedPaths: picked,
      residualFromUninstall: false, useOfficial: core.useOfficial, aiEnabled: false,
      apps: core.apps, multi: core.multi, flow, refreshApps: async () => {}, busyRef,
    });
    return { core, picked, setPicked, ...cleanup, forceClean: () => analysis.analyze(target, { force: true }) };
  });
  return { ...hook, busyRef };
}

function setup(selectedPaths = new Set([cleanupItemKey(scan().items[0]!)]), residual = false, currentScan = scan()) {
  const busyRef = { current: false };
  const hook = renderHook(() =>
    useCleanupHandlers({
      L: t(),
      selected: app(),
      scan: currentScan,
      selectedPaths,
      residualFromUninstall: residual,
      useOfficial: residual,
      aiEnabled: false,
      aiRisk: null,
      apps: [],
      multi: new Set<string>(),
      flow,
      refreshApps: async () => {},
      busyRef,
    }),
  );
  return { ...hook, busyRef };
}

describe("useCleanupHandlers confirm / force pipeline", () => {
  it.each([
    ["uninstall review expired", "expired"],
    ["uninstall review found an installed application", "installed"],
    ["uninstall review could not verify installation", "unverified"],
  ])("invalidates a stale review for dry-run and real cleanup after %s", async (message, phase) => {
    for (const dry of [true, false]) {
      const setScan = vi.fn();
      const setSelectedPaths = vi.fn();
      const updateUninstallRescan = vi.fn();
      const selected = app();
      const currentScan = scan();
      const paths = new Set([cleanupItemKey(currentScan.items[0]!)]);
      const busyRef = { current: false };
      vi.mocked(api.dryRun).mockRejectedValueOnce(new Error(message));
      fullCleanup.mockResolvedValueOnce(report({ aborted: true, uninstall_ok: false, uninstall_message: message }));
      const hook = renderHook(() => useCleanupHandlers({
        L: t(), selected, scan: currentScan, selectedPaths: paths,
        residualFromUninstall: true, uninstallReviewReceipt: 42, useOfficial: false, aiEnabled: false, aiRisk: null,
        apps: [], multi: new Set(), flow: { ...flow, setScan, setSelectedPaths, updateUninstallRescan },
        refreshApps: async () => {}, busyRef,
      }));
      requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
      await act(async () => { if (dry) await hook.result.current.dryRun(); else await hook.result.current.handleCleanupConfirm(); });
      expect(updateUninstallRescan).toHaveBeenCalledWith({ app: selected, receipt: 42, rescan: { phase } });
      expect(setScan).toHaveBeenCalledWith(null);
      expect(setSelectedPaths).toHaveBeenCalledWith(new Set());
      hook.unmount();
      vi.mocked(api.dryRun).mockReset();
      fullCleanup.mockReset();
    }
  });
  it.each(["ai", "confirm"] as const)("discards obsolete cleanup intent while waiting for %s", async stage => {
    const currentScan = scan();
    const first = currentScan.items[0]!;
    const other = { ...first, path: first.path + "-other" };
    currentScan.items.push(other);
    const selected = app();
    const busyRef = { current: false };
    let resolveAi!: (value: string) => void;
    let resolveConfirm!: (value: { ok: boolean; checked: boolean }) => void;
    vi.mocked(api.aiRiskBrief).mockReturnValue(new Promise(resolve => { resolveAi = resolve; }));
    requestConfirmEx.mockReset();
    requestConfirmEx.mockReturnValue(new Promise(resolve => { resolveConfirm = resolve; }));
    fullCleanup.mockClear();
    const hook = renderHook(({ paths }) => useCleanupHandlers({
      L: t(), selected, scan: currentScan, selectedPaths: paths,
      residualFromUninstall: false, useOfficial: true, aiEnabled: stage === "ai", aiRecipient: modelSetup, aiRisk: null,
      apps: [], multi: new Set(), flow, refreshApps: async () => {}, busyRef,
    }), { initialProps: { paths: new Set([cleanupItemKey(first)]) } });
    let pending!: Promise<void>;
    act(() => { pending = stage === "ai" ? hook.result.current.runAiRisk() : hook.result.current.handleCleanupConfirm(); });
    if (stage === "ai") expect(api.aiRiskBrief).toHaveBeenCalled();
    else expect(requestConfirmEx).toHaveBeenCalledTimes(1);
    hook.rerender({ paths: new Set([cleanupItemKey(other)]) });
    await act(async () => {
      if (stage === "ai") resolveAi("risk");
      else resolveConfirm({ ok: true, checked: false });
      await pending;
    });
    expect(fullCleanup).not.toHaveBeenCalled();
    if (stage === "ai") expect(requestConfirmEx).not.toHaveBeenCalled();
    expect(busyRef.current).toBe(false);
    if (stage === "confirm") expect(toast.info).toHaveBeenCalledWith(t().cleanupSelectionChanged);
  });
  it("cancels a reserved cleanup when the confirmed selection changes before dispatch", async () => {
    const data = scan();
    const item = data.items[0]!;
    const busyRef = { current:false };
    let release!: (id:number)=>void;
    vi.mocked(api.beginCleanupOperation).mockReturnValueOnce(new Promise(resolve => {release=resolve;}));
    vi.mocked(api.cancelCleanup).mockClear();
    requestConfirmEx.mockResolvedValue({ok:true,checked:false});
    fullCleanup.mockResolvedValue(report());
    const hook=renderHook(({paths})=>useCleanupHandlers({
      L:t(), selected:app(), scan:data, selectedPaths:paths, residualFromUninstall:false,
      useOfficial:false, aiEnabled:false, apps:[], multi:new Set(), flow, refreshApps:async()=>{}, busyRef,
    }),{initialProps:{paths:new Set([cleanupItemKey(item)])}});
    let pending!: Promise<void>;
    await act(async () => {pending=hook.result.current.handleCleanupConfirm();});
    expect(release).toBeDefined();
    hook.rerender({paths:new Set<string>()});
    await act(async()=>{release(92);await pending;});
    expect(api.cancelCleanup).toHaveBeenCalledWith(92);
    expect(fullCleanup).not.toHaveBeenCalled();
    expect(busyRef.current).toBe(false);
  });

  it.each(["dir", "path"] as const)("previews and executes only the selected %s action at a shared path", async kind => {
    const directory = scan().items[0]!;
    const pathEntry = { ...directory, kind: "path" as const };
    const picked = kind === "dir" ? directory : pathEntry;
    const { result } = setup(new Set([cleanupItemKey(picked)]), false, { ...scan(), items: [directory, pathEntry] });
    vi.mocked(api.dryRun).mockClear();
    fullCleanup.mockClear();
    requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    fullCleanup.mockResolvedValue(report());
    await act(async () => { await result.current.dryRun(); });
    await act(async () => { await result.current.handleCleanupConfirm(); });
    expect(vi.mocked(api.dryRun).mock.calls[0]?.[1]).toEqual([picked]);
    expect(fullCleanup.mock.calls[0]?.[1]).toEqual([picked]);
  });

  it("counts only current scan targets in confirmation and never passes stale selection paths", async () => {
    requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    fullCleanup.mockResolvedValue(report());
    const { result } = setup(new Set([cleanupItemKey(scan().items[0]!), "stale-selection"]));
    await act(async () => { await result.current.handleCleanupConfirm(); });
    expect(requestConfirmEx).toHaveBeenCalledWith(expect.objectContaining({
      message: expect.stringContaining(t().cleanupConfirmOptionalBackup(1, false)),
    }));
    expect(fullCleanup).toHaveBeenCalledWith(app(), scan().items, expect.anything(), 51);
  });

  it("keeps the uninstall state after a 1641 abort and shows an advisory", async () => {
    requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    fullCleanup.mockResolvedValue(
      report({
        aborted: true,
        uninstall_ok: true,
        reboot_pending: true,
        uninstall_message: "system reboot pending",
        deleted: 0,
      }),
    );
    const residualSpy = vi.fn();
    const busyRef = { current: false };
    const hook = renderHook(() =>
      useCleanupHandlers({
        L: t(),
        selected: app(),
        scan: scan(),
        selectedPaths: new Set([cleanupItemKey(scan().items[0]!)]),
        residualFromUninstall: false,
        useOfficial: true,
        aiEnabled: false,
        aiRisk: null,
        apps: [],
        multi: new Set<string>(),
        flow: { ...flow, setUninstallReview: residualSpy },
        refreshApps: async () => {},
        busyRef,
      }),
    );
    await act(async () => { await hook.result.current.handleCleanupConfirm(); });
    expect(residualSpy).toHaveBeenCalledWith({ app: app(), rescan: { phase: "reboot" } });
    expect(toast.info).toHaveBeenCalled();
  });

  it("releases busyRef before starting the post-cleanup rescan", async () => {
    requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    fullCleanup.mockResolvedValue(report({ uninstall_ok: true, deleted: 1 }));
    const busyRef = { current: false };
    let busyAtAfter: boolean | undefined;
    const hook = renderHook(() =>
      useCleanupHandlers({
        L: t(),
        selected: app(),
        scan: scan(),
        selectedPaths: new Set([cleanupItemKey(scan().items[0]!)]),
        residualFromUninstall: false,
        useOfficial: false,
        aiEnabled: false,
        aiRisk: null,
        apps: [],
        multi: new Set<string>(),
        flow,
        refreshApps: async () => {},
        busyRef,
        onAfterCleanup: () => { busyAtAfter = busyRef.current; },
      }),
    );
    await act(async () => { await hook.result.current.handleCleanupConfirm(); });
    await waitFor(() => expect(busyAtAfter).toBeDefined());
    expect(busyAtAfter).toBe(false);
  });

  it("cleans bound residuals after the app disappears and rejects a mismatched target", async () => {
    requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    fullCleanup.mockResolvedValue(report({ uninstall_ok: false }));
    const busyRef = { current: false };
    const hook = renderHook(() => {
      const core = useAppCoreState();
      const cleanup = useCleanupHandlers({
        L: t(), selected: core.selected, scanTarget: core.scanTarget, scan: core.scan,
        selectedPaths: new Set(scan().items.map(cleanupItemKey)),
        residualFromUninstall: true, useOfficial: true, aiEnabled: false,
        apps: core.apps, multi: core.multi, flow, refreshApps: async () => {}, busyRef,
      });
      return { core, cleanup };
    });
    act(() => {
      hook.result.current.core.setSelected(app());
      hook.result.current.core.setScan(scan(), app());
      hook.result.current.core.setApps([]);
    });
    expect(hook.result.current.core.selected).toBeNull();
    await act(async () => { await hook.result.current.cleanup.handleCleanupConfirm(); });
    expect(fullCleanup).toHaveBeenCalledWith(app(), scan().items,
      expect.objectContaining({ skip_official_uninstall: true }), 51);
    fullCleanup.mockClear();
    requestConfirmEx.mockClear();
    act(() => hook.result.current.core.setScan(scan(), { ...app(), name: "Other" }));
    await act(async () => { await hook.result.current.cleanup.handleCleanupConfirm(); });
    expect(requestConfirmEx).not.toHaveBeenCalled();
    expect(fullCleanup).not.toHaveBeenCalled();
  });

  it("never repeats official uninstall during residual cleanup even when the toggle is on", async () => {
    fullCleanup.mockResolvedValue(report());
    requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    const { result } = setup(undefined, true);
    await act(async () => { await result.current.handleCleanupConfirm(); });
    expect(fullCleanup).toHaveBeenCalledWith(expect.anything(), expect.anything(), expect.objectContaining({ skip_official_uninstall: true }), 51);
  });
  beforeEach(() => {
    requestConfirmEx.mockReset();
    fullCleanup.mockReset();
    analyze.mockReset();
  });

  it("names every authorized target and its scope on both cleanup and vendor review", async () => {
    const data=scan();
    const directory=data.items[0]!;
    const path={...directory,kind:"path" as const,reason:"PATH entry (User)"};
    data.items.push(path);
    const {result} = renderHook(()=>useCleanupHandlers({
      L:t(), selected:app(), scan:data, selectedPaths:new Set(data.items.map(cleanupItemKey)),
      residualFromUninstall:false, useOfficial:true, aiEnabled:false, apps:[], multi:new Set<string>(),
      flow, refreshApps:async()=>{},busyRef:{current:false},
    }));
    const approve=vi.mocked(confirmVendor);
    approve.mockClear();
    requestConfirmEx.mockResolvedValue({ok:true,checked:true});
    fullCleanup.mockResolvedValue(report({uninstall_ok:false}));
    await act(async()=> {await result.current.handleCleanupConfirm();});
    const labels=requestConfirmEx.mock.calls[0]![0].targets as string[];
    expect(labels).toEqual([expect.stringContaining(directory.path),expect.stringContaining(path.path)]);
    expect(labels[1]).toContain(t().rvScopeUser);
    expect(new Set(labels).size).toBe(2);
    const joint=approve.mock.calls[0]?.[4];
    expect(typeof joint).toBe("function");
    expect(typeof joint==="function" && joint()).toEqual(labels);
    try {
      setLang("en");
      expect(typeof joint==="function" && joint()[0]).toBe(t().rvDirectory+" · "+directory.path);
    } finally {setLang("zh");}
    expect(fullCleanup.mock.calls[0]?.[1]).toEqual(data.items);
  });

  it("forceClean cancel does not call fullCleanup and frees busyRef", async () => {
    analyze.mockResolvedValue(scan());
    requestConfirmEx.mockResolvedValue({ ok: false, checked: false });
    const { result, busyRef } = setupForce();
    await act(async () => {
      await result.current.forceClean();
    });
    expect(requestConfirmEx).not.toHaveBeenCalled();
    expect(result.current.core.useOfficial).toBe(false);
    expect(result.current.picked.size).toBe(0);
    act(() => result.current.setPicked(new Set(scan().items.map(cleanupItemKey))));
    await act(async () => { await result.current.handleCleanupConfirm(); });
    expect(requestConfirmEx).toHaveBeenCalledTimes(1);
    expect(fullCleanup).not.toHaveBeenCalled();
    expect(busyRef.current).toBe(false);
  });

  it("forceClean confirm runs fullCleanup with backup flag", async () => {
    const data = scan();
    const one = data.items[0]!;
    const two = { ...one, path: one.path + "2" };
    const keep = { ...one, path: one.path + "3", shared: true };
    data.items.push(two, keep);
    data.scope_revision = 37;
    analyze.mockResolvedValue(data);
    requestConfirmEx.mockResolvedValue({ ok: true, checked: true });
    fullCleanup.mockResolvedValue(report());
    const { result, busyRef } = setupForce();
    await act(async () => {
      await result.current.forceClean();
    });
    expect(result.current.core.useOfficial).toBe(false);
    expect(result.current.picked.size).toBe(0);
    expect(fullCleanup).not.toHaveBeenCalled();
    act(() => result.current.setPicked(new Set(data.items.map(cleanupItemKey))));
    act(() => result.current.setPicked(new Set([cleanupItemKey(two), cleanupItemKey(keep)])));
    await act(async () => { await result.current.dryRun(); });
    expect(api.dryRun).toHaveBeenCalledWith(app(),[two],expect.objectContaining({cleanup_source:"force"}));
    await act(async () => { await result.current.handleCleanupConfirm(); });
    expect(requestConfirmEx.mock.calls[0]![0].targets).toEqual([expect.stringContaining(two.path)]);
    const review=requestConfirmEx.mock.calls[0]![0];
    expect(review.message).toContain(t().forceCleanHint);
    expect(review.targetContext).toContain(app().install_location);
    expect(review.retained).toEqual([expect.stringContaining(keep.path)]);
    expect(review.retained[0]).toContain(t().reasonShared);
    expect(fullCleanup).toHaveBeenCalledWith(app(),[two],expect.objectContaining({cleanup_source:"force",scope_revision:37}),51);
    expect(fullCleanup).toHaveBeenCalledTimes(1);
    const opts = fullCleanup.mock.calls[0]![2] as { backup_enabled: boolean; skip_official_uninstall: boolean };
    expect(opts.backup_enabled).toBe(true);
    expect(opts.skip_official_uninstall).toBe(true);
    expect(busyRef.current).toBe(false);
  });

  it("forceClean reentry blocked while busyRef is held", async () => {
    let release!: (v: unknown) => void;
    analyze.mockImplementation(
      () =>
        new Promise((resolve) => {
          release = resolve;
        }),
    );
    requestConfirmEx.mockResolvedValue({ ok: false, checked: false });
    const { result, busyRef } = setupForce();
    let p!: Promise<boolean>;
    act(() => {
      p = result.current.forceClean();
    });
    expect(busyRef.current).toBe(true);
    await waitFor(() => expect(analyze).toHaveBeenCalledTimes(1));
    await act(async () => {
      await result.current.forceClean();
    });
 // Second call no-ops while first is in flight
    expect(analyze).toHaveBeenCalledTimes(1);
    await act(async () => {
      release(scan());
      await p;
    });
    expect(busyRef.current).toBe(false);
  });

  it("dryRun refuses to start when busyRef already held", async () => {
    const { result, busyRef } = setup();
    busyRef.current = true;
    await act(async () => {
      await result.current.dryRun();
    });
 // Guarded entry: stays true and never reaches api.dryRun (not called in mock).
    expect(busyRef.current).toBe(true);
    expect(fullCleanup).not.toHaveBeenCalled();
    expect(analyze).not.toHaveBeenCalled();
  });
});

describe("useCleanupHandlers deep pipeline", () => {
  const mkApp = (n: string): InstalledApp => ({ ...app(), name: n, registry_key: n });

  function setupDeep(
    opts: {
      selectedPaths?: Set<string>;
      apps?: InstalledApp[];
      filtered?: InstalledApp[];
      multi?: Set<string>;
      aiEnabled?: boolean;
    } = {},
  ) {
    const busyRef = { current: false };
    const refreshApps = vi.fn().mockResolvedValue(undefined);
    // One scan instance per operation. A different instance represents a
    // new review and must invalidate a pending handoff.
    const activeScan = scan();
    const flowDeep: CleanupFlowSetters = {
      setMulti: vi.fn(),
      setUninstallReview: noop,
      updateUninstallRescan: noop,
      setAiRisk: noop,
      setReport: vi.fn(),
      setAiReportNote: noop,
      setError: vi.fn(),
    };
    const hook = renderHook(() =>
      useCleanupHandlers({
        L: t(),
        selected: app(),
        scan: activeScan,
        selectedPaths: opts.selectedPaths ?? new Set([cleanupItemKey(activeScan.items[0]!)]),
        residualFromUninstall: false,
        useOfficial: false,
        aiEnabled: opts.aiEnabled ?? false,
        aiRisk: null,
        apps: opts.apps ?? [],
        filtered: opts.filtered,
        multi: opts.multi ?? new Set<string>(),
        flow: flowDeep,
        refreshApps,
        busyRef,
      }),
    );
    return { ...hook, busyRef, refreshApps, flowDeep };
  }

  beforeEach(() => {
    requestConfirmEx.mockReset();
    fullCleanup.mockReset();
    analyze.mockReset();
    runBatchCleanupMock.mockReset();
    vi.mocked(toast.info).mockClear();
    vi.mocked(toast.error).mockClear();
    vi.mocked(toast.success).mockClear();
  });

  it("handleCleanupConfirm cancel frees busy without executing", async () => {
    requestConfirmEx.mockResolvedValue({ ok: false, checked: false });
    const { result, busyRef } = setupDeep();
    await act(async () => {
      await result.current.handleCleanupConfirm();
    });
    expect(requestConfirmEx).toHaveBeenCalledTimes(1);
    expect(fullCleanup).not.toHaveBeenCalled();
    expect(busyRef.current).toBe(false);
  });

  it.each([true, false])("submits cancellation once and reports accepted=%s for the active request", async accepted => {
    requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    let finish!: (report: FullCleanupReport) => void;
    fullCleanup.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
    vi.mocked(api.cancelCleanup).mockReset().mockResolvedValue(accepted);
    const { result } = setupDeep();
    let pending!: Promise<void>;
    await act(async () => { pending = result.current.handleCleanupConfirm(); });
    await waitFor(() => expect(result.current.canCancelCleanup).toBe(true));
    const cancel = result.current.cancelCleanup;
    await act(async () => { cancel(); cancel(); });
    expect(api.cancelCleanup).toHaveBeenCalledExactlyOnceWith(51);
    expect(result.current.canCancelCleanup).toBe(false);
    expect(toast.info).toHaveBeenCalledWith(accepted ? t().cleanupCancelWaiting : t().cleanupCancelTooLate);
    await act(async () => { finish(report({ aborted: true, uninstall_ok: false, deleted: 0 })); await pending; });
  });

  it("allows retry when the cancellation IPC fails", async () => {
    requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    let finish!: (report: FullCleanupReport) => void;
    fullCleanup.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
    vi.mocked(api.cancelCleanup).mockReset().mockRejectedValueOnce(new Error("fixture connection failure")).mockResolvedValue(true);
    const { result } = setupDeep();
    let pending!: Promise<void>;
    await act(async () => { pending = result.current.handleCleanupConfirm(); });
    await waitFor(() => expect(result.current.canCancelCleanup).toBe(true));
    await act(async () => { result.current.cancelCleanup(); });
    expect(result.current.canCancelCleanup).toBe(true);
    await act(async () => { result.current.cancelCleanup(); });
    expect(result.current.canCancelCleanup).toBe(false);
    expect(api.cancelCleanup).toHaveBeenCalledTimes(2);
    await act(async () => { finish(report({ aborted: true, uninstall_ok: false, deleted: 0 })); await pending; });
  });

  it("handleCleanupConfirm confirm executes with the checkbox backup flag", async () => {
    requestConfirmEx.mockResolvedValue({ ok: true, checked: true });
    fullCleanup.mockResolvedValue(report());
    const { result, busyRef, flowDeep } = setupDeep();
    await act(async () => {
      await result.current.handleCleanupConfirm();
    });
    expect(fullCleanup).toHaveBeenCalledTimes(1);
    const opts = fullCleanup.mock.calls[0]![2] as { backup_enabled: boolean };
    expect(opts.backup_enabled).toBe(true);
    expect(flowDeep.setReport).toHaveBeenCalled();
    expect(busyRef.current).toBe(false);
  });

  it("opens local confirmation with zero model requests and never waits for a pending brief", async () => {
    const ai = vi.mocked(api.aiRiskBrief);
    ai.mockReset();
    requestConfirmEx.mockResolvedValue({ok:false,checked:false});
    const data = scan();
    const setAiRisk = vi.fn();
    const hook = renderHook(({ revision, enabled }) => useCleanupHandlers({
      L:t(), selected:app(), scan:data, selectedPaths:new Set([cleanupItemKey(data.items[0]!)]),
      residualFromUninstall:false, useOfficial:true, aiEnabled:enabled, aiRecipient:modelSetup, aiRevision:revision, aiRisk:null,
      apps:[], multi:new Set(), flow:{...flow,setAiRisk}, refreshApps:async () => {}, busyRef:{current:false},
    }), {initialProps:{revision:"en/0",enabled:true}});
    await act(async () => {await hook.result.current.handleCleanupConfirm();});
    expect(ai).not.toHaveBeenCalled();
    expect(requestConfirmEx).toHaveBeenCalledOnce();
    let finish!: (v:string) => void;
    ai.mockReturnValueOnce(new Promise(resolve => {finish=resolve;}));
    act(() => {void hook.result.current.runAiRisk(); void hook.result.current.runAiRisk();});
    expect(ai).toHaveBeenCalledOnce();
    await act(async () => {await hook.result.current.handleCleanupConfirm();});
    expect(requestConfirmEx).toHaveBeenCalledTimes(2);
    hook.rerender({revision:"zh/1",enabled:false});
    hook.rerender({revision:"zh/1",enabled:true});
    await act(async () => {finish("old brief");});
    expect(setAiRisk).not.toHaveBeenCalledWith("old brief");
    expect(ai).toHaveBeenCalledOnce();
    ai.mockResolvedValueOnce(null);
    await act(async () => {await hook.result.current.runAiRisk();});
    expect(toast.info).toHaveBeenCalledWith(t().aiRiskBriefFailed);
    expect(hook.result.current.riskBusy).toBe(false);
  });

  it("handleCleanupConfirm with empty selection only hints", async () => {
    const { result, busyRef } = setupDeep({ selectedPaths: new Set() });
    await act(async () => {
      await result.current.handleCleanupConfirm();
    });
    expect(requestConfirmEx).not.toHaveBeenCalled();
    expect(toast.info).toHaveBeenCalledWith(t().selectRowHint);
    expect(busyRef.current).toBe(false);
  });

  it("batchCleanup with no selected apps only hints", async () => {
    const { result } = setupDeep({ apps: [], multi: new Set() });
    await act(async () => {
      await result.current.batchCleanup();
    });
    expect(requestConfirmEx).not.toHaveBeenCalled();
    expect(runBatchCleanupMock).not.toHaveBeenCalled();
    expect(toast.info).toHaveBeenCalledWith(t().selectRowHint);
  });

  it("batchCleanup confirm runs the engine and refreshes the list", async () => {
    const a1 = mkApp("AppA");
    const a2 = mkApp("AppB");
    runBatchCleanupMock.mockImplementation(async (_q, _u, _k, cb) => {
      cb.onDoneKeys([appKey(a1)]);
    });
    requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    const { result, busyRef, refreshApps, flowDeep } = setupDeep({
      apps: [a1, a2],
      multi: new Set([appKey(a1), appKey(a2)]),
    });
    await act(async () => {
      await result.current.batchCleanup();
    });
    expect(runBatchCleanupMock).toHaveBeenCalledTimes(1);
    const [queue, useOfficial, , , backup] = runBatchCleanupMock.mock.calls[0]! as [
      InstalledApp[],
      boolean,
      unknown,
      unknown,
      boolean,
    ];
    expect(queue).toHaveLength(2);
    expect(useOfficial).toBe(true); // beginner batch runs official uninstallers
    expect(backup).toBe(false);
    expect(refreshApps).toHaveBeenCalledTimes(1);
    expect(busyRef.current).toBe(false);
    expect(flowDeep.setMulti).toHaveBeenCalled(); // onDoneKeys pruning
  });

  it.each([false, true])("uses the same exact targets for confirmation and dispatch (all=%s)", async includeOutside => {
    const a = mkApp("OutsideApp");
    const b = mkApp("ShownApp");
    const apps = [a,b];
    const hook = setupDeep({ apps, filtered: [b], multi:new Set(apps.map(appKey)) });
    requestConfirmEx.mockResolvedValue({ok:true, checked:false});
    await act(async () => { await hook.result.current.batchCleanup(includeOutside); });
    const message = requestConfirmEx.mock.calls[0]![0].message;
    expect(message.includes("OutsideApp")).toBe(includeOutside);
    expect(message).toContain("ShownApp");
    expect(runBatchCleanupMock.mock.calls[0]![0]).toEqual(includeOutside ? apps : [b]);
  });

  it("stops on identity change even if the registry key has not changed", async () => {
    const a = mkApp("SameKey");
    const opts = {apps:[a], multi:new Set([appKey(a)])};
    const hook = setupDeep(opts);
    let finish!: (v: {ok:boolean;checked:boolean}) => void;
    requestConfirmEx.mockReturnValue(new Promise(resolve => {finish=resolve;}));
    let work!: Promise<void>;
    act(() => {work = hook.result.current.batchCleanup();});
    opts.apps = [{...a, uninstall_string:"different.exe"}];
    hook.rerender();
    await act(async () => {finish({ok:true, checked:false});await work;});
    expect(runBatchCleanupMock).not.toHaveBeenCalled();
  });

  it("batchCleanup cancel never reaches the engine", async () => {
    const a1 = mkApp("AppA");
    requestConfirmEx.mockResolvedValue({ ok: false, checked: false });
    const { result } = setupDeep({ apps: [a1], multi: new Set([appKey(a1)]) });
    await act(async () => {
      await result.current.batchCleanup();
    });
    expect(requestConfirmEx).toHaveBeenCalledTimes(1);
    expect(runBatchCleanupMock).not.toHaveBeenCalled();
  });

  it("busyRef taken while the dialog was open blocks the engine", async () => {
    const a1 = mkApp("AppA");
    const hook = setupDeep({ apps: [a1], multi: new Set([appKey(a1)]) });
    const busyRefRef = hook.busyRef;
    requestConfirmEx.mockImplementation(async () => {
 // Another cleanup wins the busy slot while the dialog is open.
      busyRefRef.current = true;
      return { ok: true, checked: false };
    });
    await act(async () => {
      await hook.result.current.batchCleanup();
    });
    expect(runBatchCleanupMock).not.toHaveBeenCalled();
 // The other owner still holds the slot — batchCleanup must not free it.
    expect(hook.busyRef.current).toBe(true);
  });

  it("retries the preserved app identity after list refresh and skips its completed uninstall", async () => {
    const a1 = mkApp("AppA");
    const a2 = mkApp("AppB");
    runBatchCleanupMock.mockImplementation(async (_q, _u, _k, cb) => {
      cb.onSetBatching(true);
      cb.onResults([
        { key: appKey(a1), name: a1.name, status: "failed", detail: "x", officialDone: true, uninstallReview: 42 },
        { key: appKey(a2), name: a2.name, status: "ok", detail: "" },
      ]);
      cb.onShowSummary(true);
      cb.onSetBatching(false);
    });
    requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    const options = {
      apps: [a1, a2],
      multi: new Set([appKey(a1), appKey(a2)]),
    };
    const { result, rerender } = setupDeep(options);
    await act(async () => {
      await result.current.batchCleanup();
    });
    expect(result.current.showBatchSummary).toBe(true);
    options.apps = [];
    rerender();
    act(() => {
      result.current.retryFailedBatch();
    });
    await waitFor(() => expect(runBatchCleanupMock).toHaveBeenCalledTimes(2));
    expect(runBatchCleanupMock.mock.calls[1]?.[0]).toEqual([a1]);
    expect(runBatchCleanupMock.mock.calls[1]?.[5]).toEqual(new Map([[appKey(a1), 42]]));
  });

  it("cancels the active batch write by ID and ignores a closed batch callback", async () => {
    const appA = mkApp("AppA");
    let finish!: (value: FullCleanupReport) => void;
    fullCleanup.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
    runBatchCleanupMock.mockImplementation(async (_queue, _official, _key, cb) => {
      cb.onSetBatching(true);
      await cb.runCleanup(appA, [], { dry_run: false, skip_official_uninstall: false, backup_enabled: false });
      expect(cb.cancelRef.current).toBe(true);
      cb.onSetBatching(false);
    });
    requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    const { result } = setupDeep({ apps: [appA], multi: new Set([appKey(appA)]) });
    let work!: Promise<void>;
    await act(async () => { work = result.current.batchCleanup(); });
    await waitFor(() => expect(fullCleanup).toHaveBeenCalledTimes(1));
    const cancel = result.current.cancelBatch;
    act(cancel);
    expect(api.cancelCleanup).toHaveBeenCalledExactlyOnceWith(51);
    expect(toast.info).toHaveBeenCalledWith(t().batchCancelHint);
    await act(async () => { finish(report()); await work; });
    act(cancel);
    expect(api.cancelCleanup).toHaveBeenCalledTimes(1);
  });
});
