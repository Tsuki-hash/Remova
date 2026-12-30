// @vitest-environment jsdom
// Read-only global CLI package inventory panel.
import { afterEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { CliGlobalsPanel } from "../components/CliGlobalsPanel";
import { api } from "../lib/api";
import { requestConfirmEx } from "../lib/confirm";
import { toast } from "../lib/toast";
import { setLang, t } from "../i18n";

const complete = { status: "complete" as const, roots_scanned: 1, failed_roots: [] };

vi.mock("../lib/api", () => ({
  api: {
    cliGlobals: vi.fn(),
    beginAssociationScan: vi.fn(async () => 51),
    cancelAssociationScan: vi.fn(async () => true),
    associationScanProgress: vi.fn(async () => null),
    estimateCliGlobalSize: vi.fn(),
    openPath: vi.fn(),
    removeNpmGlobals: vi.fn(),
    manageYarnClassic: vi.fn(async () => "unavailable"),
    cliResidue: vi.fn(async () => ({ entries: [], completeness: { status: "complete", roots_scanned: 3, failed_roots: [] } })),
  },
}));
vi.mock("../lib/confirm", () => ({
  requestConfirmEx: vi.fn(async () => ({ ok: true, checked: false })),
}));
vi.mock("../lib/toast", () => ({
  toast: { success: vi.fn(), error: vi.fn(), info: vi.fn() },
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  setLang("zh");
});


it("limits completeness feedback to a received CLI response",async()=>{
  vi.mocked(api.cliGlobals).mockRejectedValueOnce(new Error("fixture unavailable"));
  render(<CliGlobalsPanel onClose={vi.fn()}/>);
  expect(screen.queryByText(t().scanCompletenessUnknown)).toBeNull();
  await waitFor(()=>expect(api.cliGlobals).toHaveBeenCalled());
  expect(screen.queryByText(t().scanCompletenessUnknown)).toBeNull();
  expect(screen.queryByText("not_scanned")).toBeNull();
});

it("retains the Yarn refusal while fetching a fresh inventory",async()=>{
  const L=t();
  const item = { manager:"yarn",name:"example",version:"2",path:"C:/Yarn/example",yarn_direct:true,object_id:"fixture",size_kb:10,size_capped:false };
  vi.mocked(api.cliGlobals).mockResolvedValue({items:[item],completeness:complete,omitted:0,notes:[]});
  vi.mocked(api.manageYarnClassic).mockResolvedValueOnce("ready")
    .mockRejectedValueOnce(Error("read only")).mockResolvedValueOnce("ready");
  const current = render(<CliGlobalsPanel onClose={vi.fn()}/>);
  fireEvent.click(await screen.findByRole("button",{name:L.cliYarnReview(item.name)}));
  fireEvent.click(await screen.findByRole("button",{name:L.cliYarnBackupRemove}));
  await waitFor(()=>expect(api.cliGlobals).toHaveBeenCalledTimes(2));
  const receipt = screen.getByRole("alert",{name:L.actionResult});
  expect(receipt.textContent).toContain(L.cliYarnActionFailed);
  expect(receipt.textContent).toContain("read only");
  expect(receipt.textContent).toContain(item.name);
  setLang("en");
  current.rerender(<CliGlobalsPanel onClose={vi.fn()}/>);
  expect(receipt.textContent).toContain(t().cliYarnActionFailed);
  expect(api.manageYarnClassic).toHaveBeenCalledTimes(3);
});

it.each(["zh", "en"] as const)("rechecks Yarn backup ownership before offering writes in %s", async lang => {
  setLang(lang);
  const L = t();
  const status = vi.mocked(api.manageYarnClassic);
  let rejectRead!: (reason: Error) => void;
  status.mockResolvedValueOnce("backup")
    .mockImplementationOnce(() => new Promise((_resolve, reject) => { rejectRead = reject; }))
    .mockResolvedValueOnce("recovery");
  vi.mocked(api.cliGlobals).mockResolvedValue({ items: [], omitted: 0, notes: [], completeness: complete });
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  expect(await screen.findByRole("button", { name: L.cliYarnDiscard })).toBeTruthy();
  const refresh=screen.getByRole("button", { name: L.manageReload });
  refresh.focus();
  fireEvent.click(refresh);
  expect(document.activeElement?.textContent).toBe(L.cliTitle);
  await waitFor(() => expect(status).toHaveBeenCalledTimes(2));
  expect(screen.queryByRole("button", { name: L.cliYarnDiscard })).toBeNull();
  await act(async () => rejectRead(new Error("relative open NTSTATUS c000050b")));
  const error = await screen.findByRole("alert");
  expect(error.textContent).toContain(L.backendReparse);
  expect(error.textContent).not.toContain("NTSTATUS");
  expect(screen.queryByRole("button", { name: L.restore })).toBeNull();
  expect(screen.queryByRole("button", { name: L.cliYarnDiscard })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: L.manageReload }));
  expect(await screen.findByRole("button", { name: L.restore })).toBeTruthy();
  expect(screen.queryByRole("button", { name: L.cliYarnDiscard })).toBeNull();
  expect(status.mock.calls.map(([action]) => action.kind)).toEqual(["status", "status", "status"]);
  expect(requestConfirmEx).not.toHaveBeenCalled();
});

it("keeps hidden npm selections out of the pnpm command view", async () => {
  vi.mocked(api.cliGlobals).mockResolvedValue({
    items: [
      { manager: "npm", name: "one", path: "C:\\npm\\node_modules\\one", version: "1", object_id: "1", size_kb: 4, size_capped: false },
      { manager: "pnpm", name: "two", path: "C:\\pnpm\\two.cmd", version: null, size_kb: 0, size_capped: false },
    ],
    notes: [], omitted: 0, completeness: complete,
  });
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("checkbox", { name: "one" }));
  fireEvent.click(screen.getByRole("button", { name: "pnpm" }));
  expect(screen.queryByRole("checkbox", { name: "one" })).toBeNull();
  expect(screen.queryByRole("button", { name: t().cliRemove })).toBeNull();
  expect(screen.getByText("two")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "npm" }));
  expect(screen.getByRole("checkbox", { name: "one" })).toHaveProperty("checked", true);
  expect(api.removeNpmGlobals).not.toHaveBeenCalled();
});

it("groups the inventory by manager and opens the root folder", async () => {
  vi.mocked(api.cliGlobals).mockResolvedValue({
    items: [
      { manager: "npm", name: "@scope/tool", version: "1.0.0", path: "C:\\npm\\node_modules\\@scope\\tool", size_kb: 900, size_capped: false },
      { manager: "npm", name: "typescript", version: "5.6.0", path: "C:\\npm\\node_modules\\typescript", size_kb: 40_000, size_capped: false },
      { manager: "pnpm", name: "rimraf", version: null, path: "C:\\pnpm\\rimraf.cmd", size_kb: 0, size_capped: false },
    ],
    omitted: 0,
    notes: ["yarn"],
    completeness: { status: "complete", roots_scanned: 2, failed_roots: [] },
  });
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  const L = t();
  expect(await screen.findByText("typescript")).toBeTruthy();
  expect(screen.getByText("@scope/tool")).toBeTruthy();
  expect(screen.getByText("rimraf")).toBeTruthy();
  expect(screen.getByText(L.cliNoRoot("yarn"))).toBeTruthy();
  // No size column for pnpm shims.
  expect(screen.queryByText("0 B")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: L.cliOpenRoot("npm") }));
  await waitFor(() => expect(api.openPath).toHaveBeenCalledWith("C:\\npm"));
});

it.each([true,false])("localizes the in-flight and settled package measurement, success=%s", async ok => {
  const path = "C:\\npm\\node_modules\\tool";
  vi.mocked(api.cliGlobals).mockResolvedValue({items:[{manager:"npm",name:"tool",version:null,path,size_kb:0,size_capped:true}],
    omitted:0,notes:[],completeness:complete});
  let finish!: () => void;
  vi.mocked(api.estimateCliGlobalSize).mockImplementationOnce(()=>new Promise((resolve,reject)=>{
    finish=()=>ok ? resolve({kb:0,capped:false}) : reject(new Error("measure failed"));
  }));
  const close=vi.fn();
  const view=render(<CliGlobalsPanel onClose={close}/>);
  fireEvent.click(await screen.findByRole("button",{name:t().cliMeasurePackage("tool")}));
  await waitFor(()=>expect(finish).toBeTypeOf("function"));
  expect(screen.getByText(t().cliMeasuringPackage("tool"))).toBeTruthy();
  setLang("en");
  view.rerender(<CliGlobalsPanel onClose={close}/>);
  expect.soft(Boolean(screen.queryByText(t().cliMeasuringPackage("tool")))).toBe(true);
  await act(async()=>finish());
  const notice=()=> ok ? t().cliMeasurementDone("tool","0 B") : t().cliMeasurementFailed("tool");
  expect.soft(Boolean(screen.queryByText(notice()))).toBe(true);
  setLang("zh");
  view.rerender(<CliGlobalsPanel onClose={close}/>);
  expect(screen.getByText(notice())).toBeTruthy();
  expect(api.estimateCliGlobalSize).toHaveBeenCalledExactlyOnceWith(path);
});

it.each(["restore","discard"] as const)("cancelling Yarn %s sends no package action",async kind=>{
  vi.mocked(api.cliGlobals).mockResolvedValue({items:[],omitted:0,notes:[],completeness:complete});
  vi.mocked(api.manageYarnClassic).mockResolvedValueOnce("backup");
  vi.mocked(requestConfirmEx).mockResolvedValueOnce({ok:false,checked:false});
  render(<CliGlobalsPanel onClose={vi.fn()}/>);
  const label=kind==="restore"?t().restore:t().cliYarnDiscard;
  const button=await screen.findByRole("button",{name:label});
  fireEvent.click(button);
  await waitFor(()=>expect(button).toHaveProperty("disabled",false));
  expect(requestConfirmEx).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    title:label,confirmLabel:label,danger:true,message:kind==="restore"?t().cliYarnRestoreConfirm:t().cliYarnDiscardConfirm,
  }));
  expect(api.manageYarnClassic).toHaveBeenCalledExactlyOnceWith({kind:"status"});
  expect(api.removeNpmGlobals).not.toHaveBeenCalled();
});

it("can measure a package marked unmeasured without rerunning the inventory", async () => {
  const path = "C:\\npm\\node_modules\\tool";
  vi.mocked(api.cliGlobals).mockResolvedValue({
    items: [{ manager: "npm", name: "tool", version: null, path, size_kb: 0, size_capped: true }],
    omitted: 0, notes: [], completeness: { status: "complete", roots_scanned: 1, failed_roots: [] },
  });
  vi.mocked(api.estimateCliGlobalSize).mockResolvedValue({ kb: 0, capped: false });
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  const measure = await screen.findByRole("button", { name: t().cliMeasurePackage("tool") });
  measure.focus();
  fireEvent.click(measure);
  await waitFor(() => expect(screen.queryByText(t().cliSizeNotMeasured)).toBeNull());
  expect(document.activeElement).toBe(screen.getByText("0 B"));
  expect(screen.getByText(t().cliMeasurementDone("tool", "0 B"))).toBeTruthy();
  expect(api.estimateCliGlobalSize).toHaveBeenCalledWith(path);
  expect(api.cliGlobals).toHaveBeenCalledOnce();
});

it("measures the new version after an older request on the same path finishes", async () => {
  const L = t();
  const payload = {
    items: [{ manager: "npm", name: "tool", version: "1", path: "C:\\npm\\node_modules\\tool", size_kb: 0, size_capped: true }],
    omitted: 0, notes: [], completeness: { status: "complete" as const, roots_scanned: 1, failed_roots: [] },
  };
  vi.mocked(api.cliGlobals).mockResolvedValueOnce(payload)
    .mockResolvedValueOnce({ ...payload, items: [{ ...payload.items[0]!, version: "2" }] });
  let finishOld!: (size: { kb: number; capped: boolean }) => void;
  vi.mocked(api.estimateCliGlobalSize).mockImplementationOnce(() => new Promise(resolve => { finishOld = resolve; }))
    .mockResolvedValueOnce({ kb: 24, capped: false });
  const first = render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: L.cliMeasurePackage("tool") }));
  first.unmount();
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: L.cliMeasurePackage("tool") }));
  expect(api.estimateCliGlobalSize).toHaveBeenCalledTimes(1);
  await act(async () => { finishOld({ kb: 12, capped: false }); });
  expect(api.estimateCliGlobalSize).toHaveBeenCalledTimes(2);
  expect(screen.getByText("24 KB")).toBeTruthy();
  expect(screen.queryByText("12 KB")).toBeNull();
});

it.each([false, true])("drops a queued size request on close when the old request fails: %s", async fails => {
  const firstItem = { manager: "npm", name: "tool", version: "1", path: "C:\\npm\\node_modules\\tool", size_kb: 0, size_capped: true };
  const inventory = { items: [firstItem], omitted: 0, notes: [], completeness: complete };
  vi.mocked(api.cliGlobals).mockResolvedValueOnce(inventory)
    .mockResolvedValueOnce({ ...inventory, items: [{ ...firstItem, version: "2" }] });
  let finish!: () => void;
  vi.mocked(api.estimateCliGlobalSize).mockImplementationOnce(() => new Promise((resolve, reject) => {
    finish = () => fails ? reject(new Error("old request failed")) : resolve({ kb: 12, capped: false });
  }));
  const first = render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: t().cliMeasurePackage("tool") }));
  first.unmount();
  const second = render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: t().cliMeasurePackage("tool") }));
  second.unmount();
  await act(async () => { finish(); });
  expect(api.estimateCliGlobalSize).toHaveBeenCalledOnce();
});

it("retries only CLI residue and keeps focus through repeated failure and recovery", async () => {
  const L = t();
  vi.mocked(api.cliGlobals).mockResolvedValueOnce({ items: [], omitted: 0, notes: [], completeness: complete });
  vi.mocked(api.cliResidue).mockRejectedValueOnce(new Error("scan failed"))
    .mockRejectedValueOnce(new Error("scan failed again"));
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  const retry = await screen.findByRole("button", { name: L.cliResidueRetry });
  retry.focus();
  fireEvent.click(retry);
  await waitFor(() => expect(retry.getAttribute("aria-disabled")).toBe("false"));
  expect(document.activeElement).toBe(retry);
  fireEvent.click(retry);
  expect(await screen.findByText(L.cliResidueLoaded)).toBe(document.activeElement);
  expect(screen.queryByText(L.cliResidueFailed)).toBeNull();
  expect(api.cliGlobals).toHaveBeenCalledOnce();
  expect(api.cliResidue).toHaveBeenCalledTimes(3);
});

it("moves focus from the removed residue retry to the result after a full refresh", async () => {
  const L = t();
  const entry = { manager: "yarn", name: "tool", version: null, path: "C:\\Yarn\\node_modules\\tool", yarn_direct: true, object_id: "yarn-fixture", size_kb: 0, size_capped: true };
  vi.mocked(api.cliGlobals).mockResolvedValue({ items: [entry], omitted: 0, notes: [], completeness: complete });
  vi.mocked(api.cliResidue).mockRejectedValueOnce(new Error("scan failed"));
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  const retry = await screen.findByRole("button", { name: L.cliResidueRetry });
  fireEvent.click(await screen.findByRole("button", { name: L.cliYarnReview("tool") }));
  const refresh = screen.getByRole("button", { name: L.cliRefreshPackages });
  retry.focus();
  fireEvent.click(refresh);
  expect(await screen.findByText(L.cliResidueLoaded)).toBe(document.activeElement);
  expect(screen.queryByRole("button", { name: L.cliResidueRetry })).toBeNull();
  expect(api.cliGlobals).toHaveBeenCalledTimes(2);
});

it.each(["backup", "recovery", "discard_pending"] as const)("opens the active Yarn %s section", async state => {
  const L = t();
  vi.mocked(api.cliGlobals).mockResolvedValueOnce({
    items: [{ manager: "yarn", name: "tool", version: "1", path: "C:\\Yarn\\node_modules\\tool",
      yarn_direct: true, object_id: "yarn-fixture", size_kb: 1, size_capped: false }],
    omitted: 0, notes: [], completeness: complete,
  });
  vi.mocked(api.manageYarnClassic).mockResolvedValueOnce(state);
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  const backup = await screen.findByRole("region", { name: L.cliYarnBackup });
  fireEvent.click(screen.getByRole("button", { name: L.cliYarnReview("tool") }));
  expect(document.activeElement).toBe(backup);
  expect(screen.queryByRole("region", { name: L.cliYarnReview("tool") })).toBeNull();
});

it.each([false, true])("refreshes the newer Yarn selection, handling a version change: %s", async changed => {
  const L = t();
  const tool = { manager: "yarn", name: "tool", version: "1", path: "C:\\Yarn\\node_modules\\tool",
    yarn_direct: true, object_id: "yarn-fixture", size_kb: 1, size_capped: false };
  const newer = { ...tool, name: "another", path: "C:\\Yarn\\node_modules\\another" };
  const inventory = { items: [tool, newer], omitted: 0, notes: [], completeness: complete };
  let finish!: (data: Awaited<ReturnType<typeof api.cliGlobals>>) => void;
  vi.mocked(api.cliGlobals).mockResolvedValueOnce(inventory)
    .mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: L.cliYarnReview("tool") }));
  fireEvent.click(screen.getByRole("button", { name: L.cliRefreshPackages }));
  fireEvent.click(screen.getByRole("button", { name: L.cliYarnReview("another") }));
  await waitFor(() => expect(api.cliGlobals).toHaveBeenCalledTimes(2));
  await act(async () => { finish({ ...inventory, items: [tool, changed ? { ...newer, version: "2" } : newer] }); });
  expect(screen.queryByRole("region", { name: L.cliYarnReview("tool") })).toBeNull();
  const review = screen.queryByRole("region", { name: L.cliYarnReview("another") });
  if (changed) expect(review).toBeNull();
  expect(document.activeElement).toBe(changed ? screen.getByRole("heading", { name: L.cliTitle }) : review);
});

it("holds a single measurement while a newer inventory request is pending", async () => {
  const L = t();
  const payload: Awaited<ReturnType<typeof api.cliGlobals>> = {
    items: [{ manager: "yarn", name: "tool", version: null, path: "C:\\Yarn\\node_modules\\tool",
      yarn_direct: true, object_id: "yarn-fixture", size_kb: 0, size_capped: true }],
    omitted: 0, notes: [], completeness: { status: "complete", roots_scanned: 1, failed_roots: [] },
  };
  let inventory!: (value: typeof payload) => void;
  vi.mocked(api.cliGlobals).mockResolvedValueOnce(payload)
    .mockImplementationOnce(() => new Promise(resolve => { inventory = resolve; }));
  let measurement!: (value: { kb: number; capped: boolean }) => void;
  vi.mocked(api.estimateCliGlobalSize).mockImplementationOnce(() => new Promise(resolve => { measurement = resolve; }));
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  const button = await screen.findByRole("button", { name: L.cliMeasurePackage("tool") });
  fireEvent.click(button);
  fireEvent.click(screen.getByRole("button", { name: L.cliYarnReview("tool") }));
  fireEvent.click(await screen.findByRole("button", { name: L.cliRefreshPackages }));
  fireEvent.click(button);
  expect(api.estimateCliGlobalSize).toHaveBeenCalledOnce();
  await act(async () => { measurement({ kb: 12, capped: false }); });
  expect(screen.getByText(L.cliSizeNotMeasured)).toBeTruthy();
  await act(async () => { inventory(payload); });
  expect(button.getAttribute("aria-disabled")).toBe("false");
});

it("marks capped results without errors as partial", async()=>{
  vi.mocked(api.cliGlobals).mockResolvedValueOnce({items:[],notes:[], omitted:5, completeness:{status:"complete",roots_scanned:1,failed_roots:[]}});
  const view=render(<CliGlobalsPanel onClose={vi.fn()}/>);
  expect(await screen.findByText(t().scanOmitted(5))).toBeTruthy();
  expect(view.container.querySelector("[data-scan-state]")?.getAttribute("data-scan-state")).toBe("partial");
  expect(screen.queryByText(t().cliEmpty)).toBeNull();
});

it.each(["failed","partial","cancelled"] as const)("avoids claiming empty inventory for %s", async status=>{
  vi.mocked(api.cliGlobals).mockResolvedValueOnce({items:[],notes:[], omitted:0, completeness:{status,roots_scanned:0,failed_roots:["unreadable"]}});
  render(<CliGlobalsPanel onClose={vi.fn()}/>);
  expect(await screen.findByText("unreadable")).toBeTruthy();
  expect(screen.queryByText(t().scanEmptyNone)).toBeNull();
  expect(screen.queryByText(t().cliEmpty)).toBeNull();
});

it("shows the empty state and offers the missing locations on demand", async () => {
  vi.mocked(api.cliGlobals).mockResolvedValue({ items: [], omitted: 0, notes: ["npm", "pnpm", "yarn"], completeness: { status: "complete", roots_scanned: 3, failed_roots: [] } });
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  expect(await screen.findByText(t().cliEmpty)).toBeTruthy();
  const notes = screen.getByText(t().backendTechnicalDetails).closest("details")!;
  expect(notes.open).toBe(false);
  expect(notes.textContent).toContain(t().cliNoRoot("npm"));
  expect(screen.queryByText(t().scanCompletenessPartial)).toBeNull();
});

it("shows a Yarn Classic uninstall command only for a verified direct package", async () => {
  const L = t();
  const rows = ["@team/app", "dependency"].map((name, index) => ({
    manager: "yarn", name, yarn_direct: index === 0, version: "1.2.3",
    path: `C:\\yarn\\node_modules\\${name.replace("/", "\\")}`, size_kb: 1, size_capped: false,
  }));
  const payload = { items: rows, omitted: 0, notes: [],
    completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } } as const;
  vi.mocked(api.cliGlobals).mockResolvedValue({
    ...payload, notes: [], completeness: { ...payload.completeness, failed_roots: [] },
  });
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: L.cliYarnReview("@team/app") }));
  expect(screen.queryByRole("button", { name: L.cliYarnReview("dependency") })).toBeNull();
  expect(screen.getByText("yarn global remove @team/app --ignore-scripts")).toBeTruthy();
  expect(screen.getByText("C:\\yarn")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: L.cliRefreshPackages }));
  await waitFor(() => expect(screen.queryByText("yarn global remove @team/app --ignore-scripts")).toBeNull());
  expect(api.removeNpmGlobals).not.toHaveBeenCalled();
});

it.each([[false,false],[true,false],[false,true],[true,true]])("keeps focus during Yarn refresh after removal or failure (moved: %s, failed: %s)", async (moved,failed) => {
  const L = t();
  const installed = {
    items: [{ manager: "yarn", name: "tool", yarn_direct: true, object_id: "yarn-fixture", version: "1", path: "C:\\Yarn\\node_modules\\tool", size_kb: 1, size_capped: false }],
    omitted: 0, notes: [], completeness: { status: "complete" as const, roots_scanned: 1, failed_roots: [] },
  };
  let finish!: (payload: typeof installed) => void;
  vi.mocked(api.cliGlobals).mockResolvedValueOnce(installed)
    .mockImplementationOnce(() => new Promise((resolve,reject) => { finish = items => failed ? reject(new Error('fixture read failed')) : resolve(items); }));
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: L.cliYarnReview("tool") }));
  const refresh = screen.getByRole("button", { name: L.cliRefreshPackages });
  refresh.focus();
  fireEvent.click(refresh);
  expect(document.activeElement).toBe(refresh);
  expect(refresh.getAttribute("aria-disabled")).toBe("true");
  const target = moved ? screen.getByRole("button", { name: L.navBack }) : screen.getByRole("heading", { name: L.cliTitle });
  if (moved) target.focus();
  await waitFor(() => expect(api.cliGlobals).toHaveBeenCalledTimes(2));
  await act(async () => { finish({ ...installed, items: [] }); });
  expect(document.activeElement).toBe(target);
});

it("a partial CLI scan shows the incomplete notice instead of a clean empty state", async () => {
  vi.mocked(api.cliGlobals).mockResolvedValue({ items: [], omitted: 0, notes: ["npm", "pnpm", "yarn"], completeness: { status: "partial", roots_scanned: 0, failed_roots: ["npm", "pnpm", "yarn"] } });
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  expect(await screen.findByText(t().scanCompletenessPartial)).toBeTruthy();
  expect(screen.queryByText(t().cliEmpty)).toBeNull();
});

it("requires confirmation for Yarn removal and keeps restore visible once the package is gone", async () => {
  const L = t();
  const installed: Awaited<ReturnType<typeof api.cliGlobals>> = {
    items: [{ manager: "yarn", name: "tool", yarn_direct: true, object_id: "yarn-fixture", version: "1.0.0",
      path: "C:\\Yarn\\Data\\global\\node_modules\\tool", size_kb: 1, size_capped: false }],
    omitted: 0, notes: [], completeness: { status: "complete", roots_scanned: 1, failed_roots: [] },
  };
  vi.mocked(api.cliGlobals).mockResolvedValue(installed);
  vi.mocked(api.manageYarnClassic).mockResolvedValueOnce("ready");
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: L.cliYarnReview("tool") }));
  vi.mocked(requestConfirmEx).mockResolvedValueOnce({ ok: false, checked: false });
  fireEvent.click(screen.getByRole("button", { name: L.cliYarnBackupRemove }));
  await waitFor(() => expect(screen.getByRole<HTMLButtonElement>("button", { name: L.cliYarnBackupRemove }).disabled).toBe(false));
  expect(api.manageYarnClassic).toHaveBeenCalledTimes(1);

  vi.mocked(api.cliGlobals).mockResolvedValueOnce({ ...installed, items: [] });
  vi.mocked(api.manageYarnClassic).mockResolvedValueOnce("backup");
  fireEvent.click(screen.getByRole("button", { name: L.cliYarnBackupRemove }));
  const restore = await screen.findByRole("button", { name: L.restore });
  expect(api.manageYarnClassic).toHaveBeenCalledWith({ kind: "remove", name: "tool", version: "1.0.0", object_id: "yarn-fixture", path: installed.items[0]!.path });
  expect(screen.queryByRole("button", { name: L.cliYarnReview("tool") })).toBeNull();
  vi.mocked(api.manageYarnClassic).mockResolvedValueOnce("ready");
  fireEvent.click(restore);
  expect(await screen.findByRole("button", { name: L.cliYarnReview("tool") })).toBeTruthy();
  expect(api.manageYarnClassic).toHaveBeenCalledWith({ kind: "restore" });
});

it("retains a confirmed Yarn backup when the inventory is unavailable", async () => {
  const L = t();
  vi.mocked(api.cliGlobals).mockRejectedValue(new Error("inventory unavailable"));
  vi.mocked(api.manageYarnClassic).mockResolvedValueOnce("backup");
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  expect((await screen.findByRole("alert")).textContent).toContain("inventory unavailable");
  expect(screen.getByRole("button", { name: L.restore })).toBeTruthy();
  expect(screen.getByRole("button", { name: L.manageReload })).toBeTruthy();
});

it("hides manual commands while a fresh status is pending and preserves a successful backup if inventory fails", async () => {
  const L = t();
  const installed: Awaited<ReturnType<typeof api.cliGlobals>> = {
    items: [{ manager: "yarn", name: "tool", yarn_direct: true, object_id: "yarn-fixture", version: "1.0.0",
      path: "C:\\Yarn\\Data\\global\\node_modules\\tool", size_kb: 1, size_capped: false }],
    omitted: 0, notes: [], completeness: { status: "complete", roots_scanned: 1, failed_roots: [] },
  };
  vi.mocked(api.cliGlobals).mockResolvedValueOnce(installed);
  vi.mocked(api.manageYarnClassic).mockResolvedValueOnce("ready");
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: L.cliYarnReview("tool") }));
  let finishStatus!: (state: "ready") => void;
  let finishInventory!: (payload: typeof installed) => void;
  vi.mocked(api.cliGlobals).mockImplementationOnce(() => new Promise(resolve => { finishInventory = resolve; }));
  vi.mocked(api.manageYarnClassic).mockImplementationOnce(() => new Promise(resolve => { finishStatus = resolve; }));
  fireEvent.click(screen.getByRole("button", { name: L.cliRefreshPackages }));
  expect(screen.queryByText("yarn global remove tool --ignore-scripts")).toBeNull();
  expect(screen.queryByRole("button", { name: L.cliYarnBackupRemove })).toBeNull();
  await waitFor(() => expect(api.cliGlobals).toHaveBeenCalledTimes(2));
  await act(async () => {
    finishStatus("ready");
    finishInventory(installed);
  });
  const remove = await screen.findByRole("button", { name: L.cliYarnBackupRemove });
  vi.mocked(api.cliGlobals).mockRejectedValueOnce(new Error("inventory failed after removal"));
  vi.mocked(api.manageYarnClassic).mockResolvedValueOnce("backup");
  fireEvent.click(remove);
  expect((await screen.findByRole("alert")).textContent).toContain("inventory failed after removal");
  await waitFor(() => expect(screen.getByRole("button", { name: L.restore })).toBeTruthy());
  expect(toast.success).toHaveBeenCalledWith(L.cliYarnActionDone);
  expect(toast.error).not.toHaveBeenCalled();
  expect(screen.queryByText("yarn global remove tool --ignore-scripts")).toBeNull();
});

it("surfaces load errors as an alert", async () => {
  vi.mocked(api.cliGlobals).mockRejectedValue(new Error("boom"));
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  await waitFor(() => expect(toast.error).not.toHaveBeenCalled());
  expect(screen.getByRole("alert").textContent).toContain("boom");
});

it.each(["zh","en"] as const)("confirms exact same-name npm selections and cancels without dispatch in %s", async lang => {
  setLang(lang);
  const rows = ["X", "Y"].map((drive,i) => ({ manager:"npm",name:"tool",version:i?"3":null,
    path:drive+":/bin/node_modules/tool", object_id:drive, size_kb:0, size_capped:false }));
  vi.mocked(api.cliGlobals).mockResolvedValue({ items:rows, omitted:0,notes:[],completeness:complete });
  vi.mocked(requestConfirmEx).mockResolvedValueOnce({ok:false,checked:false});
  render(<CliGlobalsPanel onClose={vi.fn()}/>);
  for (const box of await screen.findAllByRole("checkbox",{name:"tool"})) fireEvent.click(box);
  fireEvent.click(screen.getByRole("button",{name:t().cliRemove}));
  await waitFor(()=>expect(requestConfirmEx).toHaveBeenCalledOnce());
  const targets=vi.mocked(requestConfirmEx).mock.calls[0]![0].targets;
  expect(targets).toEqual(expect.arrayContaining(rows.map(row=>expect.stringContaining(row.path))));
  expect(targets).toHaveLength(2);
  expect(api.removeNpmGlobals).not.toHaveBeenCalled();
});

it.each(["yarn", "npm"] as const)("uses the active language for a %s backup failure", async manager => {
  setLang("en");
  const item = {manager,name:"app",version:null,path:"C:\\Tools\\node_modules\\app",
    yarn_direct:true,object_id:"identity",size_kb:1,size_capped:false};
  vi.mocked(api.cliGlobals).mockResolvedValue({items:[item],omitted:0,notes:[],completeness:complete});
  let reject!: (reason:string) => void;
  if (manager === "yarn") {
    vi.mocked(api.manageYarnClassic).mockResolvedValueOnce("ready")
      .mockImplementationOnce(() => new Promise((_, fail) => { reject = fail; }));
  } else {
    vi.mocked(api.removeNpmGlobals).mockImplementationOnce(() => new Promise((_, fail) => { reject = fail; }));
  }
  const view=render(<CliGlobalsPanel onClose={vi.fn()}/>);
  if (manager === "yarn") {
    fireEvent.click(await screen.findByRole("button", {name:t().cliYarnReview("app")}));
    fireEvent.click(await screen.findByRole("button", {name:t().cliYarnBackupRemove}));
  } else {
    fireEvent.click(await screen.findByRole("checkbox", {name:"app"}));
    fireEvent.click(screen.getByRole("button", {name:t().cliRemove}));
  }
  await waitFor(() => expect(reject).toBeTypeOf("function"));
  setLang("zh");
  view.rerender(<CliGlobalsPanel onClose={vi.fn()}/>);
  const detail="seal:v2_input_too_large";
  const progress = screen.queryByText(t().cliYarnInProgress(manager === "yarn" ? t().cliYarnBackupRemove : t().cliRemove));
  await act(async () => reject(manager === "yarn" ? "personal data check incomplete" : "backup failed; npm packages kept: " + detail));
  const L=t();
  const title=manager === "yarn" ? L.cliYarnActionFailed : L.cliNpmBackupMapTooLarge;
  expect(toast.error).toHaveBeenCalledWith(title, {detail:manager === "yarn" ? L.reviewUnknown : detail});
  expect(screen.getByRole("alert", {name:L.actionResult}).textContent).toContain(title);
  expect(progress).toBeTruthy();
  expect(toast.success).not.toHaveBeenCalled();
});

it.each(["zh", "en"] as const)("uses the current language when an npm result arrives after a switch from %s", async lang => {
  setLang(lang);
  const items = ["@scope/tool", "ok"].map(name => ({manager:"npm", name, version:"1", object_id:name,
    path:"D:/npm/node_modules/" + name, size_kb:1, size_capped:false}));
  vi.mocked(api.cliGlobals).mockResolvedValue({items, omitted:0, notes:[], completeness:complete});
  let completeRemoval!: () => void;
  vi.mocked(api.removeNpmGlobals).mockImplementationOnce(() => new Promise(resolve => {
    completeRemoval = () => resolve({removed:["ok"], failed:["@scope/tool: personal data check incomplete"], backup_dir:"D:\\Archive\\save"});
  }));
  vi.mocked(requestConfirmEx).mockResolvedValueOnce({ok:true,checked:false});
  const view = render(<CliGlobalsPanel onClose={vi.fn()}/>);
  for (const item of items) fireEvent.click(await screen.findByRole("checkbox",{name:item.name}));
  fireEvent.click(screen.getByRole("button",{name:t().cliRemove}));
  await waitFor(() => expect(api.removeNpmGlobals).toHaveBeenCalledOnce());
  setLang(lang === "zh" ? "en" : "zh");
  view.rerender(<CliGlobalsPanel onClose={vi.fn()}/>);
  await act(async () => { completeRemoval(); });
  const L = t();
  expect(toast.error).toHaveBeenCalledWith(L.cliRemoveFailed(1), {detail:"@scope/tool: " + L.reviewUnknown});
  expect(toast.success).toHaveBeenCalledWith(L.cliRemoveDone(1), {detail:L.restorePreviewTitle + ": save"});
  expect(screen.getByText(L.actionFailure + " · @scope/tool: " + L.reviewUnknown)).toBeTruthy();
  expect(api.removeNpmGlobals).toHaveBeenCalledOnce();
});

it.each(["zh", "en"] as const)("localizes package failures in the notice and retained result in %s", async lang => {
  setLang(lang);
  const names = ["@scope/tool", "helper", "unknown", "interrupted", "ok"];
  const items = names.map(name => ({ manager: "npm", name, version: "1", object_id: name,
    path: "D:/npm/node_modules/" + name, size_kb: 1, size_capped: false }));
  vi.mocked(api.cliGlobals).mockResolvedValue({items, omitted: 0, notes: [], completeness: complete});
  const raw = "unknown: D:\\App  Cache\\file: busy";
  const failed = ["@scope/tool: personal data check incomplete", "helper: protected personal data", raw,
    "interrupted: partial removal; cleanup interrupted: personal data check incomplete"];
  const backup = "D:\\Backup\\example";
  vi.mocked(api.removeNpmGlobals).mockResolvedValueOnce({removed: ["ok"], failed, backup_dir: backup});
  vi.mocked(requestConfirmEx).mockResolvedValueOnce({ok:true,checked:false});
  const current = render(<CliGlobalsPanel onClose={vi.fn()}/>);
  for (const name of names) fireEvent.click(await screen.findByRole("checkbox", {name}));
  fireEvent.click(screen.getByRole("button", {name:t().cliRemove}));
  await waitFor(() => expect(toast.error).toHaveBeenCalledOnce());
  const rows = () => ["@scope/tool: " + t().reviewUnknown, "helper: " + t().reviewProtected, raw,
    "interrupted: " + t().partialOwnershipChange];
  expect(toast.error).toHaveBeenCalledWith(t().cliRemoveFailed(4), {detail:rows().join("\n")});
  for (const row of rows()) expect(screen.getByText(t().actionFailure + " · " + row, {normalizer: text => text})).toBeTruthy();
  expect(screen.getByText(backup)).toBeTruthy();
  expect(screen.getByText(t().actionRemoved + " · ok")).toBeTruthy();
  setLang(lang === "zh" ? "en" : "zh");
  current.rerender(<CliGlobalsPanel onClose={vi.fn()}/>);
  for (const row of rows()) expect(screen.getByText(t().actionFailure + " · " + row, {normalizer: text => text})).toBeTruthy();
  expect(api.removeNpmGlobals).toHaveBeenCalledOnce();
});

it("removes selected npm packages after a no-override confirm and reports", async () => {
  const L = t();
  vi.mocked(api.cliGlobals)
    .mockResolvedValueOnce({
      items: [
        { manager: "npm", name: "rimraf", version: "6.0.0", path: "C:\\npm\\node_modules\\rimraf", object_id: "fixture-id", size_kb: 500, size_capped: false },
        { manager: "pnpm", name: "cowsay", version: null, path: "C:\\pnpm\\cowsay.cmd", size_kb: 0, size_capped: false },
      ],
      omitted: 0,
      notes: [],
      completeness: { status: "complete", roots_scanned: 2, failed_roots: [] },
    })
    .mockResolvedValue({ items: [], omitted: 0, notes: [], completeness: { status: "complete", roots_scanned: 3, failed_roots: [] } });
  vi.mocked(api.removeNpmGlobals).mockResolvedValue({
    removed: ["rimraf"],
    failed: [],
    backup_dir: "C:\\ProgramData\\Remova\\Backup\\npm-globals_1",
  });
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("checkbox", { name: "rimraf" }));
  fireEvent.click(screen.getByRole("button", { name: L.cliRemove }));
  await waitFor(() =>
    expect(api.removeNpmGlobals).toHaveBeenCalledWith([{ name: "rimraf", path: "C:\\npm\\node_modules\\rimraf", version: "6.0.0", object_id: "fixture-id" }]),
  );
  await waitFor(() => expect(toast.success).toHaveBeenCalled());
  const targets = vi.mocked(requestConfirmEx).mock.calls.at(-1)?.[0].targets;
  expect(targets).toEqual(["rimraf · 6.0.0 · C:\\npm\\node_modules\\rimraf"]);
  // pnpm rows never get a checkbox: only npm is gated.
  expect(screen.queryByRole("checkbox", { name: "cowsay" })).toBeNull();
});

it.each([
  ["zh", "streams"], ["en", "streams"], ["zh", "seal"], ["en", "seal"],
] as const)("keeps the localized and technical npm backup refusal in %s for %s", async (lang, reason) => {
  setLang(lang);
  const L = t();
  vi.mocked(api.cliGlobals).mockResolvedValue({
    items: [{ manager: "npm", name: "rimraf", version: "6.0.0", path: "C:\\npm\\node_modules\\rimraf", object_id: "fixture-id", size_kb: 1, size_capped: false }],
    omitted: 0, notes: [], completeness: { status: "complete", roots_scanned: 1, failed_roots: [] },
  });
  const detail = reason === "seal" ? "seal:v2_input_too_large" : "rimraf: named data streams cannot be backed up or restored";
  vi.mocked(api.removeNpmGlobals).mockRejectedValueOnce(`backup failed; npm packages kept: ${detail}`);
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("checkbox", { name: "rimraf" }));
  fireEvent.click(screen.getByRole("button", { name: L.cliRemove }));
  const title = reason === "seal" ? L.cliNpmBackupMapTooLarge : L.backendNpmBackupFailed;
  const details = reason === "seal" ? detail : [L.backendBackupNamedStreams, detail].join("\n");
  await waitFor(() => expect(toast.error).toHaveBeenCalledWith(title, { detail: details }));
  const receipt = screen.getByRole("alert", {name:L.actionResult});
  expect(receipt.textContent).toContain(title);
  expect(receipt.textContent).toContain(detail);
  expect(receipt.textContent).toContain("rimraf");
  expect(toast.success).not.toHaveBeenCalled();
});

it.each([true,false])("withdraws a previous inventory after a failed CLI refresh (empty=%s)",async empty=>{
  const L=t();
  const app={manager:"npm",name:"old-tool",version:"1",path:"C:/npm/node_modules/old-tool",object_id:"original",size_kb:1,size_capped:false};
  const response={items:empty?[]:[app],omitted:0,notes:[],completeness:empty?complete:
    {status:"partial" as const,roots_scanned:1,failed_roots:["fixture-source"]}};
  vi.mocked(api.cliGlobals).mockResolvedValueOnce(response).mockRejectedValueOnce(new Error("fixture refresh failed"))
    .mockResolvedValueOnce({items:[{...app,name:"updated-tool"}],omitted:0,notes:[],completeness:complete});
  render(<CliGlobalsPanel onClose={vi.fn()}/>);
  if(empty) await screen.findByText(L.cliEmpty);
  else await screen.findByTitle(app.path);
  await waitFor(()=>expect(screen.getByRole("button",{name:L.manageReload})).toHaveProperty("disabled",false));
  fireEvent.click(screen.getByRole("button",{name:L.manageReload}));
  await screen.findByRole("alert");
  expect(screen.queryByText(L.cliEmpty)).toBeNull();
  expect(screen.queryByTitle(app.path)).toBeNull();
  fireEvent.click(screen.getByRole("button",{name:L.manageReload}));
  expect(await screen.findByRole("checkbox",{name:"updated-tool"})).toBeTruthy();
  expect(api.removeNpmGlobals).not.toHaveBeenCalled();
});

it("does not carry a selection through a pending inventory refresh", async () => {
  const L = t();
  const app = { manager: "npm", name: "tool", version: "1", path: "C:\\npm\\node_modules\\tool", object_id: "original", size_kb: 1, size_capped: false };
  const yarn = { ...app, manager: "yarn", name: "yarn-tool", path: "C:\\Yarn\\node_modules\\yarn-tool", yarn_direct: true };
  const inventory = { items: [app, yarn], notes: [], omitted: 0, completeness: complete };
  let finish!: (value: Awaited<ReturnType<typeof api.cliGlobals>>) => void;
  vi.mocked(api.cliGlobals).mockResolvedValueOnce(inventory)
    .mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  const checkbox = await screen.findByRole("checkbox", { name: "tool" });
  fireEvent.click(checkbox);
  fireEvent.click(screen.getByRole("button", { name: L.cliYarnReview("yarn-tool") }));
  fireEvent.click(screen.getByRole("button", { name: L.cliRefreshPackages }));
  expect(checkbox).toHaveProperty("disabled", true);
  fireEvent.click(checkbox);
  await waitFor(() => expect(api.cliGlobals).toHaveBeenCalledTimes(2));
  await act(async () => finish({ ...inventory, items: [{ ...app, version: "2", object_id: "replacement" }, yarn] }));
  expect(screen.getByRole("checkbox", { name: "tool" })).toHaveProperty("checked", false);
  expect(screen.getByRole("button", { name: L.cliRemove })).toHaveProperty("disabled", true);
});

it("refreshes a reopened Yarn panel after the previous panel finishes a write", async () => {
  const L = t();
  const item = { manager: "yarn", name: "app", version: null, path: "C:\\Yarn\\node_modules\\app",
    yarn_direct: true, object_id: "yarn-fixture", size_kb: 1, size_capped: false };
  vi.mocked(api.cliGlobals).mockResolvedValue({ items: [item], omitted: 0, notes: [], completeness: complete });
  let finish!: (state: "backup") => void;
  vi.mocked(api.manageYarnClassic).mockResolvedValueOnce("ready")
    .mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }))
    .mockResolvedValueOnce("ready").mockResolvedValueOnce("backup").mockResolvedValueOnce("ready");
  const first = render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: L.cliYarnReview("app") }));
  fireEvent.click(await screen.findByRole("button", { name: L.cliYarnBackupRemove }));
  await waitFor(() => expect(api.manageYarnClassic).toHaveBeenCalledWith({ kind: "remove", name: "app", version: null, object_id: item.object_id, path: item.path }));
  first.unmount();
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: L.cliYarnReview("app") }));
  expect(screen.queryByText(L.cliYarnInstructions)).toBeNull();
  await act(async () => { finish("backup"); });
  const restore = await screen.findByRole("button", { name: L.restore });
  restore.focus();
  fireEvent.click(restore);
  await waitFor(() => expect(screen.queryByRole("button", { name: L.restore })).toBeNull());
  expect(document.activeElement).toBe(screen.getByRole("heading", { name: L.cliTitle }));
});

it.each(["success", "partial", "error"] as const)("refreshes the current panel after a pending npm write ends in %s", async outcome => {
  const pkg = { manager: "npm", name: "tool", version: "1", path: "C:/fixture/tool", object_id: "fixture1", size_kb: 1, size_capped: false };
  let present = true;
  let finish!: () => void;
  vi.mocked(api.cliGlobals).mockImplementation(async () => ({ items: present ? [pkg] : [], omitted: 0, notes: [], completeness: complete }));
  vi.mocked(api.removeNpmGlobals).mockImplementationOnce(() => new Promise((resolve, reject) => {
    finish = () => {
      if (outcome === "error") { reject(new Error("fixture error")); return; }
      present = false;
      resolve({ removed: ["tool"], failed: outcome === "partial" ? ["other"] : [], backup_dir: "backup" });
    };
  }));
  const first = render(<CliGlobalsPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("checkbox", { name: "tool" }));
  fireEvent.click(screen.getByRole("button", { name: t().cliRemove }));
  await waitFor(() => expect(finish).toBeTypeOf("function"));
  first.unmount();
  render(<CliGlobalsPanel onClose={vi.fn()} />);
  expect(await screen.findByRole("checkbox", { name: "tool" })).toHaveProperty("disabled", true);
  await act(async () => finish());
  if (outcome === "error") {
    await waitFor(() => expect(screen.getByRole("checkbox", { name: "tool" })).toHaveProperty("disabled", false));
  } else {
    await waitFor(() => expect(screen.queryByRole("checkbox", { name: "tool" })).toBeNull());
  }
  const receipt = screen.getByRole(outcome === "success" ? "status" : "alert", {name:t().actionResult});
  if (outcome !== "error") expect(receipt.textContent).toContain("backup");
  if (outcome === "partial") expect(receipt.textContent).toContain("other");
  if (outcome === "error") expect(receipt.textContent).toContain("fixture error");
});

it("announces npm removal only after consent and leaves the Yarn status unchanged", async () => {
  const pkg = {manager:"npm",name:"tool",version:"1",path:"C:/fixture/tool",object_id:"fixture1",size_kb:1,size_capped:false};
  vi.mocked(api.cliGlobals).mockResolvedValue({items:[pkg],omitted:0,notes:[],completeness:complete});
  vi.mocked(api.manageYarnClassic).mockResolvedValueOnce("backup");
  let confirm!: () => void;
  vi.mocked(requestConfirmEx).mockImplementationOnce(() => new Promise(resolve => {
    confirm = () => resolve({ok:true,checked:false});
  }));
  let finish!: () => void;
  vi.mocked(api.removeNpmGlobals).mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({removed:["tool"],failed:[],backup_dir:"backup"});
  }));
  render(<CliGlobalsPanel onClose={vi.fn()}/>);
  const backup = await screen.findByRole("region", {name:t().cliYarnBackup});
  fireEvent.click(await screen.findByRole("checkbox",{name:"tool"}));
  const button = screen.getByRole("button", {name:t().cliRemove});
  fireEvent.click(button);
  expect(api.removeNpmGlobals).not.toHaveBeenCalled();
  expect.soft(button.textContent).toBe(t().cliRemove);
  await act(async () => confirm());
  try {
    expect(api.removeNpmGlobals).toHaveBeenCalledOnce();
    expect(button.textContent).toBe(t().cliRemoving);
    expect(backup.getAttribute("aria-busy")).toBe("false");
  } finally {
    await act(async () => finish());
  }
});

it.each(["restore","discard"] as const)("names only the active Yarn %s while npm is selected", async kind => {
  const pkg = {manager:"npm",name:"tool",version:"1",path:"C:/fixture/tool",object_id:"fixture1",size_kb:1,size_capped:false};
  vi.mocked(api.cliGlobals).mockResolvedValue({items:[pkg],omitted:0,notes:[],completeness:complete});
  let respond!: () => void;
  vi.mocked(api.manageYarnClassic).mockResolvedValueOnce("backup").mockImplementationOnce(() => new Promise(resolve => {
    respond = () => resolve("ready");
  }));
  render(<CliGlobalsPanel onClose={vi.fn()}/>);
  const item = await screen.findByRole("checkbox",{name:"tool"});
  fireEvent.click(item);
  const button = screen.getByRole("button", {name:t().cliRemove});
  const label = kind === "restore" ? t().restore : t().cliYarnDiscard;
  fireEvent.click(await screen.findByRole("button",{name:label}));
  await waitFor(() => expect(respond).toBeTypeOf("function"));
  try {
    expect(item).toHaveProperty("disabled",true);
    expect(item).toHaveProperty("checked",true);
    expect(button).toHaveProperty("disabled",true);
    expect(screen.getByText(t().cliYarnInProgress(label))).toBeTruthy();
    expect(requestConfirmEx).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
      title:label,confirmLabel:label,danger:true,message:kind==="restore"?t().cliYarnRestoreConfirm:t().cliYarnDiscardConfirm,
    }));
    expect(vi.mocked(api.manageYarnClassic).mock.calls).toEqual([[{kind:"status"}],[{kind}]]);
    expect(api.removeNpmGlobals).not.toHaveBeenCalled();
    expect(button.textContent).toBe(t().cliRemove);
  } finally { await act(async () => respond()); }
});

it("does not hold the package action while refreshing the former view",async()=>{
  const pkg={manager:"npm", name:"tool", version:"1", path:"C:/fixture/tool",object_id:"fixture1",size_kb:1,size_capped:false};
  vi.mocked(api.cliGlobals).mockResolvedValue({items:[pkg],omitted:0,notes:[],completeness:complete});
  vi.mocked(api.removeNpmGlobals).mockResolvedValue({removed:[],failed:["tool"],backup_dir:"backup"});
  let release!:()=>void;
  const done={entries:[],completeness:complete};
  vi.mocked(api.cliResidue).mockResolvedValueOnce(done).mockImplementationOnce(()=>new Promise(resolve=>{
    release=()=>resolve(done);
  })).mockResolvedValue(done);
  const first = render(<CliGlobalsPanel onClose={vi.fn()}/>);
  fireEvent.click(await screen.findByRole("checkbox",{name:"tool"}));
  fireEvent.click(screen.getByRole("button",{name:t().cliRemove}));
  await waitFor(()=>expect(release).toBeTypeOf("function"));
  first.unmount();
  render(<CliGlobalsPanel onClose={vi.fn()}/>);
  const button=await screen.findByRole("checkbox",{name:"tool"});
  const disabled=button.hasAttribute("disabled");
  await act(async()=>{release();});
  expect(api.removeNpmGlobals).toHaveBeenCalledOnce();
  expect.soft(disabled).toBe(false);
  expect.soft(api.cliResidue).toHaveBeenCalledTimes(3);
  expect(api.cliGlobals).toHaveBeenCalledTimes(3);
});

it("releases the Yarn action while refreshing the former view",async()=>{
  const pkg={manager:"npm", name:"tool", version:"1", path:"C:/fixture/tool",object_id:"fixture1",size_kb:1,size_capped:false};
  const yarn={...pkg,manager:"yarn",name:"yarn-tool",path:"C:/Yarn/node_modules/yarn-tool",yarn_direct:true};
  vi.mocked(api.manageYarnClassic).mockResolvedValueOnce("ready").mockResolvedValueOnce("backup").mockResolvedValue("backup");
  vi.mocked(api.cliGlobals).mockResolvedValue({items:[pkg,yarn],omitted:0,notes:[],completeness:complete});
  vi.mocked(api.removeNpmGlobals).mockResolvedValue({removed:[],failed:["tool"],backup_dir:"backup"});
  let release!:()=>void;
  const done={entries:[],completeness:complete};
  vi.mocked(api.cliResidue).mockResolvedValueOnce(done).mockImplementationOnce(()=>new Promise(resolve=>{
    release=()=>resolve(done);
  })).mockResolvedValue(done);
  const first = render(<CliGlobalsPanel onClose={vi.fn()}/>);
  fireEvent.click(await screen.findByRole("button",{name:t().cliYarnReview("yarn-tool")}));
  fireEvent.click(screen.getByRole("button",{name:t().cliYarnBackupRemove}));
  await waitFor(()=>expect(release).toBeTypeOf("function"));
  first.unmount();
  render(<CliGlobalsPanel onClose={vi.fn()}/>);
  const button=await screen.findByRole("checkbox",{name:"tool"});
  const disabled=button.hasAttribute("disabled");
  await act(async()=>{release();});
  expect(vi.mocked(api.manageYarnClassic).mock.calls.filter(([action])=>action.kind==="remove")).toHaveLength(1);
  expect.soft(disabled).toBe(false);
  expect.soft(api.cliResidue).toHaveBeenCalledTimes(3);
  expect(api.cliGlobals).toHaveBeenCalledTimes(3);
});

it("reports exactly which sources still hold the CLI page open",async()=>{
  let finishInventory!: () => void;
  let finishResidue!: () => void;
  let finishYarn!: () => void;
  vi.mocked(api.cliGlobals).mockReturnValueOnce(new Promise(resolve => {
    finishInventory = () => resolve({items:[],notes:[],omitted:0,completeness:complete});
  }));
  vi.mocked(api.cliResidue).mockReturnValueOnce(new Promise(resolve => {
    finishResidue = () => resolve({entries:[],completeness:complete});
  }));
  vi.mocked(api.manageYarnClassic).mockReturnValueOnce(new Promise(resolve => {
    finishYarn = () => resolve("unavailable");
  }));
  const view=render(<CliGlobalsPanel onClose={vi.fn()}/>);
  const panel=view.container.querySelector("[data-scan-state]")!;
  await waitFor(()=>expect(api.cliGlobals).toHaveBeenCalledOnce());
  expect(panel.getAttribute("data-cli-pending")).toBe("inventory residue yarn");
  await act(async()=>finishYarn());
  expect(panel.getAttribute("data-cli-pending")).toBe("inventory residue");
  await act(async()=>finishResidue());
  expect(panel.getAttribute("data-cli-pending")).toBe("inventory");
  expect(panel.getAttribute("data-scan-state")).toBe("pending");
  await act(async()=>finishInventory());
  expect(panel.getAttribute("data-cli-pending")).toBe("");
  expect(panel.getAttribute("data-scan-state")).toBe("complete");
});

it("renders metadata before recursive sizes and merges only the same package without losing selection",async()=>{
  const row={ manager:"npm", name:"example", version:"1", path:"C:/Tools/example", object_id:"one",size_kb:0,size_capped:true };
  const other={ ...row, name:"second", path:"C:/Tools/second", object_id:"two" };
  const snapshot={items:[row,other],notes:[],omitted:0,completeness:complete};
  let finish!:()=>void;
  vi.mocked(api.cliGlobals).mockImplementationOnce((_id,publish)=>new Promise(resolve=>{
    publish?.(snapshot);
    finish=()=>resolve({...snapshot,items:[{...row,size_kb:512,size_capped:false},
      {...other,object_id:"replacement",size_kb:999,size_capped:false}]});
  }));
  const view=render(<CliGlobalsPanel onClose={vi.fn()}/>);
  const box=await screen.findByRole<HTMLInputElement>("checkbox",{name:"example"});
  expect(view.container.querySelector("[data-scan-state]")?.getAttribute("data-scan-state")).toBe("complete");
  fireEvent.click(box);
  expect(box.checked).toBe(true);
  await act(async()=>finish());
  expect(screen.getByText("512 KB")).toBeTruthy();
  expect(screen.queryByText("999 KB")).toBeNull();
  expect(box.checked).toBe(true);
  expect(screen.getByRole("button",{name:t().cliMeasurePackage("second")})).toBeTruthy();
  expect(api.removeNpmGlobals).not.toHaveBeenCalled();
});

it("retires old size results when a refreshed inventory replaces a package",async()=>{
  const first={manager:"npm", name:"old", version:"1", path:"C:/Tools/example", object_id:"a",size_kb:0,size_capped:true};
  const next={...first,name:"new",object_id:"b",size_kb:256,size_capped:false};
  const base={items:[first],notes:[],omitted:0,completeness:complete};
  let finish!:()=>void;
  vi.mocked(api.cliGlobals).mockImplementationOnce((_id,publish)=>new Promise(resolve=>{
    publish?.(base);
    finish=()=>resolve({...base,items:[{...first,size_kb:888,size_capped:false}]});
  })).mockResolvedValueOnce({...base,items:[next]});
  render(<CliGlobalsPanel onClose={vi.fn()}/>);
  await screen.findByText("old");
  fireEvent.click(screen.getByRole("button",{name:t().manageReload}));
  await screen.findByText("new");
  await act(async()=>finish());
  expect(screen.queryByText("old")).toBeNull();
  expect(screen.getByText("256 KB")).toBeTruthy();
  expect(screen.queryByText("888 KB")).toBeNull();
});

it("releases the size walk before submitting a confirmed npm target",async()=>{
  const row={manager:"npm",name:"single",version:"1",path:"C:/Tools/single",object_id:"original",size_kb:0,size_capped:true};
  const base={items:[row],notes:[],omitted:0,completeness:complete};
  let finish!:()=>void;
  vi.mocked(api.cliGlobals).mockImplementationOnce((_id,publish)=>new Promise(resolve=>{
    publish?.(base);
    finish=()=>resolve(base);
  })).mockResolvedValueOnce({...base,items:[]});
  vi.mocked(requestConfirmEx).mockResolvedValueOnce({ok:true,checked:false});
  vi.mocked(api.removeNpmGlobals).mockResolvedValueOnce({removed:["single"],failed:[],backup_dir:"sample"});
  render(<CliGlobalsPanel onClose={vi.fn()}/>);
  fireEvent.click(await screen.findByRole("checkbox",{name:row.name}));
  fireEvent.click(screen.getByRole("button",{name:t().cliRemove}));
  await waitFor(()=>expect(api.cancelAssociationScan).toHaveBeenCalled());
  expect(api.removeNpmGlobals).not.toHaveBeenCalled();
  await act(async()=>finish());
  expect(api.removeNpmGlobals).toHaveBeenCalledExactlyOnceWith([
    {name:row.name,path:row.path,version:row.version,object_id:row.object_id},
  ]);
});

it("cancels just the size walk and retains manual measurement for the inventory",async()=>{
  const row={manager:"npm",name:"single",version:"1",path:"C:/Tools/single",object_id:"original",size_kb:0,size_capped:true};
  const base={items:[row],notes:[],omitted:0,completeness:complete};
  let finish!:()=>void;
  vi.mocked(api.cliGlobals).mockImplementationOnce((_id,publish)=>new Promise(resolve=>{
    publish?.(base);
    finish=()=>resolve({...base,items:[{...row,size_kb:333,size_capped:false}]});
  }));
  render(<CliGlobalsPanel onClose={vi.fn()}/>);
  fireEvent.click(await screen.findByRole("button",{name:t().stopEstimate}));
  await waitFor(()=>expect(api.cancelAssociationScan).toHaveBeenCalled());
  await act(async()=>finish());
  expect(screen.queryByText("333 KB")).toBeNull();
  expect(screen.getByRole("button",{name:t().cliMeasurePackage(row.name)})).toBeTruthy();
  expect(api.removeNpmGlobals).not.toHaveBeenCalled();
});
