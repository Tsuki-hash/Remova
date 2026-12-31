// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { InventoryWorkspace } from "../components/InventoryWorkspace";
import { api } from "../lib/api";
import { getConfirm, settleConfirm } from "../lib/confirm";
import { t } from "../i18n";
import { toast } from "../lib/toast";
import type { InventoryComparison } from "../types";

vi.mock("../lib/api", () => ({
  api: {
    beginAssociationScan: vi.fn(async () => 42), cancelAssociationScan: vi.fn(async () => true),
    associationScanProgress: vi.fn(async () => null), compareInventory: vi.fn(),
    updateBaseline: vi.fn(async () => {}), matchPrevious: vi.fn(), closeLeftoverLocator: vi.fn(async () => {}), closeInventory: vi.fn(async () => {}),
  },
}));
const item = { source: "HKCU", registry_key: "HKCU\\Example", name: "Example", location: "C:\\Apps\\Example",
  aliases: [], version: "1", publisher: "Sample" };
const data: InventoryComparison = {
  id: "first-read", state: "first", captured_at: 10000, previous: null, path: "fixture.json",
  coverage: { status: "complete", roots_scanned: 4, failed_roots: [] }, items: [item], changes: [],
};
const comparison: InventoryComparison = { ...data, state: "ready", previous: 9000, items: [],
  changes: [{ kind: "missing", before: item, after: null, moved: false, version_changed: false }] };
const onOrphans = vi.fn();
function open() {
  return render(<InventoryWorkspace apps={[]} onSelect={vi.fn()} onOrphans={onOrphans} onBack={vi.fn()} />);
}
beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.compareInventory).mockResolvedValue(data);
});
afterEach(() => { cleanup(); settleConfirm(false); });

it("starts with a short explanation and only renders software records on request", async () => {
  const view = open();
  await screen.findByText(t().inventoryFirstHint);
  expect(view.baseElement.querySelectorAll(".inspect-record")).toHaveLength(0);
  expect(screen.queryByText(data.path)).toBeNull();
  fireEvent.click(screen.getByText(new RegExp(t().inventorySnapshot + " · 1")));
  await waitFor(() => expect(view.baseElement.querySelectorAll(".inspect-record")).toHaveLength(1));
  expect(api.updateBaseline).not.toHaveBeenCalled();
});

it("allows declining the first save and independently opening orphans", async () => {
  open();
  await screen.findByText(t().inventoryFirstHint);
  fireEvent.click(screen.getByRole("button", { name: t().inventoryFirst }));
  expect(getConfirm()?.message).toContain(data.path);
  await act(async () => settleConfirm(false));
  fireEvent.click(screen.getByRole("button", { name: new RegExp(t().inventoryOrphans) }));
  expect(onOrphans).toHaveBeenCalledOnce();
  expect(api.updateBaseline).not.toHaveBeenCalled();
});
it("confirms the captured snapshot and reloads after saving", async () => {
  open();
  fireEvent.click(await screen.findByRole("button", { name: t().inventoryFirst }));
  await act(async () => settleConfirm(true));
  expect(api.updateBaseline).toHaveBeenCalledWith("first-read", false);
  expect(api.compareInventory).toHaveBeenCalledTimes(2);
  expect(api.closeInventory).toHaveBeenCalledWith("first-read");
});
it("matches a row by session only, and discloses lost clues before clearing", async () => {
  vi.mocked(api.compareInventory).mockResolvedValueOnce(comparison);
  vi.mocked(api.matchPrevious).mockResolvedValueOnce({ match: { candidate_id: "fresh" } });
  open();
  fireEvent.click(await screen.findByText(t().inventoryMatch));
  await screen.findByText(t().inventoryMatchOk);
  expect(api.matchPrevious).toHaveBeenCalledWith("first-read", 0, 42);
  fireEvent.click(screen.getByText(t().inventoryClear));
  expect(getConfirm()?.message).toContain(t().inventoryLost + " · 1");
  await act(async () => settleConfirm(true));
  expect(api.updateBaseline).toHaveBeenCalledWith("first-read", true);
  expect(screen.queryByText(t().inventoryMatchOk)).toBeNull();
});
it("clears a previous result on unavailable sources and hides raw errors", async () => {
  vi.mocked(api.compareInventory).mockResolvedValueOnce(comparison).mockRejectedValueOnce("private marker");
  open();
  await screen.findByText(t().inventoryMatch);
  fireEvent.click(screen.getByText(t().refreshEvidence));
  await screen.findByText(t().inventoryRetry);
  expect(document.body.textContent).not.toContain(item.location);
  expect(document.body.textContent).not.toContain("private marker");
  expect(api.updateBaseline).not.toHaveBeenCalled();
});
it("retires a late session even after leaving", async () => {
  let finish!: (data: InventoryComparison) => void;
  const pending = new Promise<InventoryComparison>(resolve => { finish = resolve; });
  vi.mocked(api.compareInventory).mockReturnValueOnce(pending);
  const { unmount } = open();
  await waitFor(() => expect(api.compareInventory).toHaveBeenCalled());
  unmount();
  finish(data);
  await waitFor(() => expect(api.closeInventory).toHaveBeenCalledWith(data.id));
});

it("preserves the original change number and resolves a reversed alias without mounting a folded snapshot",async()=>{
  const records=Array.from({length:52},(_,i)=>({...item,name:"Test "+i,registry_key:"key"+i,aliases:["alias"+i]}));
  const apps=records.map(row=>({...row,registry_key:row.aliases[0]!,install_location:row.location,
    display_icon:"",install_date:"",quiet_uninstall_string:"",uninstall_string:"",estimated_size_kb:0})).reverse();
  const changes=records.map((after,i)=>({...comparison.changes[0]!,kind:i===51?"missing" as const:"changed" as const,
    before:after,after:i===51?null:after}));
  const select=vi.fn();
  vi.mocked(api.compareInventory).mockResolvedValue({...comparison,items:records,changes});
  vi.mocked(api.matchPrevious).mockResolvedValue("occupied");
  const v=render(<InventoryWorkspace apps={apps} onSelect={select} onOrphans={onOrphans} onBack={vi.fn()}/>);
  await screen.findByText(t().inventoryNext);
  expect(v.baseElement.querySelectorAll("details .inspect-record")).toHaveLength(0);
  fireEvent.click(screen.getByText(t().inventoryNext));
  const buttons=screen.getAllByText(t().inventoryCurrentDetails);
  fireEvent.click(buttons[0]!);
  expect(select).toHaveBeenLastCalledWith(apps[51]);
  fireEvent.click(buttons.at(-1)!);
  expect(select).toHaveBeenLastCalledWith(apps[1]);
  fireEvent.click(screen.getByText(t().inventoryMatch));
  await waitFor(()=>expect(api.matchPrevious).toHaveBeenCalledWith(comparison.id,51,42));
  fireEvent.click(v.baseElement.querySelector("summary")!);
  await waitFor(()=>expect(v.baseElement.querySelectorAll("details .inspect-record")).toHaveLength(50));
  fireEvent.click(screen.getByText(t().inventoryNext));
  expect(v.baseElement.querySelectorAll("details .inspect-record")).toHaveLength(52);
});

it("hands off one hint and restores the exact record beyond the first 50 rows", async () => {
  vi.mocked(api.compareInventory).mockResolvedValue(comparison);
  vi.mocked(api.matchPrevious).mockResolvedValueOnce({ match: { candidate_id: "focus" } });
  const locate = vi.fn();
  const props = { apps: [], onSelect: vi.fn(), onOrphans, onBack: vi.fn(), onLocate: locate };
  const page = render(<InventoryWorkspace {...props} />);
  fireEvent.click(await screen.findByText(t().inventoryMatch));
  fireEvent.click(await screen.findByText(t().locateLeftover));
  expect(locate).toHaveBeenCalledWith("focus", { previous: 9000, entry: item });
  page.unmount();
  expect(api.closeLeftoverLocator).not.toHaveBeenCalled();
  const others = Array.from({ length: 50 }, (_, i) => ({ ...comparison.changes[0]!,
    before: { ...item, registry_key: String(i) } }));
  vi.mocked(api.compareInventory).mockResolvedValue({ ...comparison, changes: [...others, ...comparison.changes] });
  render(<InventoryWorkspace {...props} anchor={{ previous: 9000, entry: item }} />);
  await waitFor(() => expect(screen.getAllByText(t().inventoryMatch)).toHaveLength(51));
  expect(document.activeElement).toBe(screen.getAllByText(t().inventoryMatch)[50]);
});

it("lets a failed stop be retried and clears the prior warning when checking again", async () => {
  const L = t();
  vi.mocked(api.compareInventory).mockResolvedValueOnce(comparison);
  let resolve!: () => void;
  vi.mocked(api.matchPrevious).mockImplementationOnce(() => new Promise(done => {
    resolve = () => done("no_match");
  })).mockResolvedValueOnce({ match: { candidate_id: "retry" } });
  const failed = vi.spyOn(toast, "error").mockImplementation(() => 0);
  try {
    open();
    const match = await screen.findByText(L.inventoryMatch);
    fireEvent.click(match);
    await waitFor(() => expect(api.matchPrevious).toHaveBeenCalledOnce());
    vi.mocked(api.cancelAssociationScan).mockRejectedValueOnce("scan:busy");
    await act(async () => fireEvent.click(screen.getByText(L.cancel)));
    expect.soft(failed).toHaveBeenCalledOnce();
    await act(async () => fireEvent.click(screen.getByText(L.cancel)));
    await act(async () => resolve());
    expect(screen.getByText(L.scanCancelledIncomplete)).toBeTruthy();
    fireEvent.click(match);
    await screen.findByText(L.inventoryMatchOk);
    expect(screen.queryByText(L.scanCancelledIncomplete)).toBeNull();
  } finally { failed.mockRestore(); }
});
