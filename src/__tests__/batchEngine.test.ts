import { beforeEach, describe, expect, it, vi } from "vitest";
import type { InstalledApp, ScanResult, FullCleanupReport, CleanupItem } from "../types";

const analyze = vi.fn();
const fullCleanup = vi.fn();
const beginScan = vi.fn(async () => 7);
const cancelScan = vi.fn(async (_id: number) => true);

vi.mock("../lib/api", () => ({
  api: {
    analyze: (...a: unknown[]) => analyze(...a),
    fullCleanup: (...a: unknown[]) => fullCleanup(...a),
    beginAssociationScan: () => beginScan(),
    cancelAssociationScan: (id: number) => cancelScan(id),
  },
}));

vi.mock("../i18n", () => ({
  t: () => ({
    selectRowHint: "select",
    toastBatchProgress: (i: number, n: number, name: string) => `${i}/${n} ${name}`,
    batchDetail: (d: number, f: number) => `del${d} fail${f}`,
    cleanupOutcome: (d: number, f: number, s: number, p: number) => `del${d} fail${f} skip${s} pend${p}`,
    cleanupNothingRemoved: (s: number) => (s > 0 ? `refused ${s}` : "nothing to clean"),
    cleanupHistorySaveFailed: "history was not saved",
    batchCancelled: "cancelled",
    batchUnclear: "unknown",
    reviewNeeded: "review needed",
    batchReboot: "waiting for restart",
    batchDone: "done",
    backendUninstallExit: (code: string) => "installer failed " + code,
    backendBackupFailed: "backup stopped cleanup",
    backendDetailUnavailable: "diagnostic unavailable",
    backendRebootInitiated: "reboot pending",
    backendUninstallRebootBeforeVerify: "restart before verifying this app",
    rebootGateNotPersisted: "gate not persisted",
    uninstallFail: "uninstall failed",
  }),
}));

vi.mock("../lib/toast", () => ({
  toast: { info: vi.fn(), error: vi.fn(), success: vi.fn() },
}));

vi.mock("../lib/format", () => ({
  formatError: (e: unknown, _ctx?: string) => String(e),
  prettyAppName: (n: string, _s?: string) => n,
}));

import { runBatchCleanup } from "../lib/batchEngine";

function app(name: string, key = name): InstalledApp {
  return {
    name,
    version: "1",
    publisher: "P",
    install_location: `C:\\Program Files\\${name}`,
    uninstall_string: "msiexec /x {GUID}",
    quiet_uninstall_string: "",
    source: "HKLM64",
    registry_key: `Uninstall\\${key}`,
    estimated_size_kb: 1024,
    install_date: "",
    display_icon: "",
  };
}

function item(path: string, partial: Partial<CleanupItem> = {}): CleanupItem {
  return {
    path,
    kind: "dir",
    score: 90,
    confidence: "confirmed",
    risk: "low",
    reason: "t",
    evidence: [],
    shared: false,
    user_data: false,
    ...partial,
  };
}

function scan(appName: string, items: CleanupItem[]): ScanResult {
  return { app_name: appName, items };
}

function report(partial: Partial<FullCleanupReport> = {}): FullCleanupReport {
  return {
    app_name: "X",
    dry_run: false,
    backup_dir: "C:\\bak",
    uninstall_ok: true,
    uninstall_message: "ok",
    deleted: 1,
    failed: 0,
    skipped: 0,
    aborted: false,
    restore_point_ok: true,
    restore_point_msg: "",
    errors: [],
    item_details: [],
    ...partial,
  };
}

function makeCb() {
  return {
    onIndex: vi.fn(),
    onCurrent: vi.fn(),
    onResults: vi.fn(),
    onShowSummary: vi.fn(),
    onSetBatching: vi.fn(),
    onDoneKeys: vi.fn(),
    cancelRef: { current: false },
    runCleanup: fullCleanup,
  };
}

const keyOf = (a: InstalledApp) => a.registry_key;

beforeEach(() => {
  analyze.mockReset();
  fullCleanup.mockReset();
  beginScan.mockReset();
  beginScan.mockResolvedValue(7);
  cancelScan.mockReset();
  cancelScan.mockResolvedValue(true);
});

describe("runBatchCleanup", () => {
  it.each([
    [true, ["cleanup cancelled during backup"], "skipped"],
    [undefined, ["backup metadata read cancelled"], "skipped"],
    [false, ["backup metadata read cancelled"], "failed"],
    [undefined, ["backup metadata read cancelled", "disk full"], "failed"],
  ] as const)("classifies backup exit independently of a queue stop (%s, %s)", async (cancelled,errors,status) => {
    analyze.mockResolvedValue(scan("A", []));
    fullCleanup.mockResolvedValue(report({aborted:true,deleted:0,uninstall_ok:false,backup_cancelled:cancelled,
      uninstall_message:"backup failed for 1 item(s); aborted",errors:[...errors]}));
    const cb=makeCb();
    await runBatchCleanup([app("A"),app("B")],true,keyOf,cb,true,new Map(),true);
    expect(fullCleanup).toHaveBeenCalledOnce();
    expect(cb.onResults.mock.calls.at(-1)?.[0]).toMatchObject([{status},{status:"not_run"}]);
  });
  it.each(["lost", "vendor:timeout", "vendor:wait"])("never advances after uncertain dispatch %s", async reason => {
    analyze.mockResolvedValue(scan("A", []));
    if (reason === "lost") fullCleanup.mockRejectedValue(new Error("transport"));
    else fullCleanup.mockResolvedValue(report({ aborted:true,uninstall_message:reason,uninstall_ok:false }));
    const cb = makeCb();
    await runBatchCleanup([app("A"),app("B")],true,keyOf,cb);
    expect(fullCleanup).toHaveBeenCalledOnce();
    expect(cb.onResults.mock.calls.at(-1)?.[0]).toMatchObject([
      {status:"unknown",dispatched:true},{status:"not_run"},
    ]);
  });
  it("pauses before a risky vendor even when it has zero residue", async () => {
    analyze.mockResolvedValue(scan("A", []));
    fullCleanup.mockResolvedValue(report({ aborted: true, uninstall_ok: false, uninstall_message: "personal:review" }));
    const cb = makeCb();
    await runBatchCleanup([app("A"), app("B")], true, keyOf, cb);
    expect(fullCleanup).toHaveBeenCalledOnce();
    expect(cb.onResults.mock.calls.at(-1)?.[0]).toMatchObject([
      { key: keyOf(app("A")), status: "review", detail: "review needed" },
      { key: keyOf(app("B")), status: "not_run" },
    ]);
  });
  it.each([
    { empty: true, failed: 0, status: "skipped", errors: ["cleanup history could not be saved: read-only"] },
    { empty: true, failed: 0, status: "skipped", errors: [] },
    { empty: false, failed: 0, status: "ok", errors: [] },
    { empty: false, failed: 1, status: "failed", errors: ["deletion failed"] },
  ])("reports the history warning without changing the cleanup outcome (%j)", async ({ empty, failed, status, errors }) => {
    const target = app("HistoryWarning");
    analyze.mockResolvedValue(scan(target.name, empty ? [] : [item("fixture")]));
    fullCleanup.mockResolvedValue(report({
      aborted: empty, uninstall_ok: false, uninstall_message: empty ? "no items" : "skipped",
      deleted: empty || failed > 0 ? 0 : 1, failed, errors,
      history_save_failed: !errors.some(error => error.startsWith("cleanup history")),
    }));
    const cb = makeCb();
    await runBatchCleanup([target], false, keyOf, cb);
    expect(cb.onResults.mock.calls.at(-1)?.[0]?.[0]).toMatchObject({
      status, historyWarning: "history was not saved",
    });
    if (empty) expect(cb.onResults.mock.calls.at(-1)?.[0]?.[0]?.detail).toBe("");
  });

  it.each([false, true])("keeps an empty residual abort distinct from a read failure (readFailed=%s)", async readFailed => {
    const target = app("EmptyRetry");
    analyze.mockResolvedValue(scan("EmptyRetry", []));
    fullCleanup.mockResolvedValue(report({ aborted: true, uninstall_ok: false, deleted: 0,
      uninstall_message: readFailed ? "ignore read failed" : "no items",
      errors: readFailed ? ["read failed"] : [] }));
    const cb = makeCb();
    await runBatchCleanup([target], true, keyOf, cb, false, new Map([[keyOf(target), 42]]));
    expect(cb.onResults.mock.calls.at(-1)?.[0]?.[0]?.status).toBe(readFailed ? "failed" : "skipped");
    expect(cb.onDoneKeys).toHaveBeenCalledWith(readFailed ? [] : [keyOf(target)]);
  });

  it.each([
    { deleted: 1, failed: 1, delayed: 0, aborted: false, status: "failed" },
    { deleted: 0, failed: 1, delayed: 0, aborted: false, status: "failed" },
    { deleted: 0, failed: 0, delayed: 1, aborted: false, status: "ok" },
    { deleted: 0, failed: 0, delayed: 0, aborted: true, status: "failed" },
  ])("classifies residual retry boundaries without repeating official work: %j", async expected => {
    const target = app("Boundary");
    analyze.mockResolvedValue(scan("Boundary", [item("fixture")]));
    fullCleanup.mockResolvedValue(report({ ...expected, uninstall_ok: false }));
    const cb = makeCb();
    await runBatchCleanup([target], true, keyOf, cb, false, new Map([[keyOf(target), 42]]));
    expect(cb.onResults.mock.calls.at(-1)?.[0]?.[0]?.status).toBe(expected.status);
    expect(cb.onDoneKeys).toHaveBeenCalledWith(expected.status === "ok" ? [keyOf(target)] : []);
    expect(fullCleanup.mock.calls[0]?.[2]).toMatchObject({ skip_official_uninstall: true });
  });

  it("retains partial failures and retries residue without repeating a successful uninstall", async () => {
    const target = app("Partial");
    analyze.mockResolvedValue(scan("Partial", [item("fixture")]));
    fullCleanup.mockResolvedValueOnce(report({ deleted: 1, failed: 1, uninstall_review: 42 }));
    const cb = makeCb();
    await runBatchCleanup([target], true, keyOf, cb);
    expect(cb.onDoneKeys).toHaveBeenCalledWith([]);
    expect(cb.onResults.mock.calls.at(-1)?.[0]?.[0]).toMatchObject({ status: "failed", officialDone: true, uninstallReview: 42 });
    fullCleanup.mockResolvedValueOnce(report({ deleted: 1, failed: 0, uninstall_ok: false }));
    const retry = makeCb();
    await runBatchCleanup([target], true, keyOf, retry, false, new Map([[keyOf(target), 42]]));
    expect(analyze.mock.calls.at(-1)).toEqual([target, expect.any(Number), 42]);
    expect(fullCleanup.mock.calls.at(-1)?.[2]).toMatchObject({ skip_official_uninstall: true, uninstall_review: 42 });
    expect(retry.onDoneKeys).toHaveBeenCalledWith([keyOf(target)]);
    analyze.mockRejectedValueOnce(new Error("retry analyze failed"));
    const later = makeCb();
    await runBatchCleanup([target], true, keyOf, later, false, new Map([[keyOf(target), 42]]));
    expect(later.onResults.mock.calls.at(-1)?.[0]?.[0]).toMatchObject({ status: "failed", officialDone: true, uninstallReview: 42 });
  });

  it("keeps a reinstalled app when the backend refuses an old batch review", async () => {
    const target = app("Reinstalled");
    analyze.mockRejectedValueOnce(new Error("uninstall review found an installed application"));
    const cb = makeCb();
    await runBatchCleanup([target], true, keyOf, cb, false, new Map([[keyOf(target), 42]]));
    expect(analyze).toHaveBeenCalledWith(target, expect.any(Number), 42);
    expect(fullCleanup).not.toHaveBeenCalled();
    const result=cb.onResults.mock.calls.at(-1)?.[0]?.[0];
    expect(result).toMatchObject({status:"failed",officialDone:true,readOnly:true,restriction:"installed"});
    expect(result.uninstallReview).toBeUndefined();
  });

  it.each([true, false])("does not clear selection after an empty official failure (aborted=%s)", async (aborted) => {
    analyze.mockResolvedValue(scan("A", []));
    fullCleanup.mockResolvedValue(report({ deleted: 0, failed: 0, aborted, uninstall_ok: false }));
    const cb = makeCb();
    await runBatchCleanup([app("A")], true, keyOf, cb);
    expect(cb.onResults.mock.calls.at(-1)?.[0]?.[0]?.status).toBe("failed");
    expect(cb.onDoneKeys).toHaveBeenCalledWith([]);
  });
  // `failed === 0` used to mark the app "ok" and count it as processed.
  // A selection the keep rules refused every row of is
  // `deleted: 0, failed: 0, skipped: N`, which is not a cleaned app.
  it("does not count an app as cleaned when the keep rules refused every row", async () => {
    const target = app("Refused");
    analyze.mockResolvedValue(scan("Refused", [item("C:\\Program Files\\Refused")]));
    fullCleanup.mockResolvedValue(report({ deleted: 0, failed: 0, skipped: 4, uninstall_ok: false }));
    const cb = makeCb();
    await runBatchCleanup([target], true, keyOf, cb, false, new Map([[keyOf(target), 42]]));
    expect(cb.onResults.mock.calls.at(-1)?.[0]?.[0]).toMatchObject({ status: "skipped", skipReason: "protected" });
    expect(cb.onResults.mock.calls.at(-1)?.[0]?.[0]?.detail).toContain("refused 4");
    expect(cb.onDoneKeys).toHaveBeenCalledWith([]);
  });

  it("marks ok when leftovers cleaned", async () => {    analyze.mockResolvedValue(scan("A", [item("C:\\Program Files\\A")]));
    fullCleanup.mockResolvedValue(report({ deleted: 1, failed: 0 }));
    const cb = makeCb();
    await runBatchCleanup([app("A")], true, keyOf, cb);
    expect(cb.onDoneKeys).toHaveBeenCalledWith(["Uninstall\\A"]);
    expect(cb.onShowSummary).toHaveBeenCalledWith(true);
  });

  it("defaults backup_enabled to false and honors opt-in true", async () => {
    analyze.mockResolvedValue(scan("A", [item("C:\\Program Files\\A")]));
    fullCleanup.mockResolvedValue(report({ deleted: 1, failed: 0 }));
    const cb = makeCb();
    await runBatchCleanup([app("A")], true, keyOf, cb);
    expect(fullCleanup).toHaveBeenCalledWith(
      expect.anything(),
      expect.anything(),
      expect.objectContaining({ backup_enabled: false, cleanup_source: "uninstall" }),
    );
    fullCleanup.mockClear();
    await runBatchCleanup([app("A")], true, keyOf, makeCb(), true);
    expect(fullCleanup).toHaveBeenCalledWith(
      expect.anything(),
      expect.anything(),
      expect.objectContaining({ backup_enabled: true }),
    );
  });

  it("stops the queue after a reboot-pending report", async () => {
    analyze.mockResolvedValue(scan("A", [item("C:\\Program Files\\A")]));
    fullCleanup.mockResolvedValue(
      report({
        deleted: 0,
        failed: 0,
        aborted: true,
        uninstall_ok: true,
        reboot_pending: true,
        uninstall_message: "system reboot pending",
      }),
    );
    const cb = makeCb();
    await runBatchCleanup([app("A"), app("B")], true, keyOf, cb);
    expect(analyze).toHaveBeenCalledTimes(1);
    expect(fullCleanup).toHaveBeenCalledTimes(1);
    const last = cb.onResults.mock.calls.at(-1)?.[0]?.[0];
    expect(last?.status).toBe("reboot");
    expect(last?.officialDone).toBe(true);
    expect(cb.onResults.mock.calls.at(-1)?.[0]?.[1]).toMatchObject({
      key: "Uninstall\\B", status: "not_run", detail: "waiting for restart",
    });
  });

  it("leaves the rest untouched when the user-facing batch stops on failure", async () => {
    analyze.mockResolvedValue(scan("A", [item("C:\\Program Files\\A")]));
    fullCleanup.mockResolvedValueOnce(report({ failed: 1 }));
    const cb = makeCb();
    await runBatchCleanup([app("A"), app("B")], true, keyOf, cb, false, new Map(), true);
    expect(analyze).toHaveBeenCalledTimes(1);
    expect(fullCleanup).toHaveBeenCalledTimes(1);
    expect(cb.onResults.mock.calls.at(-1)?.[0]).toMatchObject([
      { name: "A", status: "failed" },
      { name: "B", status: "not_run" },
    ]);
  });

  for (const state of ["removed", "present", "unverified"]) {
    it.each([0,1603,1605,1610,1612,3010,1641])("preserves installer outcome %i with registration " + state, async code => {
      const removed = state === "removed";
      const pending = code === 1641;
      const restart = code === 3010;
      const cleaned = removed && code === 0;
      const message = pending ? "official uninstaller initiated reboot; residual cleanup skipped"
        : restart ? (removed ? "uninstaller finished (reboot required): msiexec.exe" : "uninstall requires reboot before verification")
        : code ? "uninstaller exited with Some(" + code + ")"
        : cleaned ? "uninstaller finished: verified" : "uninstall registration " + state;
      analyze.mockResolvedValue(scan("A",[item("C:\\Apps\\A")]));
      fullCleanup.mockResolvedValueOnce(report({ deleted:Number(cleaned), aborted:!cleaned,
        uninstall_message:message, uninstall_ok:pending || cleaned || (restart && removed),
        reboot_pending:pending, uninstall_review:cleaned ? 7 : undefined,
      })).mockResolvedValueOnce(report());
      const cb = makeCb();
      await runBatchCleanup([app("A"),app("B")],true,keyOf,cb,false,new Map(),true);
      const [a,b] = cb.onResults.mock.calls.at(-1)![0];
      expect(a.status).toBe(pending || restart ? "reboot" : cleaned ? "ok" : "failed");
      expect(a.report.deleted).toBe(cleaned ? 1 : 0);
      expect(a.uninstallReview).toBe(cleaned ? 7 : undefined);
      expect(a.report.reboot_pending).toBe(pending);
      expect(b.status).toBe(cleaned || restart ? "ok" : "not_run");
      expect(fullCleanup).toHaveBeenCalledTimes(cleaned || restart ? 2 : 1);
    });
  }

  it("reports a requested restart for the affected app and continues the batch", async () => {
    analyze.mockResolvedValue(scan("X", []));
    fullCleanup.mockResolvedValueOnce(report({
      deleted: 0, aborted: true, uninstall_ok: false,
      uninstall_message: "uninstall requires reboot before verification",
    })).mockResolvedValueOnce(report({ deleted: 0 }));
    const cb = makeCb();
    await runBatchCleanup([app("A"), app("B")], true, keyOf, cb);
    expect(fullCleanup).toHaveBeenCalledTimes(2);
    expect(cb.onResults.mock.calls.at(-1)?.[0]).toMatchObject([
      { name: "A", status: "reboot", detail: "restart before verifying this app", officialDone: false },
      { name: "B", status: "ok" },
    ]);
  });

  it("fails the row instead of scanning untracked when the task cap rejects begin", async () => {
    beginScan.mockRejectedValueOnce(new Error("scan:busy"));
    analyze.mockResolvedValue(scan("A", [item("C:\\Program Files\\A")]));
    const cb = makeCb();
    await runBatchCleanup([app("A")], true, keyOf, cb);
    expect(analyze).not.toHaveBeenCalled();
    expect(fullCleanup).not.toHaveBeenCalled();
    const last = cb.onResults.mock.calls.at(-1)?.[0]?.[0];
    expect(last?.status).toBe("failed");
  });

  it("maps cleanup abort to failed when items were present", async () => {
    analyze.mockResolvedValue(scan("A", [item("C:\\Program Files\\A")]));
    fullCleanup.mockResolvedValue(
      report({ deleted: 0, failed: 0, aborted: true, uninstall_message: "backup failed" }),
    );
    const cb = makeCb();
    await runBatchCleanup([app("A")], true, keyOf, cb);
    const last = cb.onResults.mock.calls.at(-1)?.[0]?.[0];
    expect(last?.status).toBe("failed");
    expect(String(last?.detail)).toContain("backup");
  });

  it("still runs official uninstall when no default-selectable leftovers", async () => {
    analyze.mockResolvedValue(
      scan("B", [item("C:\\x", { confidence: "suspected", risk: "medium" })]),
    );
    fullCleanup.mockResolvedValue(
      report({ deleted: 0, failed: 0, uninstall_ok: true, aborted: false }),
    );
    const cb = makeCb();
    await runBatchCleanup([app("B")], true, keyOf, cb);
    expect(fullCleanup).toHaveBeenCalledWith(
      expect.anything(),
      [],
      expect.objectContaining({ dry_run: false, skip_official_uninstall: false }),
    );
    const last = cb.onResults.mock.calls.at(-1)?.[0]?.[0];
    expect(last?.status).toBe("ok");
  });

  it("records failed when all deletes fail", async () => {
    analyze.mockResolvedValue(scan("C", [item("C:\\Program Files\\C")]));
    fullCleanup.mockResolvedValue(report({ deleted: 0, failed: 2 }));
    const cb = makeCb();
    await runBatchCleanup([app("C")], true, keyOf, cb);
    const last = cb.onResults.mock.calls.at(-1)?.[0]?.[0];
    expect(last?.status).toBe("failed");
  });

  it("stops early when cancelRef is set", async () => {
    analyze.mockImplementation(async () => scan("D", []));
    fullCleanup.mockResolvedValue(report({ deleted: 0, uninstall_ok: true }));
    const cb = makeCb();
    cb.onIndex.mockImplementation((i: number) => {
 // cancel after the first real item starts (skip the initial onIndex(0) reset)
      if (i >= 1) cb.cancelRef.current = true;
    });
    await runBatchCleanup([app("D1"), app("D2")], true, keyOf, cb);
    expect(analyze).not.toHaveBeenCalled();
    expect(fullCleanup).not.toHaveBeenCalled();
    const lastResults = cb.onResults.mock.calls.at(-1)?.[0] ?? [];
    expect(lastResults.map(({ status }: { status: string }) => status)).toEqual(["skipped", "not_run"]);
  });

  it("does not mark a global pending gate as officially uninstalled", async () => {
    analyze.mockResolvedValue(scan("A", [item("C:\\Program Files\\A")]));
    fullCleanup.mockResolvedValue(
      report({
        deleted: 0,
        failed: 0,
        aborted: true,
        uninstall_ok: false,
        reboot_pending: true,
        uninstall_message: "system reboot pending; uninstall skipped",
      }),
    );
    const cb = makeCb();
    await runBatchCleanup([app("A")], true, keyOf, cb);
    const last = cb.onResults.mock.calls.at(-1)?.[0]?.[0];
    expect(last?.status).toBe("reboot");
    expect(last?.officialDone).toBe(false);
  });

  it("does not mark a cancelled in-flight analysis as a failed row", async () => {
    const cb = makeCb();
    analyze.mockImplementation(async () => {
      cb.cancelRef.current = true;
      throw new Error("scan:cancelled");
    });
    await runBatchCleanup([app("Cancelled")], true, keyOf, cb);
    const last = cb.onResults.mock.calls.at(-1)?.[0]?.[0];
    expect(last?.status).toBe("skipped");
    expect(fullCleanup).not.toHaveBeenCalled();
  });

  it("surfaces a reboot-gate persistence warning in the reboot row", async () => {
    analyze.mockResolvedValue(scan("A", [item("C:\\Program Files\\A")]));
    fullCleanup.mockResolvedValue(
      report({
        uninstall_ok: true,
        reboot_pending: true,
        reboot_gate_persisted: false,
        review_record_failed: true,
        uninstall_message: "uninstaller finished (reboot required): msiexec.exe",
      }),
    );
    const cb = makeCb();
    await runBatchCleanup([app("A")], true, keyOf, cb);
    const last = cb.onResults.mock.calls.at(-1)?.[0]?.[0];
    expect(last?.status).toBe("reboot");
    expect(last?.detail).toContain("gate not persisted");
    expect(last?.reviewRecordFailed).toBe(true);
  });

  it("releases the reserved scan slot when analyze is refused before it starts", async () => {
    analyze.mockRejectedValueOnce(new Error("elevated HKCU analysis refused"));
    const cb = makeCb();
    await runBatchCleanup([app("PerUser")], true, keyOf, cb);
    expect(cancelScan).toHaveBeenCalledWith(7);
    expect(fullCleanup).not.toHaveBeenCalled();
    expect(cb.onResults.mock.calls.at(-1)?.[0]?.[0]?.status).toBe("failed");
  });

  it("does not start cleanup when cancel arrives during analysis", async () => {
    const cb = makeCb();
    analyze.mockImplementation(async () => {
      cb.cancelRef.current = true;
      return scan("Ordered", [item("C:\\Program Files\\Ordered")]);
    });
    await runBatchCleanup([app("Ordered"), app("Second")], true, keyOf, cb);
    expect(analyze).toHaveBeenCalledTimes(1);
    expect(fullCleanup).not.toHaveBeenCalled();
    expect(cb.onDoneKeys).toHaveBeenCalledWith([]);
    expect(cb.onResults).toHaveBeenLastCalledWith([
      expect.objectContaining({ status: "skipped", skipReason: "cancelled", detail: "cancelled", officialDone: false }),
      expect.objectContaining({ status: "not_run", detail: "cancelled", officialDone: false }),
    ]);
  });

  it.each([true, false])("closes the pre-poll cancel window (official=%s)", async useOfficial => {
    vi.useFakeTimers();
    try {
      let resolveAnalyze!: (r: ScanResult) => void;
      let analysisStarted!: () => void;
      const started = new Promise<void>(resolve => { analysisStarted = resolve; });
      analyze.mockImplementation(() => new Promise<ScanResult>(resolve => {
        resolveAnalyze = resolve;
        analysisStarted();
      }));
      const cb = makeCb();
      const run = runBatchCleanup([app("Window"), app("Second")], useOfficial, keyOf, cb);
      await started;
      await vi.advanceTimersByTimeAsync(249);
      expect(cancelScan).not.toHaveBeenCalled();
      cb.cancelRef.current = true;
      resolveAnalyze(scan("Window", [item("fixture")]));
      await run;
      expect(fullCleanup).not.toHaveBeenCalled();
      expect(analyze).toHaveBeenCalledTimes(1);
      expect(cancelScan).toHaveBeenCalledTimes(1); // reservation release, not the poll
      expect(cancelScan).toHaveBeenCalledWith(7);
      expect(vi.getTimerCount()).toBe(0);
      expect(cb.onDoneKeys).toHaveBeenCalledWith([]);
      expect(cb.onResults).toHaveBeenLastCalledWith([
        expect.objectContaining({ key: "Uninstall\\Window", status: "skipped", detail: "cancelled" }),
        expect.objectContaining({ key: "Uninstall\\Second", status: "not_run", detail: "cancelled" }),
      ]);
      expect(cb.onShowSummary).toHaveBeenLastCalledWith(true);
      expect(cb.onSetBatching).toHaveBeenLastCalledWith(false);
    } finally {
      vi.useRealTimers();
    }
  });

  it("allows already-started cleanup to finish but stops the next app", async () => {
    analyze.mockResolvedValue(scan("Started", [item("fixture")]));
    const cb = makeCb();
    let releaseCleanup!: (r: FullCleanupReport) => void;
    let cleanupStarted!: () => void;
    const started = new Promise<void>(resolve => { cleanupStarted = resolve; });
    fullCleanup.mockImplementation(() => new Promise<FullCleanupReport>(resolve => {
      releaseCleanup = resolve;
      cleanupStarted();
    }));
    const run = runBatchCleanup([app("Started"), app("Second")], true, keyOf, cb);
    await started;
    cb.cancelRef.current = true;
    releaseCleanup(report());
    await run;
    expect(fullCleanup).toHaveBeenCalledTimes(1);
    expect(analyze).toHaveBeenCalledTimes(1);
    expect(cb.onDoneKeys).toHaveBeenCalledWith(["Uninstall\\Started"]);
  });

  it("cancels the current scan through the task id it was given", async () => {
    vi.useFakeTimers();
    try {
      let resolveAnalyze!: (r: ScanResult) => void;
      let analysisStarted!: () => void;
      const started = new Promise<void>(resolve => { analysisStarted = resolve; });
      analyze.mockImplementation(() => new Promise<ScanResult>(resolve => {
        resolveAnalyze = resolve;
        analysisStarted();
      }));
      const cb = makeCb();
      const run = runBatchCleanup([app("Slow")], true, keyOf, cb);
      await started;
      cb.cancelRef.current = true;
      await vi.advanceTimersByTimeAsync(300);
      expect(cancelScan).toHaveBeenCalledTimes(1);
      expect(cancelScan).toHaveBeenCalledWith(7);
      resolveAnalyze(scan("Slow", []));
      await run;
      expect(fullCleanup).not.toHaveBeenCalled();
      expect(cancelScan).toHaveBeenCalledTimes(2); // poll plus reservation release
    } finally {
      vi.useRealTimers();
    }
  });

  it("maps invoke errors to failed rows", async () => {
    analyze.mockRejectedValue(new Error("boom"));
    const cb = makeCb();
    await runBatchCleanup([app("E")], true, keyOf, cb);
    const last = cb.onResults.mock.calls.at(-1)?.[0]?.[0];
    expect(last?.status).toBe("failed");
  });
});

it.each([false,true])("releases a late reservation without invoking either analysis path (receipt %s)",async receipt=>{
  let permit!:(id:number)=>void;
  beginScan.mockImplementationOnce(()=>new Promise<number>(ok=>{permit=ok;}));
  analyze.mockResolvedValue(scan("A", []));
  const cb=makeCb();
  const row=app("A");
  const run=runBatchCleanup([row,app("B")],true,keyOf,cb,false,receipt?new Map([[keyOf(row),19]]):undefined);
  cb.cancelRef.current=true;
  permit(4);
  await run;
  expect(cancelScan).toHaveBeenCalledExactlyOnceWith(4);
  expect(fullCleanup).not.toHaveBeenCalled();
  expect(analyze).not.toHaveBeenCalled();
  expect(cb.onResults.mock.calls.at(-1)?.[0]).toMatchObject([
    {status:"skipped",skipReason:"cancelled",officialDone:receipt},{status:"not_run"},
  ]);
});

it.each(["accepted","rejected","unanswered"])("serializes cancellation and final scan release when %s",async mode=>{
  vi.useFakeTimers();
  try {
    let report!:(s:ScanResult)=>void;
    let ready!:()=>void;
    const started=new Promise<void>(ok=>{ready=ok;});
    analyze.mockImplementationOnce(()=>new Promise(resolve=>{report=resolve;ready();}));
    let release!:(b:boolean)=>void;
    let refuse!:()=>void;
    const pending=new Promise<boolean>((ok,fail)=>{release=ok;refuse=()=>fail(new Error("busy"));});
    cancelScan.mockImplementationOnce(()=>pending);
    const cb=makeCb();
    const work=runBatchCleanup([app("B")],true,keyOf,cb);
    await started;
    cb.cancelRef.current=true;
    await vi.advanceTimersByTimeAsync(750);
    const calls=cancelScan.mock.calls.length;
    if(mode==="rejected"){
      refuse();
      await vi.advanceTimersByTimeAsync(250);
      expect(cancelScan).toHaveBeenCalledTimes(2);
    }
    if(mode==="accepted"){
      release(true);
      await vi.advanceTimersByTimeAsync(500);
      expect(cancelScan).toHaveBeenCalledTimes(1);
    }
    report(scan("B",[]));
    await work;
    if(mode==="unanswered"){
      expect(cancelScan).toHaveBeenCalledTimes(1);
      refuse();
    }
    await vi.advanceTimersByTimeAsync(1000);
    expect(fullCleanup).not.toHaveBeenCalled();
    expect(calls).toBe(1);
    expect(cancelScan).toHaveBeenCalledTimes(mode==="rejected"?3:2);
    expect(cancelScan.mock.calls.every(([id])=>id===7)).toBe(true);
    expect(vi.getTimerCount()).toBe(0);
  } finally {vi.useRealTimers();}
});
