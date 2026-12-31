// @vitest-environment jsdom
import "./spaceSession";
// Disk-space overview: volume shape, junction ledger with dead links,
// triage actions, regenerable cleanup, and on-demand DISM analysis.
import { afterEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { DiskOverviewPanel, RegenerableCacheHint } from "../components/DiskOverviewPanel";
import { api } from "../lib/api";
import { requestConfirmEx } from "../lib/confirm";
import { toast } from "../lib/toast";
import { t, formatSize, setLang } from "../i18n";

vi.mock("../lib/confirm", () => ({
  requestConfirmEx: vi.fn(async () => ({ ok: true, checked: false })),
}));
vi.mock("../lib/toast", () => ({
  toast: { success: vi.fn(), error: vi.fn(), info: vi.fn() },
}));

vi.mock("../lib/api", () => ({
  api: {
    appIconData: vi.fn(async () => null),
    listLocalDrives: vi.fn(),
    junctionLedger: vi.fn(),
    spaceTriage: vi.fn(),
    loadIgnore: vi.fn(async()=>({names:[],publishers:[],paths:[]})),
    regenerableLayouts: vi.fn(),
    deleteRegenerableLayouts: vi.fn(),
    analyzeComponentStore: vi.fn(),
    isElevated: vi.fn(),
    elevateRestart: vi.fn(),
    openPath: vi.fn(),
  },
}));

afterEach(() => {
  cleanup();
  setLang("zh");
  // mockReset (not clearAllMocks): standing implementations and once queues
  // survive clearAllMocks — a mockRejected left by a retry test would push
  // every later test into the error state. Every test here sets the mocks it
  // needs (usually via mockLoads), so resetting to bare fns is safe.
  for (const mock of [
    api.listLocalDrives,
    api.junctionLedger,
    api.spaceTriage,
    api.regenerableLayouts,
    api.deleteRegenerableLayouts,
    api.analyzeComponentStore,
    api.isElevated,
    api.elevateRestart,
    api.openPath,
  ]) {
    vi.mocked(mock).mockReset();
  }
  vi.mocked(requestConfirmEx).mockReset();
  vi.clearAllMocks();
});

function mockLoads() {
  vi.mocked(api.isElevated).mockResolvedValue(true);
  vi.mocked(api.listLocalDrives).mockResolvedValue([
    { letter: "C:", free_gb: 50, total_gb: 200, is_system: true },
  ]);
  vi.mocked(api.junctionLedger).mockResolvedValue({
    entries: [
      { path: "c:\\Users\\a\\AppData\\Local\\Google", target: "d:\\moved\\Google", reachable: true },
      { path: "c:\\Program Files\\Docker", target: "d:\\docker", reachable: false },
    ],
    omitted: 3,
    degraded_roots: ["F:\\Gone"],
  });
  vi.mocked(api.spaceTriage).mockResolvedValue({
    entries: [
      {
        path: "C:\\Windows\\SoftwareDistribution\\Download",
        class: "delete_regenerable",
        reason: "win_update_download",
        size_kb: 812_500,
        size_capped: false,
      },
      {
        path: "C:\\hiberfil.sys",
        class: "show_only",
        reason: "system_swap_file",
        size_kb: 6_553_600,
        size_capped: false,
      },
      {
        path: "C:\\Windows\\Temp",
        class: "delete_regenerable",
        reason: "win_temp",
        size_kb: 1_200,
        size_capped: false,
      },
      {
        path: "C:\\Program Files\\Lenovo",
        class: "migrate_candidate",
        reason: "program_body",
        size_kb: 3_800_000,
        size_capped: false,
      },
    ],
    truncated: false,
  });
  vi.mocked(api.regenerableLayouts).mockResolvedValue({
    rules_stamp: "revision",
    items: [
      {
        path: "C:\\Windows\\Temp",
        reason: "win_temp",
        size_kb: 1_200,
        size_capped: false,
        deletable: true,
        block_reason: null,
      },
      {
        path: "C:\\Windows\\CbsTemp",
        reason: "cbs_temp",
        size_kb: 3_400,
        size_capped: false,
        deletable: false,
        block_reason: "servicing_busy",
      },
    ],
    omitted: 0,
  });
  vi.mocked(api.deleteRegenerableLayouts).mockResolvedValue({
    cleaned: ["C:\\Windows\\Temp"],
    skipped: [],
    reclaimed_kb: 1_200,
  });
}

it.each(["overview", "standalone", "radar"])("discards the confirmed cache selection after a changed root in %s", async mode => {
  mockLoads();
  const L = t(), path = "C:\\Windows\\Temp";
  vi.mocked(api.deleteRegenerableLayouts).mockRejectedValueOnce("cache:rescan");
  render(<DiskOverviewPanel onClose={vi.fn()} initialCleanup={mode === "standalone"}
    focusCachePath={mode === "radar" ? path : undefined} />);
  if (mode === "overview") fireEvent.click(screen.getByRole("tab", { name: L.diskOverviewTabCleanup }));
  const checkbox = () => screen.findByRole("checkbox", { name: /C:\\Windows\\Temp/ });
  fireEvent.click(await checkbox());
  fireEvent.click(screen.getByRole("button", { name: L.regenClean }));
  await waitFor(() => expect(api.deleteRegenerableLayouts).toHaveBeenCalledWith([path], "revision"));
  await waitFor(() => expect(api.regenerableLayouts).toHaveBeenCalledTimes(2));
  expect((await checkbox() as HTMLInputElement).checked).toBe(false);
  expect(screen.getByRole<HTMLButtonElement>("button", { name: L.regenClean }).disabled).toBe(true);
  expect(toast.error).toHaveBeenCalledWith(expect.stringMatching(/重新|重扫/));
  expect(api.deleteRegenerableLayouts).toHaveBeenCalledTimes(1);
  expect(toast.success).not.toHaveBeenCalled();
});

it.each([
  { mode: "overview", outcome: "mixed" },
  { mode: "standalone", outcome: "cleaned" },
  { mode: "radar", outcome: "refused" },
] as const)("retains the cache cleanup result during and after the $mode refresh", async ({ mode, outcome }) => {
  mockLoads();
  if (mode === "radar") setLang("en");
  const L = t();
  const path = "C:\\Windows\\Temp";
  const servicing = "C:\\Windows\\CbsTemp";
  const partial = outcome === "mixed";
  if (partial) vi.mocked(api.regenerableLayouts).mockResolvedValueOnce({ rules_stamp: "revision", omitted: 0, items: [
    { path, reason: "win_temp", size_kb: 1200, size_capped: false, deletable: true, block_reason: null },
    { path: servicing, reason: "cbs_temp", size_kb: 3400, size_capped: false, deletable: true, block_reason: null },
  ] });
  const result = { cleaned: [path], skipped: partial ? [{ path: servicing, message: "servicing_busy" }] : [],
    reclaimed_kb: partial ? null : 1200 };
  let settleCleanup!: () => void;
  vi.mocked(api.deleteRegenerableLayouts).mockReturnValueOnce(new Promise((resolve, reject) => {
    settleCleanup = () => outcome === "refused" ? reject(new Error("cache:rescan")) : resolve(result);
  }));
  render(<DiskOverviewPanel onClose={vi.fn()} initialCleanup={mode === "standalone"}
    focusCachePath={mode === "radar" ? path : undefined} />);
  if (mode === "overview") fireEvent.click(screen.getByRole("tab", { name: L.diskOverviewTabCleanup }));
  fireEvent.click(await screen.findByRole("checkbox", { name: path }));
  if (partial) fireEvent.click(screen.getByRole("checkbox", { name: servicing }));
  let finishRefresh!: () => void;
  vi.mocked(api.regenerableLayouts).mockImplementationOnce(() => new Promise(resolve => {
    finishRefresh = () => resolve({ items: [], omitted: 0 });
  }));
  fireEvent.click(screen.getByRole("button", { name: L.regenClean }));
  const chosen = (partial ? [path, servicing] : [path]).sort();
  await waitFor(() => expect(api.deleteRegenerableLayouts).toHaveBeenCalledOnce());
  const [targets, stamp] = vi.mocked(api.deleteRegenerableLayouts).mock.calls[0]!;
  expect([...targets].sort()).toEqual(chosen);
  expect(stamp).toBe("revision");
  expect(screen.getByRole("button", { name: L.regenCleaning })).toHaveProperty("disabled", true);
  await act(async () => settleCleanup());
  await waitFor(() => expect(api.regenerableLayouts).toHaveBeenCalledTimes(2));
  const summary = outcome === "refused" ? L.specialtyCleanupRescan :
    partial ? L.regenReclaimedUnknown(1) : L.regenDone(1, formatSize(1200));
  expect.soft(screen.queryByLabelText(L.actionResult)?.textContent ?? "").toContain(summary);
  await act(async () => finishRefresh());
  const notice = screen.getByLabelText(L.actionResult);
  expect(notice.textContent).toContain(summary);
  if (partial) expect(notice.textContent).toContain(L.regenSkipped(1));
  expect(screen.queryByRole("checkbox", { name: path })).toBeNull();
});

it.each(["overview","standalone","radar"])("stops before confirmation when current rules cannot be read in %s",async mode=>{
  mockLoads();
  const path="C:\\Windows\\Temp";
  const L=t();
  vi.mocked(api.loadIgnore).mockRejectedValueOnce(Error("unreadable"));
  render(<DiskOverviewPanel onClose={vi.fn()} initialCleanup={mode==="standalone"}
    focusCachePath={mode==="radar"?path:undefined} />);
  if(mode==="overview") fireEvent.click(screen.getByRole("tab",{name:L.diskOverviewTabCleanup}));
  fireEvent.click(await screen.findByRole("checkbox",{name:/C:\\Windows\\Temp/}));
  fireEvent.click(screen.getByRole("button",{name:L.regenClean}));
  await waitFor(()=>expect(toast.error).toHaveBeenCalledWith(L.inventoryRules));
  expect(requestConfirmEx).not.toHaveBeenCalled();
  expect(api.deleteRegenerableLayouts).not.toHaveBeenCalled();
});

it("reports unreadable cache locations and never calls an incomplete inventory empty", async () => {
  mockLoads();
  const partial = { items: [], omitted: 0, unverified: 2, rules_stamp: "sample" };
  vi.mocked(api.regenerableLayouts).mockResolvedValueOnce(partial);
  render(<DiskOverviewPanel initialCleanup onClose={vi.fn()} />);
  expect((await screen.findByRole("alert")).textContent).toContain("2");
  expect(screen.queryByText(/没有可清理或可迁移/)).toBeNull();
});
it("opens regenerable caches alone without collecting other volumes or selecting anything", async () => {
  mockLoads();
  render(<DiskOverviewPanel initialCleanup onClose={vi.fn()} />);
  const choice = await screen.findByRole("checkbox", { name: "C:\\Windows\\Temp" });
  expect(choice).toHaveProperty("checked", false);
  expect(api.listLocalDrives).not.toHaveBeenCalled();
  expect(api.spaceTriage).not.toHaveBeenCalled();
  expect(api.junctionLedger).not.toHaveBeenCalled();
  expect(screen.queryByRole("tab")).toBeNull();
  fireEvent.click(choice);
  const refresh=screen.getByRole("button", { name: t().manageReload });
  refresh.focus();
  fireEvent.click(refresh);
  expect(document.activeElement?.textContent).toBe(t().spaceRegen);
  await waitFor(() => expect(api.regenerableLayouts).toHaveBeenCalledTimes(2));
  expect(await screen.findByRole("checkbox", { name: "C:\\Windows\\Temp" })).toHaveProperty("checked", false);
  expect(api.deleteRegenerableLayouts).not.toHaveBeenCalled();
});

it("renders the volume shape, dead junctions and degraded roots", async () => {
  mockLoads();
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  expect(await screen.findByText(L.diskOverviewJunctionSummary(2, 1))).toBeTruthy();
  expect(screen.getByText(L.diskOverviewSystemVolume("C:", "150.0 GB", "200.0 GB", "50.0 GB"))).toBeTruthy();
  expect(screen.getByRole("note").textContent).toContain("c:\\Program Files\\Docker");
  expect(screen.getByText(L.diskOverviewDegraded("F:\\Gone"))).toBeTruthy();
  expect(screen.getByText(L.diskOverviewJunctionPartial)).toBeTruthy();
});

it.each(["zh", "en"] as const)("reports a truncated overview without an omitted count in %s", async language => {
  setLang(language);
  const L = t();
  mockLoads();
  vi.mocked(api.spaceTriage).mockResolvedValueOnce({
    entries: [{ path: "C:\\Program Files\\Editor", class: "migrate_candidate", reason: "program_body", size_kb: 120, size_capped: false }],
    truncated: true,
  });
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("tab", { name: L.diskOverviewTabCleanup }));
  expect(await screen.findByText(L.triageTruncated)).toBeTruthy();
  expect(screen.queryByText(L.scanOmitted(1))).toBeNull();
});

it.each(["zh", "en"] as const)("reports an unfinished scan separately from an empty result in %s", async language => {
  setLang(language);
  const L = t();
  mockLoads();
  vi.mocked(api.spaceTriage).mockResolvedValueOnce({ entries: [], truncated: false, anchor_budget_exhausted: true });
  vi.mocked(api.regenerableLayouts).mockResolvedValueOnce({ items: [], omitted: 0 });
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  fireEvent.click(await screen.findByRole("tab", { name: L.diskOverviewTabCleanup }));
  expect(await screen.findByText(L.triageAnchorBudgetExhausted)).toBeTruthy();
  expect(screen.queryByText(L.diskOverviewEmpty)).toBeNull();
  expect(screen.queryByText(L.triageTruncated)).toBeNull();
});

it("reuses all pending disk reads when the tool is repeatedly closed and reopened", async () => {
  mockLoads();
  let finish!: () => void;
  const gate = new Promise<void>(resolve => { finish = resolve; });
  function delay<T>(scan: () => Promise<T>) {
    const mock = vi.mocked(scan);
    const read = mock.getMockImplementation()!;
    mock.mockImplementationOnce(() => gate.then(read));
  }
  const scans = [api.listLocalDrives, api.junctionLedger, api.spaceTriage, api.regenerableLayouts];
  delay(api.listLocalDrives);
  delay(api.junctionLedger);
  delay(api.spaceTriage);
  delay(api.regenerableLayouts);

  const panel = <DiskOverviewPanel onClose={vi.fn()} />;
  for (let i = 0; i < 3; i += 1) render(panel).unmount();
  const reopened = render(panel);
  for (const scan of scans) expect(scan).toHaveBeenCalledOnce();

  await act(async () => { finish(); });
  expect(screen.queryByRole("progressbar")).toBeNull();
  expect(screen.getByText(t().diskOverviewJunctionSummary(2, 1))).toBeTruthy();
  reopened.unmount();
  render(panel);
  await screen.findByText(t().diskOverviewJunctionSummary(2, 1));
  for (const scan of scans) expect(scan).toHaveBeenCalledTimes(2);
});

it("shows volume usage while other scans are still pending and avoids a false empty result", async () => {
  mockLoads();
  let finishTriage!: (result: Awaited<ReturnType<typeof api.spaceTriage>>) => void;
  let finishJunction!: (result: Awaited<ReturnType<typeof api.junctionLedger>>) => void;
  vi.mocked(api.spaceTriage).mockReturnValueOnce(new Promise(resolve => { finishTriage = resolve; }));
  vi.mocked(api.junctionLedger).mockReturnValueOnce(new Promise(resolve => { finishJunction = resolve; }));
  vi.mocked(api.regenerableLayouts).mockResolvedValueOnce({ items: [], omitted: 0 });
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  expect(screen.getByRole("progressbar", { name: L.diskOverviewProgressLabel })).toHaveProperty("value", 0);
  expect(await screen.findByText(L.diskOverviewSystemVolume("C:", "150.0 GB", "200.0 GB", "50.0 GB"))).toBeTruthy();
  expect(screen.getByRole("progressbar")).toHaveProperty("value", 2);
  expect(screen.getByRole("status").textContent).toContain(L.diskOverviewStepJunctions);
  fireEvent.click(screen.getByRole("tab", { name: L.diskOverviewTabCleanup }));
  expect(screen.getByRole("status").textContent).toContain(L.diskOverviewStepDirectories);
  expect(screen.queryByText(L.diskOverviewEmpty)).toBeNull();
  await act(async () => finishTriage({ entries: [], truncated: false }));
  expect(screen.getByRole("progressbar")).toHaveProperty("value", 3);
  expect(screen.getByText(L.diskOverviewEmpty)).toBeTruthy();
  await act(async () => finishJunction({ entries: [], omitted: 0, degraded_roots: [] }));
  expect(screen.queryByRole("progressbar")).toBeNull();
});

it("runs the DISM analysis on demand and reports the verdict", async () => {
  mockLoads();
  vi.mocked(api.analyzeComponentStore).mockResolvedValue({
    cleanup_recommended: true,
    explorer_size_bytes: 12_900_000_000,
    actual_size_bytes: 8_450_000_000,
  });
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  fireEvent.click(await screen.findByRole("tab", { name: L.diskOverviewTabComponents }));
  fireEvent.click(screen.getByRole("button", { name: L.diskOverviewAnalyze }));
  await waitFor(() => expect(screen.getByRole("status").textContent).toContain(L.diskOverviewRecommendedYes));
  expect(api.analyzeComponentStore).toHaveBeenCalledTimes(1);
  expect(requestConfirmEx).not.toHaveBeenCalled();
  expect(screen.getByRole("status").textContent).toContain(L.diskOverviewRecommendedYes);
});

it.each([false, true])("offers a restart before standard-mode analysis (accepted: %s)", async ok => {
  mockLoads();
  vi.mocked(api.isElevated).mockResolvedValue(false);
  vi.mocked(requestConfirmEx).mockResolvedValueOnce({ ok, checked: false });
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  await screen.findByText(L.diskOverviewJunctionSummary(2, 1));
  expect(api.isElevated).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("tab", { name: L.diskOverviewTabComponents }));
  const analyze = screen.getByRole("button", { name: L.diskOverviewAnalyze, description: L.diskOverviewWinSxsHint });
  fireEvent.click(analyze);
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    message: L.diskOverviewElevateHint,
    confirmLabel: L.elevateAskOk,
  })));
  await waitFor(() => expect(analyze.getAttribute("aria-disabled")).toBeNull());
  expect(api.elevateRestart).toHaveBeenCalledTimes(ok ? 1 : 0);
  expect(api.analyzeComponentStore).not.toHaveBeenCalled();
});

it("keeps the backend admin refusal when the analysis preflight cannot read the token", async () => {
  mockLoads();
  vi.mocked(api.isElevated).mockRejectedValueOnce(new Error("token unavailable"));
  vi.mocked(api.analyzeComponentStore).mockRejectedValueOnce(new Error(
    "administrator privileges are required to analyze the component store",
  ));
  vi.mocked(requestConfirmEx).mockResolvedValueOnce({ ok: false, checked: false });
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  fireEvent.click(screen.getByRole("tab", { name: L.diskOverviewTabComponents }));
  fireEvent.click(screen.getByRole("button", { name: L.diskOverviewAnalyze }));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    message: L.diskOverviewElevateHint,
  })));
  expect(api.analyzeComponentStore).toHaveBeenCalledOnce();
  expect(api.elevateRestart).not.toHaveBeenCalled();
  expect(toast.error).not.toHaveBeenCalled();
  expect(await screen.findByRole("button", { name: L.diskOverviewAnalyze })).toHaveProperty("disabled", false);
});

it("does not offer a restart after the disk overview is closed during preflight", async () => {
  mockLoads();
  let finish!: (value: boolean) => void;
  vi.mocked(api.isElevated).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  const panel = render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  fireEvent.click(screen.getByRole("tab", { name: L.diskOverviewTabComponents }));
  fireEvent.click(screen.getByRole("button", { name: L.diskOverviewAnalyze }));
  expect(api.isElevated).toHaveBeenCalledOnce();
  panel.unmount();
  await act(async () => finish(false));
  expect(requestConfirmEx).not.toHaveBeenCalled();
  expect(api.analyzeComponentStore).not.toHaveBeenCalled();
});

it("rejoins a pending DISM analysis across four panel openings and can retry", async () => {
  mockLoads();
  let finish!: (value: { cleanup_recommended: boolean; explorer_size_bytes: null; actual_size_bytes: null }) => void;
  vi.mocked(api.analyzeComponentStore).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }))
    .mockResolvedValue({ cleanup_recommended: true, explorer_size_bytes: null, actual_size_bytes: null });
  const L = t();
  const open = () => {
    const panel = render(<DiskOverviewPanel onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole("tab", { name: L.diskOverviewTabComponents }));
    return panel;
  };
  let panel = open();
  fireEvent.click(screen.getByRole("button", { name: L.diskOverviewAnalyze }));
  await waitFor(() => expect(api.analyzeComponentStore).toHaveBeenCalledOnce());
  for (let i = 0; i < 3; i++) {
    panel.unmount();
    panel = open();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: L.diskOverviewAnalyzing }).disabled).toBe(true);
  }
  await act(async () => finish({ cleanup_recommended: false, explorer_size_bytes: null, actual_size_bytes: null }));
  expect(screen.getByRole("status").textContent).toContain(L.diskOverviewRecommendedNo);
  expect(api.analyzeComponentStore).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button", { name: L.diskOverviewAnalyze }));
  await waitFor(() => expect(screen.getByRole("status").textContent).toContain(L.diskOverviewRecommendedYes));
  expect(api.analyzeComponentStore).toHaveBeenCalledTimes(2);
});

/**
 * A second analysis that fails must not leave the previous verdict and sizes
 * on screen as if they were the current answer, and the native reason has to
 * survive instead of collapsing into a generic invoke failure.
 */
it.each([
  ["zh", "dism:timeout", "diskOverviewDismTimeout"],
  ["en", "dism:output_limit", "diskOverviewDismOutputLimit"],
] as const)("drops the stale verdict and keeps the native reason after a failed re-analysis (%s)", async (lang, token, key) => {
  setLang(lang);
  mockLoads();
  vi.mocked(api.analyzeComponentStore)
    .mockResolvedValueOnce({ cleanup_recommended: true, explorer_size_bytes: 12_900_000_000, actual_size_bytes: 8_450_000_000 })
    .mockRejectedValueOnce(token);
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  fireEvent.click(await screen.findByRole("tab", { name: L.diskOverviewTabComponents }));
  fireEvent.click(screen.getByRole("button", { name: L.diskOverviewAnalyze }));
  await waitFor(() => expect(screen.getByRole("status").textContent).toContain(L.diskOverviewRecommendedYes));

  fireEvent.click(screen.getByRole("button", { name: L.diskOverviewAnalyze }));
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toContain(L[key]);
  expect(alert.textContent).not.toMatch(/上方|above|\.The/);
  expect(document.body.textContent).not.toContain(L.diskOverviewRecommendedYes);
  expect(screen.queryByRole("status")).toBeNull();
  expect(toast.error).toHaveBeenCalledWith(L[key]);

  // A later success replaces the failure state.
  vi.mocked(api.analyzeComponentStore).mockResolvedValueOnce({
    cleanup_recommended: false, explorer_size_bytes: null, actual_size_bytes: null,
  });
  fireEvent.click(screen.getByRole("button", { name: L.diskOverviewAnalyze }));
  await waitFor(() => expect(screen.getByRole("status").textContent).toContain(L.diskOverviewRecommendedNo));
  expect(screen.queryByRole("alert")).toBeNull();
});

it("clears the previous verdict as soon as a new analysis starts", async () => {
  mockLoads();
  let finish!: (value: { cleanup_recommended: boolean; explorer_size_bytes: null; actual_size_bytes: null }) => void;
  vi.mocked(api.analyzeComponentStore)
    .mockResolvedValueOnce({ cleanup_recommended: true, explorer_size_bytes: null, actual_size_bytes: null })
    .mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  fireEvent.click(await screen.findByRole("tab", { name: L.diskOverviewTabComponents }));
  fireEvent.click(screen.getByRole("button", { name: L.diskOverviewAnalyze }));
  await waitFor(() => expect(screen.getByRole("status").textContent).toContain(L.diskOverviewRecommendedYes));

  fireEvent.click(screen.getByRole("button", { name: L.diskOverviewAnalyze }));
  await waitFor(() => expect(api.analyzeComponentStore).toHaveBeenCalledTimes(2));
  // The verdict is part of a longer status with sizes. Check the entire result.
  expect(screen.queryByRole("status")).toBeNull();
  expect(document.body.textContent).not.toContain(L.diskOverviewRecommendedYes);
  await act(async () => finish({ cleanup_recommended: false, explorer_size_bytes: null, actual_size_bytes: null }));
  expect(screen.getByRole("status").textContent).toContain(L.diskOverviewRecommendedNo);
});

it("renders the triage rows with class labels and sizes", async () => {
  mockLoads();
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  fireEvent.click(await screen.findByRole("tab", { name: L.diskOverviewTabCleanup }));
  expect(await screen.findByText("C:\\Windows\\SoftwareDistribution\\Download")).toBeTruthy();
  expect(screen.getAllByText(L.triageClassDelete).length).toBeGreaterThan(0);
  expect(screen.getByText(L.triageClassShowOnly)).toBeTruthy();
  // Size ordering is decided server-side; the panel renders what it receives.
  expect(screen.getByText("C:\\hiberfil.sys")).toBeTruthy();
});

it("splits the panel into tabs and renders class names as muted status text", async () => {
  mockLoads();
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  expect(
    (await screen.findByRole("tab", { name: L.diskOverviewTabOverview })).getAttribute(
      "aria-selected",
    ),
  ).toBe("true");
  // The overview offers a single hand-off to the actionable list.
  fireEvent.click(await screen.findByRole("button", { name: L.diskOverviewOpenActions(2) }));
  expect(screen.getByRole("tab", { name: L.diskOverviewTabCleanup }).getAttribute("aria-selected")).toBe(
    "true",
  );
  // Status labels carry the muted tone, never the accent link color.
  const migrateLabels = screen.getAllByText(L.triageClassMigrate);
  expect(migrateLabels[0]!.style.color).toBe("var(--muted)");
  expect(screen.queryByRole("button", { name: L.diskOverviewAnalyze })).toBeNull();
  fireEvent.click(screen.getByRole("tab", { name: L.diskOverviewTabComponents }));
  expect(screen.getByRole("button", { name: L.diskOverviewAnalyze })).toBeTruthy();
});

it("keeps the scope note on the overview", async () => {
  mockLoads();
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  expect(await screen.findByText(t().diskOverviewScopeNote)).toBeTruthy();
});

it("pins cleanable rows to the top of the action list", async () => {
  mockLoads();
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  fireEvent.click(await screen.findByRole("tab", { name: L.diskOverviewTabCleanup }));
  const items = await within(screen.getByRole("tabpanel", { name: L.diskOverviewTabCleanup })).findAllByRole("listitem");
  const text = items.map((i) => i.textContent ?? "");
  // The one deletable layout leads, even though the server sorted by size.
  expect(text[0]).toContain("C:\\Windows\\Temp");
  // Blocked deletes still precede migration candidates.
  const blocked = text.findIndex((x) => x.includes("C:\\Windows\\CbsTemp"));
  const migrate = text.findIndex((x) => x.includes("C:\\Program Files\\Lenovo"));
  expect(blocked).toBeGreaterThan(0);
  expect(blocked).toBeLessThan(migrate);
  // Leave/display-only rows sink to the bottom.
  expect(text[text.length - 1]).toContain("C:\\hiberfil.sys");
});

it("offers regenerable cleanup with a no-backup confirm and reports the result", async () => {
  mockLoads();
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  fireEvent.click(await screen.findByRole("tab", { name: L.diskOverviewTabCleanup }));
  // The blocked layout is visibly disabled with its reason. The row renders
  // the reason after a dash prefix, so match the key's text rather than the
  // whole line.
  expect(await screen.findByText(new RegExp(L.regenBlockServicing))).toBeTruthy();
  // Scope by the checkbox name: the triage row carries the same path.
  fireEvent.click(screen.getByRole("checkbox", { name: /C:\\Windows\\Temp/ }));
  fireEvent.click(screen.getByRole("button", { name: L.regenClean }));
  // The confirm restates the no-backup contract before anything runs.
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledTimes(1));
  const opts = vi.mocked(requestConfirmEx).mock.calls[0]![0];
  expect(opts.message).toBe(L.regenCleanConfirm(1, formatSize(1200)));
  await waitFor(() =>
    expect(api.deleteRegenerableLayouts).toHaveBeenCalledWith(["C:\\Windows\\Temp"],"revision"),
  );
  await waitFor(() => expect(toast.success).toHaveBeenCalled());
  expect(vi.mocked(toast.success).mock.calls[0]![0]).toBe(L.regenDone(1, formatSize(1200)));
});


it.each(["permission","granted","refused","confirm"] as const)("retires DISM prompts on a tab change during %s",async mode=>{
  mockLoads();
  const L=t();
  let finish!:()=>void;
  if(mode==="permission" || mode==="granted"){
    vi.mocked(api.isElevated).mockReturnValueOnce(new Promise(resolve=>{finish=()=>resolve(mode==="granted");}));
  }else if(mode==="refused"){
    vi.mocked(api.analyzeComponentStore).mockReturnValueOnce(new Promise((_,reject)=>{
      finish=()=>reject(new Error("administrator privileges are required to analyze the component store"));
    }));
  }else{
    vi.mocked(api.isElevated).mockResolvedValueOnce(false);
    vi.mocked(requestConfirmEx).mockReturnValueOnce(new Promise(resolve=>{finish=()=>resolve({ok:true,checked:false});}));
  }
  render(<DiskOverviewPanel onClose={vi.fn()}/>);
  const components=await screen.findByRole("tab",{name:L.diskOverviewTabComponents});
  fireEvent.click(components);
  fireEvent.click(screen.getByRole("button",{name:L.diskOverviewAnalyze}));
  await waitFor(()=>expect(finish).toBeTypeOf("function"));
  fireEvent.click(screen.getByRole("tab",{name:L.diskOverviewTabCleanup}));
  // Leaving and coming back does not restore approval from an earlier visit.
  fireEvent.click(components);
  await act(async()=>finish());
  expect.soft(requestConfirmEx).toHaveBeenCalledTimes(Number(mode==="confirm"));
  expect.soft(api.elevateRestart).not.toHaveBeenCalled();
  expect.soft(api.analyzeComponentStore).toHaveBeenCalledTimes(Number(mode==="refused"));
  if(mode==="confirm")expect.soft(vi.mocked(requestConfirmEx).mock.calls[0]?.[0].signal?.aborted).toBe(true);
  expect(screen.getByRole("button",{name:L.diskOverviewAnalyze})).toHaveProperty("disabled",false);
});

it.each(["tab","migration","prompt","sent"] as const)("bounds disk cleanup to the current view (%s)",async mode=>{
  mockLoads();
  const L=t();
  const path="C:\\Windows\\Temp";
  let finish!:()=>void;
  if(mode==="sent")vi.mocked(api.deleteRegenerableLayouts).mockReturnValueOnce(new Promise(resolve=>{
    finish=()=>resolve({cleaned:[path],skipped:[],reclaimed_kb:1200});
  }));
  else if(mode==="prompt")vi.mocked(requestConfirmEx).mockReturnValueOnce(new Promise(resolve=>{
    finish=()=>resolve({ok:true,checked:false});
  }));
  else vi.mocked(api.loadIgnore).mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve({names:[],publishers:[],paths:[]});
  }));
  const migrate=vi.fn();
  const page=(active:boolean)=><div hidden={!active}>
    <DiskOverviewPanel onClose={vi.fn()} onMigrate={migrate} active={active}/>
  </div>;
  const view=render(page(true));
  const cleanupTab=await screen.findByRole("tab",{name:L.diskOverviewTabCleanup});
  fireEvent.click(cleanupTab);
  fireEvent.click(await screen.findByRole("button",{name:L.triageActionClean+": "+path}));
  await waitFor(()=>expect(finish).toBeTypeOf("function"));
  if(mode==="migration"){
    fireEvent.click(screen.getByRole("button",{name:L.triageActionMigrate+": C:\\Program Files\\Lenovo"}));
    expect(migrate).toHaveBeenCalledOnce();
    view.rerender(page(false));
    view.rerender(page(true));
  }else{
    fireEvent.click(screen.getByRole("tab",{name:L.diskOverviewTabOverview}));
    fireEvent.click(cleanupTab);
  }
  await act(async()=>finish());
  expect.soft(requestConfirmEx).toHaveBeenCalledTimes(Number(mode==="prompt" || mode==="sent"));
  expect.soft(api.deleteRegenerableLayouts).toHaveBeenCalledTimes(Number(mode==="sent"));
  if(mode==="prompt")expect.soft(vi.mocked(requestConfirmEx).mock.calls[0]?.[0].signal?.aborted).toBe(true);
  if(mode==="sent") {
    await waitFor(()=>expect(api.regenerableLayouts).toHaveBeenCalledTimes(2));
    expect(screen.queryByLabelText(L.actionResult)?.textContent).toContain(L.regenDone(1,formatSize(1200)));
    fireEvent.click(screen.getByRole("tab",{name:L.diskOverviewTabOverview}));
    fireEvent.click(cleanupTab);
    expect(screen.queryByLabelText(L.actionResult)?.textContent).toContain(L.regenDone(1,formatSize(1200)));
  }
  else expect(api.regenerableLayouts).toHaveBeenCalledOnce();
});


it.each(["overview-all","overview-one","standalone-all","standalone-one"] as const)(
  "keeps all cache selection controls in sync during preflight and confirmation (%s)",async mode=>{
    mockLoads();
    const first="C:\\Windows\\Temp";
    const second="C:\\Windows\\CbsTemp";
    const available=[first,second].map(path=>({path,reason:"win_temp",size_kb:1200,size_capped:false,deletable:true,block_reason:null}));
    vi.mocked(api.regenerableLayouts).mockResolvedValue({rules_stamp:"selection",items:available,omitted:0});
    let finishCheck!:()=>void;
    vi.mocked(api.loadIgnore).mockImplementationOnce(()=>new Promise(resolve=>{
      finishCheck=()=>resolve({names:[],publishers:[],paths:[]});
    }));
    let reply!:(ok:boolean)=>void;
    vi.mocked(requestConfirmEx).mockReturnValueOnce(new Promise(resolve=>{
      reply=ok=>resolve({ok,checked:false});
    }));
    render(<DiskOverviewPanel onClose={vi.fn()} initialCleanup={mode.startsWith("standalone")}/>);
    const L=t();
    if (mode.startsWith("overview"))fireEvent.click(screen.getByRole("tab",{name:L.diskOverviewTabCleanup}));
    const boxes=await screen.findAllByRole("checkbox");
    const all=mode.endsWith("all");
    if (all)fireEvent.click(screen.getByRole("button",{name:L.regenSelectAll}));
    else fireEvent.click(boxes[0]!);
    const paths=boxes.filter(b=>(b as HTMLInputElement).checked).map(b=>b.getAttribute("aria-label")!);
    expect(paths).toHaveLength(all?2:1);
    fireEvent.click(screen.getByRole("button",{name:L.regenClean}));
    await waitFor(()=>expect(finishCheck).toBeTypeOf("function"));
    const verify=()=>{
      const toggle=screen.getByRole("button",{name:new RegExp(L.regenSelectAll+"|"+L.regenClearSelection)});
      expect.soft(toggle).toHaveProperty("disabled",true);
      fireEvent.click(toggle);
      for(const box of boxes) {
        expect.soft(box).toHaveProperty("disabled",true);
        expect.soft(box).toHaveProperty("checked",paths.includes(box.getAttribute("aria-label")!));
      }
    };
    verify();
    await act(async()=>finishCheck());
    await waitFor(()=>expect(reply).toBeTypeOf("function"));
    verify();
    expect(requestConfirmEx).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({targets:paths}));
    await act(async()=>reply(all));
    if(all)expect(api.deleteRegenerableLayouts).toHaveBeenCalledExactlyOnceWith(paths,"selection");
    else {
      expect(api.deleteRegenerableLayouts).not.toHaveBeenCalled();
      const select=screen.getByRole("button",{name:L.regenSelectAll});
      expect(select).toHaveProperty("disabled",false);
      fireEvent.click(select);
      for(const box of boxes) expect(box).toHaveProperty("checked",true);
    }
  },
);

it.each(["dism:timeout","dism:output_limit","inventory:rules","volume"] as const)(
  "renders the existing disk diagnostic in the current language without rerunning %s",async token=>{
    mockLoads();
    setLang("zh");
    const disk=token==="volume";
    if(disk)vi.mocked(api.listLocalDrives).mockRejectedValueOnce(new Error("inventory:rules"));
    else vi.mocked(api.analyzeComponentStore).mockRejectedValueOnce(new Error(token));
    const view=render(<DiskOverviewPanel onClose={vi.fn()}/>);
    if(!disk){
      fireEvent.click(await screen.findByRole("tab",{name:t().diskOverviewTabComponents}));
      fireEvent.click(screen.getByRole("button",{name:t().diskOverviewAnalyze}));
    }
    const reason=()=>token==="dism:timeout"?t().diskOverviewDismTimeout:token==="dism:output_limit"?t().diskOverviewDismOutputLimit:t().inventoryRules;
    const zh=reason();
    expect((await screen.findByRole("alert")).textContent).toContain(zh);
    expect.soft(screen.getByRole("alert").textContent).not.toMatch(/上方|above/);
    setLang("en");
    view.rerender(<DiskOverviewPanel onClose={vi.fn()}/>);
    const alert=screen.getByRole("alert");
    expect.soft(alert.textContent).toContain(reason());
    expect.soft(alert.textContent).not.toContain(zh);
    expect.soft(alert.textContent).not.toMatch(/above|\.The/);
    setLang("zh");
    view.rerender(<DiskOverviewPanel onClose={vi.fn()}/>);
    expect(screen.getByRole("alert").textContent).toContain(zh);
    expect(api.listLocalDrives).toHaveBeenCalledOnce();
    expect(api.analyzeComponentStore).toHaveBeenCalledTimes(Number(!disk));
  },
);

it("acts from the triage rows: clean a regenerable layout and hand a migration candidate over", async () => {
  mockLoads();
  const onMigrate = vi.fn();
  render(<DiskOverviewPanel onClose={vi.fn()} onMigrate={onMigrate} />);
  const L = t();
  fireEvent.click(await screen.findByRole("tab", { name: L.diskOverviewTabCleanup }));
  // Cleaning from the row runs the same guarded confirm + delete path.
  fireEvent.click(
    await screen.findByRole("button", { name: `${L.triageActionClean}: C:\\Windows\\Temp` }),
  );
  await waitFor(() =>
    expect(api.deleteRegenerableLayouts).toHaveBeenCalledWith(["C:\\Windows\\Temp"],"revision"),
  );
  // Migration candidates are handed to the migration tool with the path.
  fireEvent.click(
    screen.getByRole("button", {
      name: `${L.triageActionMigrate}: C:\\Program Files\\Lenovo`,
    }),
  );
  expect(onMigrate).toHaveBeenCalledWith("C:\\Program Files\\Lenovo");
});

it("opens the parent folder of a dead junction and the folder of an action row", async () => {
  mockLoads();
  vi.mocked(api.openPath).mockResolvedValue(undefined);
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  fireEvent.click(
    await screen.findByRole("button", { name: `${L.openLocation}: c:\\Program Files\\Docker` }),
  );
  await waitFor(() => expect(api.openPath).toHaveBeenCalledWith("c:\\Program Files"));
  fireEvent.click(screen.getByRole("tab", { name: L.diskOverviewTabCleanup }));
  fireEvent.click(
    screen.getByRole("button", {
      name: `${L.openLocation}: C:\\Windows\\SoftwareDistribution\\Download`,
    }),
  );
  await waitFor(() =>
    expect(api.openPath).toHaveBeenCalledWith("C:\\Windows\\SoftwareDistribution\\Download"),
  );
});

it("retry clears the error banner on success and replaces it on failure", async () => {
  // First load fails; the retry succeeds and must not keep reporting the old
  // failure (the alert is panel-level and would otherwise never go away).
  vi.mocked(api.listLocalDrives).mockRejectedValueOnce(new Error("drive listing failed"));
  mockLoads();
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  expect(await screen.findByRole("alert").then((el) => el.textContent)).toContain(
    "drive listing failed",
  );
  // With the error state up, the cleanup tab must not read as an empty list.
  fireEvent.click(screen.getByRole("tab", { name: L.diskOverviewTabCleanup }));
  fireEvent.click(screen.getByRole("button", { name: L.retry }));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(screen.getByRole("tabpanel", { name: L.diskOverviewTabCleanup })).toBeTruthy();
});

it("retry replaces the banner text when it fails again", async () => {
  vi.mocked(api.listLocalDrives)
    .mockRejectedValueOnce(new Error("first failure"))
    .mockRejectedValue(new Error("second failure"));
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  expect(await screen.findByRole("alert").then((el) => el.textContent)).toContain("first failure");
  fireEvent.click(screen.getByRole("button", { name: L.retry }));
  await waitFor(() =>
    expect(screen.getByRole("alert").textContent).toContain("second failure"),
  );
});

it("moves focus to the newly activated tab with the arrow keys", async () => {
  mockLoads();
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  await screen.findByText(L.diskOverviewScopeNote);
  const overviewTab = screen.getByRole("tab", { name: L.diskOverviewTabOverview });
  const cleanupTab = screen.getByRole("tab", { name: L.diskOverviewTabCleanup });
  expect(document.activeElement).not.toBe(cleanupTab);
  fireEvent.keyDown(overviewTab, { key: "ArrowRight" });
  expect(cleanupTab.getAttribute("aria-selected")).toBe("true");
  // WAI-ARIA tabs: the selection and the focus must move together, or the
  // reader keeps announcing the abandoned tab.
  expect(document.activeElement).toBe(cleanupTab);
});

it("offers retry directly in the overview and reruns only the failed scan", async () => {
  // First load fails to surface the retry; the retry itself hangs, so the
  // in-flight guard must keep the button disabled instead of allowing a
  // second concurrent load.
  vi.mocked(api.listLocalDrives).mockRejectedValueOnce(new Error("first failure"));
  render(<DiskOverviewPanel onClose={vi.fn()} />);
  const L = t();
  expect(await screen.findByRole("alert").then((el) => el.textContent)).toContain("first failure");
  const retry = screen.getByRole("button", { name: L.retry });
  let finish!: (drives: Awaited<ReturnType<typeof api.listLocalDrives>>) => void;
  vi.mocked(api.listLocalDrives).mockReturnValue(new Promise(resolve => { finish = resolve; }));
  fireEvent.click(retry);
  expect(screen.queryByRole("button", { name: L.retry })).toBeNull();
  expect(screen.getByRole("status").textContent).toContain(L.diskOverviewStepVolume);
  expect(api.listLocalDrives).toHaveBeenCalledTimes(2);
  expect(api.junctionLedger).toHaveBeenCalledOnce();
  expect(api.spaceTriage).toHaveBeenCalledOnce();
  expect(api.regenerableLayouts).toHaveBeenCalledOnce();
  await act(async () => { finish([]); });
});

it("updates the cache confirmation language after preflight", async () => {
  mockLoads();
  vi.mocked(api.loadIgnore).mockImplementationOnce(async () => {
    setLang("en");
    return { names: [], publishers: [], paths: [] };
  });
  vi.mocked(requestConfirmEx).mockResolvedValueOnce({ ok:false, checked:false });
  render(<DiskOverviewPanel onClose={vi.fn()} initialCleanup />);
  fireEvent.click(await screen.findByRole("checkbox",{name:/C:\\Windows\\Temp/}));
  fireEvent.click(screen.getByRole("button",{name:t().regenClean}));
  await waitFor(()=>expect(requestConfirmEx).toHaveBeenCalledOnce());
  expect(api.deleteRegenerableLayouts).not.toHaveBeenCalled();
  expect(requestConfirmEx).toHaveBeenCalledWith(expect.objectContaining({title:t().regenTitle,
    confirmLabel:t().regenClean, message:t().regenCleanConfirm(1,formatSize(1200)), targets:["C:\\Windows\\Temp"]}));
});

it.each(["overview","standalone","radar"] as const)("does not refresh a detached %s panel after cleanup", async mode => {
  mockLoads();
  const path = "C:\\Windows\\Temp";
  let finish!: () => void;
  vi.mocked(api.deleteRegenerableLayouts).mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({cleaned:[path], skipped:[], reclaimed_kb:1200});
  }));
  const view=render(<DiskOverviewPanel onClose={vi.fn()} initialCleanup={mode==="standalone"}
    focusCachePath={mode==="radar"?path:undefined} />);
  if(mode==="overview") fireEvent.click(screen.getByRole("tab",{name:t().diskOverviewTabCleanup}));
  fireEvent.click(await screen.findByRole("checkbox",{name:/C:\\Windows\\Temp/}));
  fireEvent.click(screen.getByRole("button",{name:t().regenClean}));
  await waitFor(()=>expect(api.deleteRegenerableLayouts).toHaveBeenCalledOnce());
  const reads=()=>[api.listLocalDrives,api.junctionLedger,api.spaceTriage,api.regenerableLayouts]
    .map(read=>vi.mocked(read).mock.calls.length);
  const before=reads();
  view.unmount();
  await act(async()=>{finish();});
  expect(toast.success).toHaveBeenCalledOnce();
  expect(reads()).toEqual(before);
});

it("refreshes the reopened cache view without accepting a pre-write scan",async()=>{
  mockLoads();
  const path="C:\\Windows\\Temp";
  let finish!: () => void;
  vi.mocked(api.deleteRegenerableLayouts).mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve({cleaned:[path],skipped:[],reclaimed_kb:1200});
  }));
  const panel=<DiskOverviewPanel initialCleanup onClose={vi.fn()}/>;
  const first=render(panel);
  fireEvent.click(await screen.findByRole("checkbox",{name:/C:\\Windows\\Temp/}));
  fireEvent.click(screen.getByRole("button",{name:t().regenClean}));
  await waitFor(()=>expect(api.deleteRegenerableLayouts).toHaveBeenCalledOnce());
  first.unmount();
  let stale!: () => void;
  vi.mocked(api.regenerableLayouts).mockImplementationOnce(()=>new Promise(resolve=>{
    stale=()=>resolve({rules_stamp:"stale",items:[{path,size_kb:20,reason:"win_temp",size_capped:false,deletable:true,block_reason:null}],omitted:0});
  })).mockResolvedValueOnce({rules_stamp:"current",items:[],omitted:0});
  render(panel);
  await waitFor(()=>expect(api.regenerableLayouts).toHaveBeenCalledTimes(2));
  await act(async()=>{finish();});
  await act(async()=>{stale();});
  expect(api.regenerableLayouts).toHaveBeenCalledTimes(3);
  expect(screen.queryByRole("checkbox",{name:/C:\\Windows\\Temp/})).toBeNull();
  expect(api.deleteRegenerableLayouts).toHaveBeenCalledTimes(1);
});


it.each(["overview","standalone","radar"] as const)("refreshes each live %s reader exactly once across both write notifications",async mode=>{
  const {space}=await import("../lib/spaceMeter");
  for(const success of [true,false]){
    mockLoads();
    const path="C:\\Windows\\Temp";
    let finish!:()=>void,complete!:()=>void;
    vi.mocked(api.deleteRegenerableLayouts).mockImplementationOnce(async()=>{
      finish=space.write();
      await new Promise<void>(resolve=>{complete=resolve;});
      if(!success) throw new Error("copy:changed");
      return {cleaned:[path],skipped:[],reclaimed_kb:10};
    });
    const view=render(<DiskOverviewPanel onClose={vi.fn()} initialCleanup={mode==="standalone"} focusCachePath={mode==="radar"?path:undefined}/>);
    if(mode==="overview")fireEvent.click(screen.getByRole("tab",{name:t().diskOverviewTabCleanup}));
    fireEvent.click(await screen.findByRole("checkbox",{name:/C:\\Windows\\Temp/}));
    const watchers=mode==="overview"?[api.regenerableLayouts,api.listLocalDrives,api.junctionLedger,api.spaceTriage]:[api.regenerableLayouts];
    const count=()=>watchers.map(w=>vi.mocked(w).mock.calls.length);
    const before=count();
    fireEvent.click(screen.getByRole("button",{name:t().regenClean}));
    await waitFor(()=>expect(complete).toBeTypeOf("function"));
    await act(async()=>finish());
    await act(async()=>complete());
    expect(count()).toEqual(before.map(n=>n+1));
    view.unmount();vi.clearAllMocks();
  }
});

it("holds disk reads after an unconfirmed vendor exit uncertainty in disk overview",async()=>{
 const {space}=await import("../lib/spaceMeter");
 mockLoads();
 render(<DiskOverviewPanel onClose={vi.fn()}/>);
 const count=()=>[api.regenerableLayouts,api.listLocalDrives,api.junctionLedger,api.spaceTriage].map(f=>vi.mocked(f).mock.calls.length);
 await waitFor(()=>expect(vi.mocked(api.spaceTriage).mock.calls.length).toBeGreaterThan(0));
 const before=count();
 let end!:()=>void;
 await act(async()=>{end=space.write();});
 const during=count();
 await act(async()=>{space.vendorUnconfirmed();end();});
 const after=count();
 expect(during).toEqual(before);
 expect(after).toEqual(before);
 cleanup();
 render(<DiskOverviewPanel onClose={vi.fn()}/>);
 await act(async()=>{const end=space.write();end();});
 expect(count()).toEqual(before);
 expect(document.body.textContent).toContain(t().vendorUnavailable);
});

it("explains a paused directory check without offering a futile retry",async()=>{
  const {space}=await import("../lib/spaceMeter");
  mockLoads();
  space.vendorUnconfirmed();
  const n=vi.mocked(api.regenerableLayouts).mock.calls.length;
  render(<RegenerableCacheHint path="C:\Fixture" onOpen={vi.fn()}/>);
  expect(screen.getByRole("status").textContent).toContain(t().vendorUnavailable);
  expect(screen.queryByRole("button")).toBeNull();
  expect(vi.mocked(api.regenerableLayouts).mock.calls).toHaveLength(n);
});

it("keeps a delayed cleanup receipt confined to its original cache folder", async () => {
  mockLoads();
  const L = t();
  const path = "C:\\Windows\\Temp";
  let finish!: () => void;
  vi.mocked(api.deleteRegenerableLayouts).mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({ cleaned: [path], skipped: [], reclaimed_kb: 1200 });
  }));
  const page = (target: string) => <DiskOverviewPanel onClose={vi.fn()} focusCachePath={target} />;
  const first = render(page(path));
  fireEvent.click(await screen.findByRole("checkbox", { name: path }));
  fireEvent.click(screen.getByRole("button", { name: L.regenClean }));
  await waitFor(() => expect(api.deleteRegenerableLayouts).toHaveBeenCalledOnce());
  first.unmount();
  const reopened = render(page(path));
  await act(async () => finish());
  expect((await screen.findByLabelText(L.actionResult)).textContent).toContain(L.regenDone(1, formatSize(1200)));
  reopened.rerender(page("C:\\Other"));
  expect(screen.queryByLabelText(L.actionResult)).toBeNull();
  expect(api.deleteRegenerableLayouts).toHaveBeenCalledOnce();
});

it.each(["overview","closed","hidden"])("keeps a receipt when cleanup finished in a %s view", async other => {
 mockLoads();const L=t(),path="C:\\Windows\\Temp";let done!:()=>void;
 vi.mocked(api.deleteRegenerableLayouts).mockImplementationOnce(()=>new Promise(resolve=>{done=()=>resolve({cleaned:[],skipped:[{path,message:"servicing_busy"}],reclaimed_kb:0});}));
 const page=(target:string)=><DiskOverviewPanel key={target} onClose={vi.fn()} initialCleanup={target===path}/>;
 const view=render(page(path));
 fireEvent.click(await screen.findByRole('checkbox',{name:path}));
 fireEvent.click(screen.getByRole("button",{name:L.regenClean}));
 await waitFor(()=>expect(api.deleteRegenerableLayouts).toHaveBeenCalledOnce());
 view.unmount();
 const neighbor = other === "closed" ? null : render(other === "overview"
   ? page("C:\\Other")
   : <div hidden><DiskOverviewPanel onClose={vi.fn()} initialCleanup active={false}/></div>);
 await act(async()=>done());
 if(neighbor)expect(screen.queryByLabelText(L.actionResult)).toBeNull();
 neighbor?.unmount();
 render(page(path));
 await screen.findByRole('checkbox',{name:path});
 expect(api.deleteRegenerableLayouts).toHaveBeenCalledOnce();

 expect(screen.getByLabelText(L.actionResult).textContent).toContain(path);
});
