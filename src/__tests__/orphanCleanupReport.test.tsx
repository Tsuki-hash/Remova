// @vitest-environment jsdom
import { StrictMode, useState } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { OrphanPage } from "../components/OrphanPage";
import { api } from "../lib/api";
import { requestConfirmEx } from "../lib/confirm";
import { getToasts, toast } from "../lib/toast";
import { setLang, t } from "../i18n";
import type { CleanupItem, FullCleanupReport } from "../types";

vi.mock("../lib/api", () => ({ api: {
  beginAssociationScan: vi.fn(async () => 101),
  cancelAssociationScan: vi.fn(async () => {}),
  associationScanProgress: vi.fn(async () => null),
  orphanScan: vi.fn(), fullCleanup: vi.fn(), isElevated: vi.fn(),
} }));
vi.mock("../lib/confirm", () => ({ requestConfirmEx: vi.fn(async () => ({ ok: true, checked: false })) }));

const keptPath = "C:\\Apps\\Reused";
const removedPath = "C:\\Apps\\OldCache";
const ownerChanged = "orphan directory now has an installed owner; scan again";
const ownerUnverified = "orphan ownership could not be verified; scan again";
const item = (path: string): CleanupItem => ({ path, kind: "dir", score: 90,
  confidence: "confirmed", risk: "low", reason: "", evidence: [] });
const complete = { status: "complete" as const, roots_scanned: 4, failed_roots: [] };

function Harness() {
  const [report, setReport] = useState<FullCleanupReport | null>(null);
  return <OrphanPage lastReport={report} onLastReport={setReport} />;
}

beforeEach(() => { vi.resetAllMocks(); vi.useFakeTimers(); });
afterEach(() => { cleanup(); toast.clear(); vi.useRealTimers(); setLang("zh"); });

it("keeps the current permission result across translations of one projected orphan report",async()=>{
  const {visibleReport}=await import("../lib/reportVisibility");
  const original:FullCleanupReport={
    app_name:"Fixture",dry_run:false,backup_dir:"",uninstall_ok:false,uninstall_message:"",
    deleted:0,failed:2,skipped:0,aborted:false,restore_point_ok:false,restore_point_msg:"",errors:[],
    item_details:[keptPath,removedPath].map(path=>({path,kind:"dir",status:"failed",message:"os error 5"})),
  };
  vi.mocked(api.isElevated).mockResolvedValue(true);
  const draw=(source:FullCleanupReport)=>{
    const data=visibleReport(source,[],null,[],[],[removedPath],t().backendAppIgnored);
    expect(data?.item_details.map(row=>row.path)).toEqual([keptPath]);
    return <OrphanPage lastReport={data} onLastReport={vi.fn()}/>;
  };
  const view=render(draw(original));
  await act(async()=>{});
  expect(api.isElevated).toHaveBeenCalledOnce();
  setLang("en");
  view.rerender(draw(original));
  await act(async()=>{});
  expect.soft(api.isElevated).toHaveBeenCalledOnce();
  view.rerender(draw({...original}));
  await act(async()=>{});
  expect(api.isElevated).toHaveBeenCalledTimes(2);
});

it("clears old results and retires a confirmation after scope changes", async () => {
  vi.mocked(api.orphanScan).mockResolvedValueOnce({
    items: [item(keptPath)], omitted: 0, completeness: complete, cleanup_allowed: true, scope_revision: 73,
  });
  let confirm!: (response: { ok: boolean; checked: boolean }) => void;
  vi.mocked(requestConfirmEx).mockImplementationOnce(() => new Promise(resolve => { confirm = resolve; }));
  render(<Harness />);
  await act(async () => {});
  fireEvent.click(screen.getByRole("checkbox",{name:keptPath}));
  fireEvent.click(screen.getByRole("button", { name: `${t().cleanup} (1)` }));
  fireEvent.click(screen.getByRole("checkbox", { name: t().orphanExtendedScope }));
  await act(async () => { confirm({ ok: true, checked: false }); });
  expect(api.fullCleanup).not.toHaveBeenCalled();
  expect(screen.queryByRole("checkbox", { name: keptPath })).toBeNull();
});

it("shows cleanup progress while the native write is pending and retains a rejected result", async () => {
  const L = t();
  vi.mocked(api.orphanScan).mockResolvedValueOnce({
    items: [item(keptPath)], omitted: 0, completeness: complete, cleanup_allowed: true, scope_revision: 73,
  });
  let rejectCleanup!: (reason: Error) => void;
  vi.mocked(api.fullCleanup).mockReturnValueOnce(new Promise((_, reject) => { rejectCleanup = reject; }));
  render(<Harness />);
  await act(async () => {});
  fireEvent.click(screen.getByRole("checkbox", { name: keptPath }));
  const button = screen.getByRole("button", { name: `${L.cleanup} (1)` });
  await act(async () => { fireEvent.click(button); });
  expect.soft(screen.queryByText(L.regenCleaning)).toBeTruthy();
  expect(button).toHaveProperty("disabled", true);
  await act(async () => { rejectCleanup(new Error("cache:rescan")); });
  await act(async () => { await vi.advanceTimersByTimeAsync(8000); });
  expect(screen.queryByText(L.regenCleaning)).toBeNull();
  expect(screen.getByRole("alert").textContent).toBe(L.specialtyCleanupRescan);
  expect(api.orphanScan).toHaveBeenCalledOnce();
});

const cases = (["zh", "en"] as const).flatMap(lang =>
  (["owner", "unverified", "mixed"] as const).flatMap(outcome =>
    (["empty", "partial", "error"] as const).map(refresh => ({ lang, outcome, refresh }))));

it.each(cases)("keeps orphan cleanup details after $outcome and a $refresh refresh in $lang", async ({ lang, outcome, refresh }) => {
  setLang(lang);
  const items = outcome === "mixed" ? [item(keptPath), item(removedPath)] : [item(keptPath)];
  vi.mocked(api.orphanScan).mockResolvedValueOnce({ items, omitted: 0, completeness: complete,
    cleanup_allowed: true, scope_revision: 73 });
  if (refresh === "error") vi.mocked(api.orphanScan).mockRejectedValueOnce(new Error("refresh unavailable"));
  else vi.mocked(api.orphanScan).mockResolvedValueOnce({ items: [], omitted: 0,
    completeness: refresh === "empty" ? complete : { status: "partial", roots_scanned: 3, failed_roots: ["inventory:HKCU"] },
    cleanup_allowed: refresh === "empty", scope_revision: 74 });
  const message = outcome === "unverified" ? ownerUnverified : ownerChanged;
  const report: FullCleanupReport = { app_name: t().orphanScan, dry_run: false, backup_dir: "",
    uninstall_ok: false, uninstall_message: "", deleted: outcome === "mixed" ? 1 : 0,
    failed: 0, skipped: 1, delayed: 0, aborted: false, restore_point_ok: false, restore_point_msg: "",
    errors: [], item_details: [{ path: keptPath, kind: "dir", status: "skipped", message },
      ...(outcome === "mixed" ? [{ path: removedPath, kind: "dir", status: "deleted", message: "" }] : [])] };
  vi.mocked(api.fullCleanup).mockResolvedValueOnce(report);
  render(<Harness />);
  await act(async () => {});
  for(const row of items) fireEvent.click(screen.getByRole("checkbox",{name:row.path}));
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: `${t().cleanup} (${items.length})` })); });
  expect(api.fullCleanup).toHaveBeenCalledExactlyOnceWith(expect.anything(), items,
    expect.objectContaining({ cleanup_source: "orphan", scope_revision: 73, backup_enabled: false }));
  expect(api.orphanScan).toHaveBeenCalledTimes(2);
  expect(getToasts().length).toBeGreaterThan(0);
  await act(async () => { await vi.advanceTimersByTimeAsync(8000); });
  expect(getToasts()).toHaveLength(0);
  const result = screen.getByRole("region", { name: lang === "zh" ? "上次孤立清理结果" : "Last orphan cleanup result" });
  expect(within(result).getByText(t().cleanupOutcome(report.deleted, 0, 1, 0))).toBeTruthy();
  expect(within(result).getByText(t().reportNextSkipped)).toBeTruthy();
  const summary = within(result).getByText(`${t().reportSkipped} · 1`, { selector: "summary" });
  summary.focus();
  expect(document.activeElement).toBe(summary);
  fireEvent.click(summary);
  expect(summary.parentElement?.hasAttribute("open")).toBe(true);
  expect(within(result).getByText(keptPath)).toBeTruthy();
  expect(within(result).getByText(outcome === "unverified" ? t().backendOrphanOwnerUnverified : t().backendOrphanOwnerChanged)).toBeTruthy();
  expect(within(result).queryByRole("button", { name: new RegExp(t().retryFailedItems) })).toBeNull();
  expect(screen.queryByRole("button", { name: new RegExp(`^${t().cleanup}( \\([0-9]+\\))?$`) })).toBeNull();
  expect(screen.queryByRole("checkbox", { name: keptPath })).toBeNull();
  if (refresh === "empty") expect(screen.getByText(t().orphanScanEmpty)).toBeTruthy();
  if (refresh === "partial") expect(screen.getByText(t().scanCompletenessPartial)).toBeTruthy();
  if (refresh === "error") expect(screen.queryByText(t().orphanScanEmpty)).toBeNull();
  expect(api.fullCleanup).toHaveBeenCalledOnce();
});

it.each(["success", "aborted", "rejected"] as const)("waits for orphan cleanup across remounts before scanning (%s)", async result => {
  vi.useRealTimers();
  const scan = vi.mocked(api.orphanScan);
  const data = { items: [item(keptPath)], omitted: 0, completeness: complete, cleanup_allowed: true, scope_revision: 71 };
  scan.mockResolvedValue(data);
  let finish!: () => void;
  vi.mocked(api.fullCleanup).mockReturnValueOnce(new Promise((resolve, reject) => {
    finish = () => result === "rejected" ? reject(new Error("cache:rescan")) : resolve({
      app_name: "Fixture", dry_run: false, backup_dir: "", uninstall_ok: false, uninstall_message: "",
      deleted: result === "success" ? 1 : 0, failed: 0, skipped: 0, aborted: result === "aborted",
      restore_point_ok: false, restore_point_msg: "", errors: [], item_details: [],
    });
  }));
  const view = render(<Harness />);
  fireEvent.click(await screen.findByRole("checkbox", { name: keptPath }));
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: t().cleanup + " (1)" })); });
  expect(api.fullCleanup).toHaveBeenCalledOnce();
  view.unmount();
  const second = render(<Harness />);
  await act(async () => {});
  second.unmount();
  render(<Harness />);
  await act(async () => {});
  expect.soft(scan).toHaveBeenCalledOnce();
  expect.soft(screen.queryByText(t().regenCleaning)).toBeTruthy();
  expect.soft(screen.queryByRole("checkbox", { name: keptPath })).toBeNull();
  scan.mockResolvedValue({ ...data, items: result === "success" ? [] : data.items, scope_revision: 72 });
  await act(async () => finish());
  expect(scan).toHaveBeenCalledTimes(2);
  expect(api.fullCleanup).toHaveBeenCalledOnce();
  expect(screen.queryByText(t().regenCleaning)).toBeNull();
  const next = screen.queryByRole("checkbox", { name: keptPath });
  if (result === "success") expect(next).toBeNull();
  else expect(next).toHaveProperty("checked", false);
});

it.each(["zh", "en"] as const)("stops announcing deletion while refreshing the orphan list in %s", async lang => {
  setLang(lang);
  const data = { items: [item(keptPath)], omitted: 0, completeness: complete, cleanup_allowed: true, scope_revision: 12 };
  let finish!: () => void;
  vi.mocked(api.orphanScan).mockResolvedValueOnce(data).mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({ ...data, items: [] });
  }));
  vi.mocked(api.fullCleanup).mockResolvedValueOnce({ app_name: "App", dry_run: false, backup_dir: "", uninstall_ok: false,
    uninstall_message: "", deleted: 1, failed: 0, skipped: 0, aborted: false, restore_point_ok: false, restore_point_msg: "",
    errors: [], item_details: [] });
  render(<Harness />);
  await act(async () => {});
  fireEvent.click(screen.getByRole("checkbox", { name: keptPath }));
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: t().cleanup + " (1)" })); });
  expect(api.orphanScan).toHaveBeenCalledTimes(2);
  expect.soft(screen.queryByText(t().regenCleaning)).toBeNull();
  expect(screen.getByText(t().cleanupOutcome(1, 0, 0, 0))).toBeTruthy();
  await act(async () => finish());
  expect(api.fullCleanup).toHaveBeenCalledOnce();
});

it("consumes a hint once and reveals the twelfth row without selecting or cleaning", async () => {
  const items = Array.from({ length: 12 }, (_, i) => item(keptPath + String(i).padStart(2, "0")));
  vi.mocked(api.orphanScan).mockResolvedValue({ items, omitted: 0, completeness: complete,
    cleanup_allowed: true, scope_revision: 72, location: { state: "located", item_index: 11 } });
  const request = { id: "focus", source: "inventory" as const };
  render(<StrictMode><OrphanPage request={request} onLastReport={vi.fn()} /></StrictMode>);
  await act(async () => {});
  expect(api.orphanScan).toHaveBeenCalledExactlyOnceWith(101, false, "focus");
  const check = screen.getByLabelText(items[11]!.path);
  expect(check.closest(".remova-orphan-item")?.contains(document.activeElement)).toBe(true);
  expect(screen.getByText(t().locatedInventory)).toBeTruthy();
  expect(screen.queryAllByRole("checkbox", { checked: true })).toHaveLength(0);
  expect(api.fullCleanup).not.toHaveBeenCalled();
});

it.each([[-1, 0], [1, 0], [0, 1]])("keeps a failed directed scan read-only (%i, %i)", async (index, omitted) => {
  vi.mocked(api.orphanScan).mockResolvedValue({ items: [item(keptPath)], omitted, completeness: complete,
    cleanup_allowed: true, scope_revision: 72, location: { state: "located", item_index: index } });
  render(<OrphanPage request={{ id: "bad", source: "inventory" }} onLastReport={vi.fn()} />);
  await act(async () => {});
  expect(screen.queryByLabelText(keptPath)).toBeNull();
  expect(api.orphanScan).toHaveBeenCalledOnce();
});

it.each(["scan:busy", "update:busy", "scan:cancelled", "inventory:stale", "unavailable"])(
  "distinguishes a rejected lookup from a changed record (%s)", async code => {
    vi.mocked(api.orphanScan).mockRejectedValueOnce(code);
    if (code === "update:busy") setLang("en");
    render(<OrphanPage request={{ id: "lookup", source: "review" }} onLastReport={vi.fn()} />);
    await act(async () => {});
    const L = t();
    const expected = code.endsWith(":busy") ? L.taskBusy : code === "scan:cancelled" ?
      L.scanCancelledIncomplete : code === "inventory:stale" ? L.locatorStale : L.inventoryIncomplete;
    expect(screen.getAllByText(expected).length).toBeGreaterThan(0);
    if (code !== "inventory:stale") expect(screen.queryByText(L.locatorStale)).toBeNull();
    expect(api.fullCleanup).not.toHaveBeenCalled();
  });

it("does not take focus back from a control chosen during the lookup", async () => {
  let finish!: () => void;
  vi.mocked(api.orphanScan).mockImplementationOnce(() => new Promise(done => {
    finish = () => done({ items: [item(keptPath)], omitted: 0, completeness: complete,
      cleanup_allowed: true, scope_revision: 72, location: { state: "located", item_index: 0 } });
  }));
  render(<><button>External</button><OrphanPage request={{ id: "focus", source: "review" }} onLastReport={vi.fn()} /></>);
  await act(async () => {});
  const chosen = screen.getByText("External");
  chosen.focus();
  await act(async () => finish());
  expect(screen.getByText(t().locatedReview)).toBeTruthy();
  expect(document.activeElement).toBe(chosen);
});
