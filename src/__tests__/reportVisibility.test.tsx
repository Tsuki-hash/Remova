// @vitest-environment jsdom
import { afterEach, it, expect, vi } from "vitest";
import { render, cleanup, fireEvent } from "@testing-library/react";
import { visibleReport, recoveryFor } from "../lib/reportVisibility";
import { appCoreReducer, initialAppCoreState } from "../hooks/reducers/appCore";
import { t } from "../i18n";
import { appKey } from "../lib/appKey";
import { historyRecordDetail, historyIndex } from "../lib/historyRecord";
import { observation } from "../lib/batchSession";
import { reviewStore } from "../lib/resultReview";
import { BatchSummaryPanel, type BatchItemResult } from "../components/BatchPanels";
import type { FullCleanupReport, InstalledApp } from "../types";

const app = {
  name: "ExampleApp",
  publisher: "Seller",
  registry_key: "one",
  source: "HKCU",
  install_location: "C:\\One",
} as InstalledApp;
const twin = { ...app, registry_key: "two", publisher: "Other", install_location: "C:\\Two" };
const report = {
  app_key: appKey(app),
  app_name: app.name,
  report_id: "report",
  aborted: false,
  deleted: 0,
  failed: 1,
  skipped: 0,
  backup_dir: "C:\\Vault\\ExampleApp-session",
  backup_verified: true,
  item_details: [{ path: app.install_location, kind: "dir", status: "failed", message: app.name }],
} as FullCleanupReport;
afterEach(cleanup);
it.each(["ignoreName/set", "ignorePub/set", "ignorePaths/set"] as const)(
  "withdraws hidden identities and preserves recovery for %s",
  (type) => {
    const value = [
      type === "ignoreName/set" ? app.name : type === "ignorePub/set" ? app.publisher : app.install_location,
    ];
    const state = appCoreReducer(
      {
        ...initialAppCoreState(),
        selected: app,
        apps: [app, twin],
        multi: new Set([appKey(app)]),
        scan: { app_name: app.name, app_key: appKey(app), items: [] },
        scanTarget: app,
      },
      { type, value },
    );
    expect(state.selected).toBeNull();
    expect(state.scan).toBeNull();
    expect(state.multi.size).toBe(0);
    const args = [state.apps, twin, state.ignorePub, state.ignoreName, state.ignorePaths, "ignored"] as const;
    const safe = visibleReport(report, ...args)!;
    expect(JSON.stringify(safe)).not.toContain(app.name);
    expect(safe.failed).toBe(1);
    expect(recoveryFor(safe)).toBe("ExampleApp-session");
    expect(visibleReport({ ...report, dry_run: true }, ...args)).toBeNull();
    const other = { ...report, app_key: appKey(twin), item_details: [] };
    if (type !== "ignoreName/set") expect(visibleReport(other, ...args)).toBe(other);
    expect(visibleReport(report, state.apps, app, [], [], [], "")).toBe(report);
  },
);
it("withdraws both scopes of an ignored path while keeping unrelated rows", () => {
  const items = ["user", "machine", "other"].map((scope) => ({
    scope,
    path: scope === "other" ? "D:\\SharedTools" : "D:\\Shared\\bin",
    kind: "path" as const,
    reason: "path",
    confidence: "confirmed" as const,
    risk: "low" as const,
    score: 80,
    evidence: [],
  }));
  const state = appCoreReducer(
    { ...initialAppCoreState(), selected: app, scan: { app_name: app.name, items }, scanTarget: app },
    { type: "ignorePaths/set", value: ["d:/shared"] },
  );
  expect(state.scan?.items).toEqual([items[2]]);
  expect(state.selected).toBe(app);
});
it.each(["ok", "failed", "reboot"] as const)(
  "retains the exact operation's prior deep review on %s",
  (status) => {
    const original = { ...report };
    const row: BatchItemResult = {
      key: appKey(app),
      app,
      name: app.name,
      status: "unknown",
      report: original,
      detail: "",
      operationId: 51,
    };
    const store = reviewStore(original);
    store.value = {
      ...store.value,
      deepRound: 1,
      deepPhase: "partial",
      deep: {
        scanned: 1,
        truncated: false,
        timed_out: false,
        hits: [],
        sources: [{ root: "HKCU", state: "failed", scanned: 0 }],
      },
    };
    const late = {
      ok: status === "ok",
      had_command: true,
      message: status,
      reboot_initiated: status === "reboot",
    };
    expect(observation(row, { ...original, report_id: "other" }, late)).toBe(row);
    const updated = observation(row, { ...original }, late);
    expect(reviewStore(updated.report!)).toBe(store);
    expect(store.value).toMatchObject({ beforeExit: true, deepRound: 1, deepPhase: "partial" });
  },
);
it.each([1, 12, 64])("only mounts expanded reports in a batch of %i", (count) => {
  const results = Array.from({ length: count }, (_, i) => ({
    key: String(i),
    name: "test",
    report: { ...report, item_details: Array(50).fill(report.item_details[0]) },
    status: "failed" as const,
    detail: "",
  }));
  const view = render(<BatchSummaryPanel results={results} onRetryFailed={vi.fn()} onDismiss={vi.fn()} />);
  expect(view.container.querySelectorAll("details")).toHaveLength(count);
  expect(view.container.textContent).not.toContain(app.install_location);
  const first = view.container.querySelector("details")!;
  first.open = true;
  fireEvent(first, new Event("toggle"));
  expect(view.container.textContent).toContain(app.install_location);
});
it("indexes an entire long history once, including same-second and suffix ties", () => {
  const rows = Array.from({ length: 2000 }, (_, i) => ({
    id: i + "shared",
    app_name: "Same",
    created_at: "2026-10-25T01:02:03Z",
    deleted: 1,
    failed: 0,
  }));
  const index = historyIndex(rows, t());
  const details = rows.map((row) => historyRecordDetail(row, rows, t(), index));
  expect(new Set(details).size).toBe(rows.length);
  expect(historyRecordDetail(rows[0]!, rows.slice(0, 1), t())).not.toContain("shared");
});

it("keeps unrelated actions in a mixed report without exposing cross-row diagnostics", () => {
  const detail = { ...report.item_details[0]!, path: "D:\\private\\bin" };
  const other = { ...detail, path: "D:\\shared", message: detail.path };
  const mixed = { ...report, errors: [detail.path], item_details: [detail, other] };
  const safe = visibleReport(mixed, [app], app, [], [], ["D:/Private"], "ignored")!;
  expect(safe.item_details).toEqual([{ ...other, message: "" }]);
  expect(JSON.stringify(safe)).not.toContain("private");
  expect(mixed.item_details).toHaveLength(2);
});
