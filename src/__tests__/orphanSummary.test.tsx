// @vitest-environment jsdom
import { cleanupItemKey } from "../lib/cleanupPlan";
import { afterEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { OrphanPage } from "../components/OrphanPage";
import { setLang, t } from "../i18n";
import { api } from "../lib/api";
import { toast } from "../lib/toast";
import { StrictMode } from "react";
import { OrphanOriginGroups } from "../components/OrphanOriginGroups";
import { groupByOrigin } from "../lib/decision";
import type { CleanupItem, FullCleanupReport } from "../types";

vi.mock("../lib/api", () => ({ api: {
  appIconData: vi.fn(async () => null),
  fullCleanup: vi.fn(),
  beginAssociationScan: vi.fn(async () => 100), cancelAssociationScan: vi.fn(async () => {}),
  associationScanProgress: vi.fn(async () => null), orphanScan: vi.fn(async () => ({
  items: [{
    path: "fixture-dir", kind: "dir", score: 90, confidence: "confirmed", risk: "low",
    reason: "fixture", evidence: [], shared: false, user_data: false, size_kb: 0,
  }], omitted: 0,
  completeness: { status: "complete", roots_scanned: 4, failed_roots: [] },
  cleanup_allowed: true,
  scope_revision: 73,
})) } }));
vi.mock("../lib/toast", () => ({ toast: { info: vi.fn(), success: vi.fn(), error: vi.fn() } }));
vi.mock("../lib/confirm", () => ({ requestConfirmEx: vi.fn(async () => ({ ok: true, checked: false })) }));
afterEach(() => { cleanup(); vi.clearAllMocks(); setLang("zh"); });

it.each(["zh", "en"] as const)("selects only verified low-risk items in the group (%s)", lang => {
  setLang(lang);
  const base: CleanupItem = { path: "C:/sample/safe", kind: "dir", risk: "low", confidence: "confirmed", score: 90, reason: "", evidence: [] };
  const items: CleanupItem[] = [base, { ...base, path: "C:/sample/review", confidence: "suspected", risk: "medium", score: 35 },
    { ...base, path: "C:/sample/keep", shared: true }];
  const onToggleMany = vi.fn();
  const groups = [{ ...groupByOrigin([base])[0]!, items, count: 3, safe: 1, suggest: 1, keep: 1 }];
  render(<OrphanOriginGroups groups={groups} selectedPaths={new Set()} onToggle={() => {}} onToggleMany={onToggleMany} />);
  const select = screen.getByRole("button", { name: t().cleanupLowRisk });
  fireEvent.click(select);
  expect(onToggleMany).toHaveBeenCalledWith([cleanupItemKey(base)], true);
  fireEvent.click(screen.getAllByRole("button", { name: t().orphanExpandEvidence })[0]!);
  expect(onToggleMany).toHaveBeenCalledOnce();
});

it("never bulk-selects review-only items in a group", async () => {
  const safe = { path:"D:\\App\\Cache",kind:"dir",confidence:"confirmed", risk:"low", score:100,reason:"",evidence:[] } as const;
  const actions = vi.fn();
  render(<OrphanOriginGroups selectedPaths={new Set()} onToggle={vi.fn()} onToggleMany={actions}
    groups={[{origin:"Local", count:2, safe:1, suggest:1, keep:0, items:[
      {...safe,evidence:[]}, {...safe,path:"D:\\App\\Other",confidence:"suspected",risk:"medium",evidence:[]}
    ]}]} />);
  fireEvent.click(screen.getByRole("button",{name:t().cleanupLowRisk}));
  expect(actions.mock.calls[0]![0]).toHaveLength(1);
  expect(actions.mock.calls[0]![0][0]).toContain("Cache");
});

it("restarts the automatic scan after StrictMode effect cleanup and keeps its current job busy", async () => {
  let finish!: (list: Awaited<ReturnType<typeof api.orphanScan>>) => void;
  vi.mocked(api.orphanScan).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  render(<StrictMode><OrphanPage onLastReport={vi.fn()} /></StrictMode>);
  await waitFor(() => expect(api.orphanScan).toHaveBeenCalledOnce());
  expect(screen.getByRole("button", { name: t().orphanScan }).hasAttribute("disabled")).toBe(true);
  expect(toast.info).not.toHaveBeenCalledWith(t().scanCancelledIncomplete, expect.anything());
  await act(async () => {
    finish({ items: [], omitted: 0, completeness: { status: "complete", roots_scanned: 4, failed_roots: [] } });
  });
  expect(await screen.findAllByText(t().orphanScanEmpty)).not.toHaveLength(0);
  expect(screen.queryByRole("progressbar")).toBeNull();
});

it("an incomplete empty orphan scan must not read as a clean verdict", async () => {
  // A cancelled scan returning nothing is not "no leftovers": the notice says
  // so, the empty line is downgraded, and no "clean" toast fires.
  vi.mocked(api.orphanScan).mockResolvedValueOnce({
    items: [], omitted: 0,
    completeness: { status: "cancelled", roots_scanned: 2, failed_roots: [] },
  });
  render(<OrphanPage onLastReport={vi.fn()} />);
  expect(await screen.findByText(t().scanCompletenessCancelled)).toBeTruthy();
  expect(screen.getByText(t().scanCompletenessRoots(2))).toBeTruthy();
  expect(screen.queryByText(t().orphanScanEmpty)).toBeNull();
  expect(toast.info).not.toHaveBeenCalledWith(t().orphanScanEmpty, expect.anything());
});

it("a partial scan names the roots it could not read", async () => {
  vi.mocked(api.orphanScan).mockResolvedValueOnce({
    items: [], omitted: 0,
    completeness: { status: "partial", roots_scanned: 3, failed_roots: ["C:\\ProgramData\\Locked"] },
  });
  render(<OrphanPage onLastReport={vi.fn()} />);
  expect(await screen.findByText(t().scanCompletenessPartial)).toBeTruthy();
  expect(screen.getByText("C:\\ProgramData\\Locked")).toBeTruthy();
});

it("keeps candidates visible but disables cleanup when their ownership is unverified", async () => {
  const items: CleanupItem[] = [{
    path: "fixture-dir", kind: "dir", score: 90, confidence: "confirmed", risk: "low",
    reason: "fixture", evidence: [],
  }];
  vi.mocked(api.orphanScan).mockResolvedValueOnce({
    items,
    omitted: 0,
    cleanup_allowed: false,
    completeness: { status: "partial", roots_scanned: 3, failed_roots: ["inventory:HKCU"] },
  });
  render(<OrphanPage onLastReport={vi.fn()} />);
  expect(await screen.findByText(t().orphanReadOnly)).toBeTruthy();
  const candidate = screen.getByRole<HTMLInputElement>("checkbox", { name: items[0]!.path });
  expect(candidate.disabled).toBe(true);
  expect(candidate.checked).toBe(false);
  expect(screen.queryByRole("button", { name: t().cleanup })).toBeNull();
});

it("keeps orphan statistics read-only and its existing selection action working", async () => {
  render(<OrphanPage onLastReport={vi.fn()} />);
  expect(await screen.findByText(t().bucketSafe, { selector: ".remova-orphan-summary span" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: t().conclusionCleanSafe(1) })).toBeNull();
  const clear = screen.getByRole("button", { name: t().clearSelection });
  expect(clear).toHaveProperty("disabled",true);
  fireEvent.click(screen.getByRole("checkbox",{name:"fixture-dir"}));
  clear.focus();
  expect(document.activeElement).toBe(clear);
  fireEvent.click(clear);
  expect(document.activeElement).toBe(screen.getByRole("button",{name:t().orphanScan}));
  expect(screen.getByRole("button", { name: t().cleanup }).hasAttribute("disabled")).toBe(true);
  const selection = screen.getByRole("status").parentElement!;
  const selectSafe = within(selection).getByRole("button", { name: t().cleanupLowRisk });
  fireEvent.click(selectSafe);
  expect(screen.getByRole("button", { name: `${t().cleanup} (1)` }).hasAttribute("disabled")).toBe(false);
});

it("reports orphan cleanup after navigating away without starting another scan", async () => {
  const L = t();
  const onLastReport = vi.fn();
  let finish!: (value: FullCleanupReport) => void;
  vi.mocked(api.fullCleanup).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  const view = render(<OrphanPage onLastReport={onLastReport} />);
  fireEvent.click(await screen.findByRole("checkbox",{name:"fixture-dir"}));
  fireEvent.click(await screen.findByRole("button", { name: `${L.cleanup} (1)` }));
  await waitFor(() => expect(api.fullCleanup).toHaveBeenCalledOnce());
  expect(api.fullCleanup).toHaveBeenCalledWith(expect.anything(), expect.anything(), expect.objectContaining({ scope_revision: 73 }));
  view.unmount();
  const report: FullCleanupReport = {
    app_name: L.orphanScan, dry_run: false, backup_dir: "", uninstall_ok: false, uninstall_message: "",
    deleted: 1, failed: 0, skipped: 0, delayed: 0, aborted: false,
    restore_point_ok: false, restore_point_msg: "", item_details: [], errors: [],
  };
  await act(async () => { finish(report); });
  expect(onLastReport).toHaveBeenCalledWith(report);
  expect(api.orphanScan).toHaveBeenCalledOnce();
});

it.each(["zh", "en"] as const)("explains default skips in the summary and on the rows (%s)", async (lang) => {
  setLang(lang);
  const L = t();
  const candidate: CleanupItem = {
    path: "C:/Example/Review", kind: "dir", score: 35, confidence: "suspected", risk: "medium",
    reason: "Orphan app-like folder (no matching uninstall entry)", evidence: [],
  };
  const skipped: [CleanupItem, string][] = [
    [{ ...candidate, path: "C:/Example/Recent", risk: "high",
      evidence: [{ code: "orphan_recent", label: "Recently written", weight: 0, detail: "written 0 day(s) ago" }] }, L.orphanSkipRecent],
    [{ ...candidate, path: "C:/Example/Shared", shared: true }, L.orphanSkipShared],
    [{ ...candidate, path: "C:/Example/Service", service_bound: true }, L.orphanSkipService],
    [{ ...candidate, path: "C:/Example/UserData", user_data: true }, L.orphanSkipUserData],
    [{ ...candidate, path: "C:/Example/High", risk: "high" }, L.orphanSkipHighRisk],
  ];
  vi.mocked(api.orphanScan).mockResolvedValueOnce({
    items: [candidate, ...skipped.map(([item]) => item)], omitted: 0, cleanup_allowed: true,
    completeness: { status: "complete", roots_scanned: 4, failed_roots: [] },
  });
  render(<OrphanPage onLastReport={vi.fn()} />);
  expect(await screen.findByText(L.orphanSkipHint)).toBeTruthy();
  expect(screen.getByText(L.orphanSkip, { selector: ".remova-orphan-summary span" })).toBeTruthy();
  expect(screen.getAllByText(L.orphanSkip, { selector: ".remova-orphan-row span" })).toHaveLength(skipped.length);
  fireEvent.click(within(screen.getByRole("status").parentElement!).getByRole("button", { name: L.cleanupLowRisk }));
  const manual = screen.getByRole<HTMLInputElement>("checkbox", { name: candidate.path });
  expect(manual.checked).toBe(false);
  fireEvent.click(manual);
  expect(manual.checked).toBe(true);
  for (const [item, reason] of skipped) {
    const checkbox = screen.getByRole<HTMLInputElement>("checkbox", { name: item.path });
    expect(checkbox.checked).toBe(false);
    expect(checkbox.disabled).toBe(Boolean(item.service_bound || item.user_data || item.shared));
    if (checkbox.disabled) {
      fireEvent.click(checkbox.closest("label")!);
      expect(checkbox.checked).toBe(false);
    }
    const description = checkbox.getAttribute("aria-describedby")!;
    expect(document.getElementById(description)?.textContent).toBe(`${L.orphanSkip} ${reason}`);
  }
});

it("translates the completed scan label on a language switch without rerunning the scan", async () => {
  setLang("zh");
  const view = render(<OrphanPage onLastReport={vi.fn()} />);
  await screen.findByText(`${t().orphanJustScanned} · 1`);
  const oldLabel = t().orphanJustScanned;
  setLang("en");
  view.rerender(<OrphanPage onLastReport={vi.fn()} />);
  expect(screen.getByText(`${t().orphanJustScanned} · 1`)).toBeTruthy();
  expect(screen.queryByText(`${oldLabel} · 1`)).toBeNull();
  expect(api.orphanScan).toHaveBeenCalledOnce();
});

it("clears old orphan targets and rejects a cancelled late success without claiming zero leftovers", async () => {
  const onError = vi.fn();
  render(<OrphanPage onLastReport={vi.fn()} onError={onError} />);
  await screen.findByText(t().bucketSafe, { selector: ".remova-orphan-summary span" });
  let finish!: (list: Awaited<ReturnType<typeof api.orphanScan>>) => void;
  vi.mocked(api.orphanScan).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  fireEvent.click(screen.getByRole("button", { name: t().orphanScan }));
  await waitFor(() => expect(api.orphanScan).toHaveBeenCalledTimes(2));
  expect(screen.queryByRole("button", { name: `${t().cleanup} (1)` })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: t().cancelScan }));
  await act(async () => { finish([]); });
  expect(await screen.findByRole("status")).toHaveProperty("textContent", t().scanCancelledIncomplete);
  expect(screen.queryByText(t().orphanScanEmpty)).toBeNull();
  expect(toast.success).toHaveBeenCalledTimes(1);
  expect(onError).not.toHaveBeenCalled();
});

it.each(["cancelled", "failed"])("retains focus on the scan introduction after a %s refresh", async status => {
  render(<OrphanPage onLastReport={vi.fn()} />);
  await screen.findByRole("checkbox", { name: "fixture-dir" });
  let settle!: () => void;
  vi.mocked(api.orphanScan).mockImplementationOnce(() => new Promise((resolve, reject) => {
    settle = () => status === "failed" ? reject(new Error("scan failed")) : resolve({
      items: [], omitted: 0, completeness: { status: "cancelled", roots_scanned: 1, failed_roots: [] },
    });
  }));
  const button = screen.getByRole("button", { name: t().orphanScan });
  button.focus();
  fireEvent.click(button);
  await waitFor(() => expect(api.orphanScan).toHaveBeenCalledTimes(2));
  const intro = screen.getByText(t().orphanPageHint);
  expect(document.activeElement).toBe(intro);
  await act(async () => settle());
  expect(button).toHaveProperty("disabled", false);
  expect(document.activeElement).toBe(intro);
  expect(api.fullCleanup).not.toHaveBeenCalled();
});
