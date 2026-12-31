// @vitest-environment jsdom
// the specialty scan panel's presentation layer had zero coverage — the
// four pre-existing cases only exercised feedback severity / refresh targets /
// openPath / cancel state. Everything below renders the panel against payloads
// copied from the Rust scanners (`toolcache.rs::push_item`, `installers.rs::
// push_item` / `push_dir_item`, `scanner/mod.rs::CleanupItem`) and asserts the
// presentation facts a user actually relies on.
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { ScopedScanPanel } from "../components/ScopedScanPanel";
import { api } from "../lib/api";
import { toast } from "../lib/toast";
import { setLang, t, formatSize } from "../i18n";
import { backendText } from "../lib/backendText";
import type { CleanupItem, FullCleanupReport, ScopedScanResult } from "../types";

vi.mock("../lib/api", () => ({ api: { diagnoseLockedPath: vi.fn(), endLockingProcess: vi.fn(), fullCleanup: vi.fn(), openPath: vi.fn(async () => {}), appIconData: vi.fn(async () => null),
  beginAssociationScan: vi.fn(async () => 501), cancelAssociationScan: vi.fn(async () => {}),
  associationScanProgress: vi.fn(async () => null) } }));
vi.mock("../lib/confirm", () => ({ requestConfirmEx: vi.fn(async () => ({ ok: true, checked: false })) }));
vi.mock("../lib/toast", () => ({ toast: { info: vi.fn(), error: vi.fn(), success: vi.fn() } }));
afterEach(cleanup);
beforeEach(() => { vi.clearAllMocks(); setLang("zh"); });

/** `toolcache.rs::push_item` with `confirmed == true`. */
const toolCache = (path: string, domain: string, sizeKb: number | null = null): CleanupItem => ({
  path, kind: "dir", score: 90, confidence: "confirmed", risk: "low",
  reason: `tool cache (${domain})`,
  evidence: [{ code: "tool_cache", label: domain, weight: 50, detail: `${domain}\\${path}` }],
  shared: false, size_kb: sizeKb, bucket: domain,
});

/** `toolcache.rs::push_item` with `confirmed == false` (shared-root child). */
const sharedChild = (path: string, domain: string, sizeKb: number | null = null): CleanupItem => ({
  path, kind: "dir", score: 50, confidence: "suspected", risk: "medium",
  reason: "shared tool cache",
  evidence: [{ code: "tool_cache_shared", label: domain, weight: 30, detail: path }],
  shared: false, size_kb: sizeKb, bucket: domain,
});

/** `installers.rs::push_dir_item` (updater cache directory). */
const updaterDir = (path: string, sizeKb: number | null = null): CleanupItem => ({
  path, kind: "dir", score: 50, confidence: "suspected", risk: "medium",
  reason: "updater cache",
  evidence: [{ code: "updater_cache", label: "updater", weight: 35, detail: "updater_cache" }],
  shared: false, size_kb: sizeKb, bucket: "updater_cache",
});

/** `installers.rs::push_item` (a downloaded installer package). */
const installerFile = (path: string, sizeKb: number | null = null): CleanupItem => ({
  path, kind: "file", score: 50, confidence: "suspected", risk: "medium",
  reason: "possible installer package",
  evidence: [{ code: "installer_setup_name", label: path, weight: 30, detail: "downloads" }],
  shared: false, user_library: true, size_kb: sizeKb, bucket: "download_pkg",
});

/** PERF-A: a walk that hit a bound reports a lower bound, not a fake exact. */
const cappedToolCache = (path: string, kb: number): CleanupItem => ({
  ...toolCache(path, "dev", kb),
  size_capped: true,
});

const result = (items: CleanupItem[], over: Partial<ScopedScanResult> = {}): ScopedScanResult =>
  ({ items, omitted: 0, degraded: [], ...over });

const report = (over: Partial<FullCleanupReport> = {}): FullCleanupReport => ({
  app_name: "专项缓存清理", dry_run: false, backup_dir: "", uninstall_ok: false, uninstall_message: "",
  deleted: 1, failed: 0, skipped: 0, aborted: false, restore_point_ok: false, restore_point_msg: "",
  errors: [], item_details: [], ...over,
});

it.each(["retry","close"] as const)("retires only the scoped open failure on %s",async mode=>{
  const path="C:\\cache\\index";
  const retire=vi.fn();
  const onError=vi.fn(()=>retire);
  vi.mocked(api.openPath).mockRejectedValueOnce("open_path:not_found").mockResolvedValueOnce(undefined);
  const scan=vi.fn(async()=>result([toolCache(path,"dev",10)]));
  const view=render(<ScopedScanPanel title={t().toolcacheTitle} hint="" appName={t().toolcacheTitle}
    scan={scan} cleanupSource="toolcache" onClose={vi.fn()} onError={onError} onLastReport={vi.fn()}/>);
  const open=await screen.findByRole("button",{name:new RegExp("^"+t().openLocation)});
  fireEvent.click(open);
  await waitFor(()=>expect(onError).toHaveBeenCalledOnce());
  if(mode==="close")view.unmount();
  else fireEvent.click(open);
  await waitFor(()=>expect(retire).toHaveBeenCalledOnce());
  expect(scan).toHaveBeenCalledOnce();
  expect(api.openPath).toHaveBeenCalledTimes(mode==="close"?1:2);
  expect(vi.mocked(api.openPath).mock.calls).toEqual(mode==="close"?[[path]]:[[path],[path]]);
});

const panel = (scan: () => Promise<ScopedScanResult>) =>
  render(<ScopedScanPanel title={t().toolcacheTitle} hint="" appName={t().toolcacheTitle}
    scan={scan} cleanupSource="toolcache" onClose={vi.fn()} onError={vi.fn()} onLastReport={vi.fn()} />);

it("requires a fresh choice after a read-only scope check, including newly eligible rows", async () => {
  const item = toolCache("C:\\Apps\\Editor\\CachedData", "browser", 512 * 1024);
  const blocked = { ...item, evidence: [{ code: "scope_blocked", label: "personal data check incomplete", detail: "", weight: 0 }] };
  const scan = vi.fn().mockResolvedValueOnce(result([blocked])).mockResolvedValueOnce(result([item]));
  panel(scan);
  await screen.findByText(item.path);
  const check = screen.getByRole("button", { name: t().scopeCheckAgain });
  check.focus();
  fireEvent.click(check);
  expect(document.activeElement?.textContent).toBe(t().toolcacheTitle);
  await waitFor(() => expect(scan).toHaveBeenCalledTimes(2));
  const checkbox = (await screen.findByText(item.path)).closest("label")!.querySelector("input")!;
  expect(checkbox.disabled).toBe(false);
  expect(checkbox.checked).toBe(false);
  expect(api.fullCleanup).not.toHaveBeenCalled();
});

it("keeps an unverified folder out of cleanup and names the selected cache in one concise confirmation", async () => {
  const {requestConfirmEx} = await import("../lib/confirm");
  const blocked = {...toolCache("C:\\Apps\\Blocked\\Cache", "browser"),evidence:[
    {code:"scope_blocked",label:"personal data check incomplete",detail:"",weight:0}]};
  const safe = toolCache("C:\\Apps\\Editor\\CachedData", "browser", 512*1024);
  vi.mocked(requestConfirmEx).mockResolvedValueOnce({ok:false,checked:false});
  panel(async()=>result([blocked,safe]));
  await screen.findByText(blocked.path);
  const input = screen.getByText(blocked.path).closest("label")!.querySelector("input")!;
  expect(input.disabled).toBe(true);
  expect(input.checked).toBe(false);
  expect(screen.getByText(t().reviewUnknown,{exact:false})).toBeTruthy();
  fireEvent.click(screen.getByText(safe.path));
  fireEvent.click(screen.getByRole("button",{name:new RegExp(t().cleanup)}));
  await waitFor(()=>expect(requestConfirmEx).toHaveBeenCalledOnce());
  const opts=vi.mocked(requestConfirmEx).mock.calls[0]![0];
  expect(opts.title).toBe(t().cacheOnlyTitle);
  expect(opts.message).toContain(t().cacheOnly);
  expect(opts.message).toContain("Editor\\CachedData");
  expect(opts.message).toContain(formatSize(512*1024));
  expect(opts.message).not.toContain("默认不创建备份");
  expect(opts.checkbox?.defaultChecked).toBe(false);
  expect(api.fullCleanup).not.toHaveBeenCalled();
});

const installerPanel = (scan: () => Promise<ScopedScanResult>) =>
  render(<ScopedScanPanel title={t().installerTitle} hint={t().installerHint} appName={t().installerTitle}
    scan={scan} cleanupSource="installer" onClose={vi.fn()} onError={vi.fn()} onLastReport={vi.fn()} />);

it.each([
  { lang: "zh", mount: panel, refreshFails: false },
  { lang: "en", mount: installerPanel, refreshFails: true },
] as const)("shows the cleanup outcome before and after the refresh ($lang)", async ({ lang, mount, refreshFails }) => {
  setLang(lang);
  const L = t();
  const item = toolCache("C:\\Fixture\\CachedData", "browser", 1024);
  let completeCleanup!: (value: FullCleanupReport) => void;
  const cleanupReply = new Promise<FullCleanupReport>(resolve => { completeCleanup = resolve; });
  let finishRefresh!: () => void;
  const refresh = new Promise<ScopedScanResult>((resolve, reject) => {
    finishRefresh = () => refreshFails ? reject(new Error("scan:busy")) : resolve(result([]));
  });
  const scan = vi.fn().mockResolvedValueOnce(result([item], { scope_revision: 17 }))
    .mockReturnValueOnce(refresh);
  vi.mocked(api.fullCleanup).mockReturnValueOnce(cleanupReply);
  mount(scan);
  fireEvent.click(await screen.findByText(item.path));
  fireEvent.click(screen.getByRole("button", { name: `${L.cleanup} (1)` }));
  await waitFor(() => expect(api.fullCleanup).toHaveBeenCalledOnce());
  expect.soft(screen.queryByText(L.regenCleaning, { selector: "strong" })).toBeTruthy();
  expect.soft(screen.getByRole("status").textContent).toBe(L.regenCleaning);
  expect.soft(screen.queryByText(L.analyzing)).toBeNull();
  expect(screen.getByRole("button", { name: L.scanStart })).toHaveProperty("disabled", true);
  const summary = L.cleanupOutcome(1, 0, 0, 0);
  expect(screen.queryByText(summary)).toBeNull();

  await act(async () => completeCleanup(report()));
  await waitFor(() => expect(scan).toHaveBeenCalledTimes(2));
  expect.soft(screen.queryByText(summary)).toBeTruthy();
  expect.soft(screen.queryByText(L.regenCleaning)).toBeNull();
  expect(screen.getByRole("button", { name: L.scanStart })).toHaveProperty("disabled", true);
  await act(async () => finishRefresh());
  expect(screen.getByText(summary)).toBeTruthy();
  expect(screen.getByRole("button", { name: L.scanStart })).toHaveProperty("disabled", false);
  expect(screen.queryByText(item.path)).toBeNull();
  expect(screen.getAllByText(refreshFails ? L.scanFailedIncomplete : L.scanEmptyNone).length).toBeGreaterThan(0);
  expect(api.fullCleanup).toHaveBeenCalledExactlyOnceWith(expect.anything(), [item],
    expect.objectContaining({ scope_revision: 17 }));
});

it("reports cleanup after closing the panel without starting another scan", async () => {
  const L = t();
  const item = toolCache("C:\\cache\\uv", "dev");
  const scan = vi.fn(async () => result([item]));
  const onLastReport = vi.fn();
  let finish!: (value: FullCleanupReport) => void;
  vi.mocked(api.fullCleanup).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  const view = render(<ScopedScanPanel title={L.toolcacheTitle} hint="" appName={L.toolcacheTitle}
    scan={scan} cleanupSource="toolcache" onClose={vi.fn()} onError={vi.fn()} onLastReport={onLastReport} />);
  fireEvent.click(await screen.findByText(item.path));
  fireEvent.click(screen.getByRole("button", { name: new RegExp(L.cleanup) }));
  await waitFor(() => expect(api.fullCleanup).toHaveBeenCalledOnce());
  view.unmount();
  const completed = report();
  await act(async () => { finish(completed); });
  expect(onLastReport).toHaveBeenCalledWith(completed);
  expect(scan).toHaveBeenCalledOnce();
});

it.each([
  { name: "tool cache whole dir", item: toolCache("C:\\Users\\u\\AppData\\Local\\uv\\cache", "dev", 4_608_000) },
  { name: "shared-root child", item: sharedChild("C:\\Users\\u\\AppData\\Local\\npm-cache\\_cacache", "dev") },
  { name: "updater cache dir", item: updaterDir("C:\\ProgramData\\Acme\\Downloads") },
  { name: "installer package file", item: installerFile("C:\\Users\\u\\Downloads\\Acme-3.2.msi", 84_000) },
] as const)("never falls back to the unavailable-reason copy for %s", async ({ item }) => {
  const L = t();
  panel(() => Promise.resolve(result([item])));
  await screen.findByText(item.path);
  const expected = backendText(item.reason, "scan");
  expect(expected).not.toBe(L.backendDetailUnavailable);
  expect(screen.getAllByText(expected, { exact: false }).length).toBeGreaterThan(0);
  expect(screen.queryByText(L.backendDetailUnavailable, { exact: false })).toBeNull();
  // The row's evidence code is localized too, so no raw English code leaks.
  for (const ev of item.evidence) {
    expect(L.scanEvidenceLabel(ev.code, ev.label)).not.toBe("");
  }
});

it("shows modification time as informational, including unknown, without selecting the file",async()=>{
  const a=installerFile("C:\\Downloads\\v1.zip");
  const b=installerFile("C:\\Downloads\\v2.zip");
  a.evidence.push({code:"file_modified",label:"",weight:0,detail:"1735776000"});
  installerPanel(async()=>result([a,b]));
  await screen.findByText(a.path);
  expect(screen.getByText(/修改时间.*2025/)).toBeTruthy();
  expect(screen.getByText(/修改时间.*未知/)).toBeTruthy();
  expect(screen.getAllByRole<HTMLInputElement>("checkbox").every(el=>!el.checked)).toBe(true);
});

it("keeps manual downloads out of bulk selection and lists only confirmed choices", async () => {
  const {requestConfirmEx} = await import("../lib/confirm");
  const one = installerFile("C:\\Downloads\\setup1.zip", 1200);
  const two = installerFile("C:\\Downloads\\setup2.zip", 3400);
  installerPanel(async () => result([one, two]));
  const boxes = await screen.findAllByRole<HTMLInputElement>("checkbox");
  expect(boxes.every(box => !box.checked)).toBe(true);
  fireEvent.click(screen.getByRole("button", {name:t().cleanupLowRisk}));
  expect(boxes.every(box => !box.checked)).toBe(true);
  fireEvent.click(boxes[0]!);
  fireEvent.click(boxes[1]!);
  vi.mocked(requestConfirmEx).mockResolvedValueOnce({ok:false, checked:false});
  fireEvent.click(screen.getByRole("button", {name:new RegExp(t().cleanup)}));
  const opts = vi.mocked(requestConfirmEx).mock.calls.at(-1)![0];
  expect(JSON.stringify(opts)).toContain(JSON.stringify(one.path));
  expect(JSON.stringify(opts)).toContain(JSON.stringify(two.path));
  expect(api.fullCleanup).not.toHaveBeenCalled();
});

it("starts empty and bulk selects only confirmed, non-shared, non-user-library rows", async () => {
  const L = t();
  const items = [
    toolCache("C:\\cache\\uv", "dev", 4_608_000),
    sharedChild("C:\\cache\\npm-child", "dev"),
    updaterDir("C:\\ProgramData\\Acme\\Downloads"),
    installerFile("C:\\Users\\u\\Downloads\\Acme-3.2.msi", 84_000),
  ];
  panel(() => Promise.resolve(result(items)));
  await screen.findByText("C:\\cache\\uv");
  expect(screen.getAllByRole<HTMLInputElement>("checkbox").every(box=>!box.checked)).toBe(true);
  fireEvent.click(screen.getByRole("button",{name:L.cleanupLowRisk}));
  expect(screen.getByRole("button", { name: new RegExp(L.cleanup) }).textContent).toContain("1");
  const boxes = screen.getAllByRole<HTMLInputElement>("checkbox");
  expect(boxes.map(b => b.checked)).toEqual([true, false, false, false]);
  // The one unselected-but-listed category is named in the summary bar.
  expect(screen.getAllByText(L.suspected).length).toBeGreaterThan(0);
});

it("reports the freed space for the selection and counts what it could not measure", async () => {
  const L = t();
  panel(() => Promise.resolve(result([
    toolCache("C:\\cache\\uv", "dev", 2_097_152),
    toolCache("C:\\cache\\cargo", "dev", 1_048_576),
    sharedChild("C:\\cache\\npm-child", "dev", null),
  ])));
  await screen.findByText("C:\\cache\\uv");
  fireEvent.click(screen.getByRole("button",{name:L.cleanupLowRisk}));
  // the summary is announced from a live region that settles after the
  // selection stops changing.
  await waitFor(() =>
    expect(screen.getByRole("status").textContent).toContain(
      L.orphanSelectedMeta(2, formatSize(3_145_728)),
    ),
  );
  // An unmeasured row remains manual until chosen explicitly.
  expect(screen.getByRole("status").textContent).not.toContain(L.planUnknownSize(1));
  fireEvent.click(screen.getByText("C:\\cache\\npm-child"));
  await waitFor(() =>
    expect(screen.getByRole("status").textContent).toContain(L.planUnknownSize(1)),
  );
  expect(screen.getByRole("status").textContent).toContain(formatSize(3_145_728));
});

it("groups rows by bucket and puts the largest measured item first in each group", async () => {
  const browser = toolCache("C:\\cache\\browser", "browser", 5_242_880);
  const tinyDev = toolCache("C:\\cache\\dev-tiny", "dev", 4_096);
  const bigDev = toolCache("C:\\cache\\dev-big", "dev", 2_097_152);
  const unmeasuredDev = sharedChild("C:\\cache\\dev-unknown", "dev", null);
  const { container } = panel(() => Promise.resolve(result([tinyDev, browser, bigDev, unmeasuredDev])));
  await screen.findByText("C:\\cache\\dev-big");
  const rows = screen.getAllByRole("listitem").map(el => el.textContent ?? "");
  const at = (needle: string) => rows.findIndex(p => p.includes(needle));
  // Groups are contiguous and alphabetical, so every dev row is one block.
  const devBlock = rows.slice(at("dev-big"), at("dev-unknown") + 1);
  expect(devBlock.filter(r => r.includes("dev-tiny")).length).toBe(1);
  // Inside the dev group the multi-GB entry leads the KB-sized one.
  expect(at("dev-big")).toBeLessThan(at("dev-tiny"));
  // An unmeasured row sinks to the bottom of its group instead of reading as 0 KB.
  expect(at("dev-unknown")).toBeGreaterThan(at("dev-tiny"));
  // One header per bucket, labelled with the localized bucket name. Headers are
  // presentation, not list items, so they are not announced as rows.
  const devHeader = backendText("dev", "scan");
  const headers = [...container.querySelectorAll('[role="presentation"]')];
  expect(headers.filter(el => el.textContent?.includes(devHeader)).length).toBe(1);
  expect(at("browser")).toBeLessThan(at("dev-big"));
});

it("shows an estimating placeholder instead of an empty list while the scan runs", async () => {
  let finish!: (value: ScopedScanResult) => void;
  panel(() => new Promise<ScopedScanResult>(resolve => { finish = resolve; }));
  expect(screen.getByText(t().scanEstimatingItems)).toBeTruthy();
  // The "nothing found" copy must not appear before the scan has answered.
  expect(screen.queryByText(t().scanEmptyNone)).toBeNull();
  await waitFor(() => finish(result([])));
  expect(screen.getByText(t().scanEmptyNone)).toBeTruthy();
  expect(screen.queryByText(t().scanEstimatingItems)).toBeNull();
});

// the empty state only branched on `items === null`, so a failed or
// cancelled scan left the list saying "measuring item sizes" forever while the
// progress bar above said the scan did not complete.
it("replaces the estimating placeholder with an error when the scan fails", async () => {
  const L = t();
  panel(() => Promise.reject(new Error("scan backend exploded")));
  await waitFor(() => expect(screen.queryByText(L.scanEstimatingItems)).toBeNull());
  expect(screen.getAllByText(L.scanFailedIncomplete).length).toBeGreaterThan(0);
  expect(screen.queryByText(L.scanEmptyNone)).toBeNull();
});

it("says a scan was cancelled instead of leaving the estimating placeholder", async () => {
  const L = t();
  panel(() => Promise.reject(new Error("scan:cancelled")));
  await waitFor(() => expect(screen.queryByText(L.scanEstimatingItems)).toBeNull());
  expect(screen.getAllByText(L.scanCancelledIncomplete).length).toBeGreaterThan(0);
});

// a cleanup IPC that never started used to leave the previous report and
// its still-clickable retry button on screen as if they described this attempt.
it("clears the previous report when a cleanup cannot even be submitted", async () => {
  const L = t();
  const items = [toolCache("C:\\cache\\uv", "dev", 2_097_152), toolCache("C:\\cache\\cargo","dev",1_048_576)];
  vi.mocked(api.fullCleanup).mockResolvedValueOnce(report({
    deleted: 1, failed: 1,
    item_details: [
      { path: "C:\\cache\\uv", kind: "dir", status: "deleted", message: "ok" },
      { path: "C:\\cache\\cargo", kind: "dir", status: "failed", message: "os error 32: being used by another process" },
    ],
  })).mockRejectedValueOnce(new Error("cache:rescan"));
  panel(() => Promise.resolve(result(items)));
  await screen.findByText("C:\\cache\\uv");
  fireEvent.click(screen.getByRole("button", { name: L.cleanupLowRisk }));
  fireEvent.click(screen.getByRole("button", { name: new RegExp(L.cleanup) }));
  await screen.findByText(L.cleanupResultTitle);
  expect(screen.getByRole("button", { name: new RegExp(L.retryFailedItems) })).toBeTruthy();

  fireEvent.click(screen.getByRole("button", { name: new RegExp(L.cleanup) }));
  await waitFor(() => expect(screen.queryByText(L.cleanupResultTitle)).toBeNull());
  expect(screen.queryByRole("button", { name: new RegExp(L.retryFailedItems) })).toBeNull();
  expect(screen.getByText(L.specialtyCleanupRescan)).toBeTruthy();
  expect(screen.getByText("C:\\cache\\cargo")).toBeTruthy();
});

it("distinguishes 'nothing found' from 'could not read the roots'", async () => {
  const L = t();
  // the backend now sends stable codes, not raw English prose.
  const degraded = ["unreadable_root:C:\\Users\\u\\AppData\\Local\\npm-cache", "downloads_root_missing"];
  panel(() => Promise.resolve(result([], { degraded })));
  await screen.findByText(L.scanDegradedHint);
  // Limit the empty claim to the verified locations and name the unreadable roots.
  expect(screen.getByText(L.scopePartialEmpty)).toBeTruthy();
  expect(screen.queryByText(L.scanEmptyNone)).toBeNull();
  const readableRoot = "C:\\Users\\u\\AppData\\Local\\npm-cache";
  expect(screen.getByText(L.degradedUnreadableRoot(readableRoot))).toBeTruthy();
  expect(screen.getByText(L.degradedDownloadsRootMissing)).toBeTruthy();
  // Rows exist but a root was unreadable: no "nothing found" claim at all.
  cleanup();
  panel(() => Promise.resolve(result([toolCache("C:\\cache\\uv", "dev", 1_024)], { degraded })));
  await screen.findByText("C:\\cache\\uv");
  expect(screen.queryByText(L.scanEmptyNone)).toBeNull();
  expect(screen.getByText(L.scanDegradedHint)).toBeTruthy();
  // An unrecognized degraded string (older/newer backend) still surfaces raw.
  cleanup();
  panel(() => Promise.resolve(result([], { degraded: ["some-unknown-code"] })));
  await screen.findByText(L.scanDegradedHint);
  expect(screen.getByText("some-unknown-code")).toBeTruthy();
});

it("says how many rows the scan cap left out instead of implying the list is complete", async () => {
  const L = t();
  panel(() => Promise.resolve(result([toolCache("C:\\cache\\uv", "dev", 1_024)], { omitted: 137 })));
  await screen.findByText("C:\\cache\\uv");
  expect(screen.getByText(L.scanOmitted(137))).toBeTruthy();
  // A complete scan says nothing about omission.
  cleanup();
  panel(() => Promise.resolve(result([toolCache("C:\\cache\\uv", "dev", 1_024)])));
  await screen.findByText("C:\\cache\\uv");
  expect(screen.queryByText(L.scanOmitted(137))).toBeNull();
});

it("shows a capped size as a floor (≥ N), never as an exact number", async () => {
  // PERF-A: walks that stop on a bound report a verified lower bound; the
  // display must not dress it up as exact.
  panel(() => Promise.resolve(result([
    cappedToolCache("C:\\cache\\uv", 256),
    toolCache("C:\\cache\\cargo", "dev", 512),
  ])));
  await screen.findByText("C:\\cache\\uv");
  // The size rides on the same line as the localized reason, so match the
  // substring inside that row line.
  expect(screen.getByText(`· ≥ ${formatSize(256)}`, { exact: false })).toBeTruthy();
  expect(screen.getByText(`· ${formatSize(512)}`, { exact: false })).toBeTruthy();
});

it.each(["cancel","close","failure","remount"] as const)(
  "releases or retains the scoped cleanup claim at the right time (%s)",async mode=>{
    const {requestConfirmEx}=await import("../lib/confirm");
    const L=t();
    const path="C:\\Fixture\\One";
    const scan=vi.fn(async()=>result([toolCache(path,"dev",64)],{scope_revision:17}));
    const completed=vi.fn(), banner=vi.fn();
    const show=()=>render(<ScopedScanPanel title={L.toolcacheTitle} hint="" appName={L.toolcacheTitle}
      scan={scan} cleanupSource="toolcache" onClose={vi.fn()} onError={banner} onLastReport={completed}/>);
    let reply!:(ok:boolean)=>void;
    vi.mocked(requestConfirmEx).mockImplementationOnce(()=>new Promise(resolve=>{
      reply=ok=>resolve({ok,checked:false});
    }));
    const write=vi.mocked(api.fullCleanup);
    let finish!:()=>void;
    if(mode==="failure")write.mockRejectedValueOnce(new Error("inventory:rules"));
    if(mode==="remount")write.mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve(report());}));
    const view=show();
    fireEvent.click(await screen.findByText(path));
    const button=screen.getByRole("button",{name:L.cleanup+" (1)"});
    fireEvent.click(button);
    await waitFor(()=>expect(reply).toBeTypeOf("function"));
    expect(button).toHaveProperty("disabled",true);
    expect(screen.getByRole("button",{name:L.clearSelection})).toHaveProperty("disabled",true);
    fireEvent.click(button);
    expect(requestConfirmEx).toHaveBeenCalledOnce();
    if(mode==="close"){view.unmount();show();}
    await act(async()=>reply(mode!=="cancel"));
    if(mode==="remount"){
      await waitFor(()=>expect(finish).toBeTypeOf("function"));
      view.unmount();
      show();
      expect(scan).toHaveBeenCalledOnce();
      expect(screen.getByRole("button",{name:L.scanStart})).toHaveProperty("disabled",true);
      expect.soft(screen.queryByText(L.regenCleaning, { selector: "strong" })).toBeTruthy();
      await act(async()=>finish());
      expect(completed).toHaveBeenCalledOnce();
      expect(screen.queryByText(L.cleanupOutcome(1,0,0,0))).toBeTruthy();
    }
    if(mode==="close"||mode==="remount"||mode==="failure"){
      await screen.findByText(path);
      expect(scan).toHaveBeenCalledTimes(2);
    }else expect(button).toHaveProperty("disabled",false);
    if(mode==="failure"){
      expect(banner).toHaveBeenCalledOnce();
      expect(screen.getByRole("button",{name:L.cleanup+" (0)"})).toHaveProperty("disabled",true);
    }
    expect(write).toHaveBeenCalledTimes(Number(mode==="failure"||mode==="remount"));
    expect(screen.getByRole("button",{name:L.scanStart})).toHaveProperty("disabled",false);
  },
);

it.each(["installer","toolcache"] as const)(
  "binds a process continuation to one cleanup even when a new selection is ready (%s)",async source=>{
    const {requestConfirmEx}=await import("../lib/confirm");
    const L=t();
    const a="C:\\Fixture\\CacheA",b="C:\\Fixture\\CacheB";
    const items=[a,b].map(path=>source==="installer"?updaterDir(path,50):toolCache(path,"dev",50));
    const scan=vi.fn(async()=>result(items,{scope_revision:81}));
    const completed=vi.fn();
    const failed=(path:string,id:string)=>report({report_id:id,deleted:0,failed:1,item_details:[
      {path,kind:"dir",status:"failed",message:"os error 32"},
    ]});
    const first=failed(a,"initial");
    const retry=failed(a,"retry");
    // The third attempt now includes both entries, so account for both.
    const next=report({ report_id:"both",deleted:0,failed:2,
      item_details:[...failed(a,"both").item_details,...failed(b,"both").item_details] });
    let finish!:()=>void;
    vi.mocked(api.diagnoseLockedPath).mockResolvedValueOnce([{name:"Fixture",pid:900,confirmation:"active",path:a+"\\helper.exe"}]);
    vi.mocked(api.endLockingProcess).mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve();}));
    vi.mocked(requestConfirmEx).mockResolvedValueOnce({ok:true,checked:true});
    let release!:()=>void;
    const write=vi.mocked(api.fullCleanup).mockResolvedValueOnce(first).mockImplementationOnce((_app,picked)=>
      new Promise(resolve=>{release=()=>resolve(picked.length===1?retry:next);})).mockResolvedValueOnce(next);
    render(<ScopedScanPanel title={L.toolcacheTitle} hint="" appName={L.toolcacheTitle}
      scan={scan} cleanupSource={source} onClose={vi.fn()} onLastReport={completed} onError={vi.fn()}/>);
    fireEvent.click(await screen.findByText(a));
    fireEvent.click(screen.getByRole("button",{name:L.cleanup+" (1)"}));
    fireEvent.click(await screen.findByRole("button",{name:L.lockDiagnose}));
    fireEvent.click(screen.getByText(b));
    const clean=screen.getByRole("button",{name:L.cleanup+" (2)"});
    fireEvent.click(await screen.findByRole("button",{name:L.lockEndRetry}));
    await waitFor(()=>expect(finish).toBeTypeOf("function"));
    expect.soft(clean).toHaveProperty("disabled",true);
    expect.soft(screen.getByRole("button",{name:L.scanStart})).toHaveProperty("disabled",true);
    await act(async()=>fireEvent.click(clean));
    expect.soft(write).toHaveBeenCalledTimes(1);
    await act(async()=>finish());
    await waitFor(()=>expect(release).toBeTypeOf("function"));
    await act(async()=>release());
    const calls=()=>write.mock.calls.map(([,picked,options])=>[picked.map(it=>it.path),options.backup_enabled,options.scope_revision]);
    expect(calls()).toEqual([[[a],true,81],[[a],true,81]]);
    expect(completed.mock.calls).toEqual([[first],[retry]]);
    expect(api.endLockingProcess).toHaveBeenCalledExactlyOnceWith(900,a+"\\helper.exe",a,"active");
    expect(clean).toHaveProperty("disabled",false);
    fireEvent.click(clean);
    await waitFor(()=>expect(completed).toHaveBeenLastCalledWith(next));
    expect(calls()).toEqual([[[a],true,81],[[a],true,81],[[a,b],false,81]]);
    expect(screen.getByRole("button",{name:L.openLocation+": "+b})).toBeTruthy();
    expect(scan).toHaveBeenCalledOnce();
  },
);

it.each([true,false])("retires the previous lock result even when a retry returns identical details (id=%s)",async withId=>{
  const L=t();
  const path="C:\\cache\\cargo";
  const source=toolCache(path,"dev",64);
  const failure=(id:string)=>report({
    ...(withId?{report_id:id}:{}),
    deleted:0,failed:1,
    item_details:[{path,kind:"dir",status:"failed",message:"os error 32"}],
  });
  vi.mocked(api.fullCleanup).mockResolvedValueOnce(failure("first")).mockResolvedValueOnce(failure("second"));
  const process=(pid:number)=>({pid,name:"Worker",path:path+"\\worker.exe"});
  vi.mocked(api.diagnoseLockedPath).mockResolvedValueOnce([process(123)]).mockResolvedValueOnce([process(456)]);
  panel(async()=>result([source]));
  await screen.findByText(path);
  fireEvent.click(screen.getByRole("button",{name:L.cleanupLowRisk}));
  fireEvent.click(screen.getByRole("button",{name:new RegExp(L.cleanup)}));
  fireEvent.click(await screen.findByRole("button",{name:L.lockDiagnose}));
  await screen.findByText("Worker (123)");
  fireEvent.click(screen.getByRole("button",{name:L.retryFailedItems+" (1)"}));
  await waitFor(()=>expect(api.fullCleanup).toHaveBeenCalledTimes(2));
  await waitFor(()=>expect(screen.getByRole("button",{name:L.retryFailedItems+" (1)"})).toHaveProperty("disabled",false));
  expect.soft(screen.queryByText("Worker (123)")).toBeNull();
  fireEvent.click(screen.getByRole("button",{name:L.lockDiagnose}));
  await screen.findByText("Worker (456)");
  expect(api.diagnoseLockedPath).toHaveBeenCalledTimes(2);
  expect(api.endLockingProcess).not.toHaveBeenCalled();
});

it("keeps the per-item outcome on screen with a locate button and a retry", async () => {
  const L = t();
  const items = [toolCache("C:\\cache\\uv", "dev", 2_097_152), toolCache("C:\\cache\\cargo", "dev", 1_048_576)];
  vi.mocked(api.fullCleanup).mockResolvedValue(report({
    deleted: 1, failed: 1,
    item_details: [
      { path: "C:\\cache\\uv", kind: "dir", status: "deleted", message: "ok" },
      { path: "C:\\cache\\cargo", kind: "dir", status: "failed", message: "os error 32: being used by another process" },
    ],
  }));
  panel(() => Promise.resolve(result(items)));
  await screen.findByText("C:\\cache\\uv");
  fireEvent.click(screen.getByRole("button", { name: L.cleanupLowRisk }));
  fireEvent.click(screen.getByRole("button", { name: new RegExp(L.cleanup) }));

  // The toast is transient; the failing row, its reason and its actions stay.
  const details = await screen.findByText(L.cleanupResultTitle);
  expect(details).toBeTruthy();
  expect(screen.getAllByText("C:\\cache\\cargo").length).toBeGreaterThan(0);
  // The failing row's reason is localized, never the raw backend fallback.
  expect(screen.getByText(L.reportFileBusy)).toBeTruthy();
  const locate = screen.getByRole("button", { name: `${L.openLocation}: C:\\cache\\cargo` });
  fireEvent.click(locate);
  await waitFor(() => expect(api.openPath).toHaveBeenCalledWith("C:\\cache\\cargo"));

  // Retry re-submits exactly the failed path.
  const retry = screen.getByRole("button", { name: `${L.retryFailedItems} (1)` });
  fireEvent.click(retry);
  await waitFor(() => expect(api.fullCleanup).toHaveBeenCalledTimes(2));
  const second = vi.mocked(api.fullCleanup).mock.calls[1]!;
  expect(second[1].map(it => it.path)).toEqual(["C:\\cache\\cargo"]);
});

// the retry path used to push an unconditional success toast on the same
// channel as the error toast. `toast.push` cancels every earlier toast on a
// channel, so a retry that failed again had its error destroyed and replaced
// with "已重试 N 项".
it("does not replace a retry failure with a success toast", async () => {
  const L = t();
  const items = [toolCache("C:\\cache\\uv", "dev", 2_097_152), toolCache("C:\\cache\\cargo", "dev", 1_048_576)];
  vi.mocked(api.fullCleanup).mockResolvedValue(report({
    deleted: 1, failed: 1,
    item_details: [
      { path: "C:\\cache\\uv", kind: "dir", status: "deleted", message: "ok" },
      { path: "C:\\cache\\cargo", kind: "dir", status: "failed", message: "os error 32: being used by another process" },
    ],
  }));
  panel(() => Promise.resolve(result(items)));
  await screen.findByText("C:\\cache\\uv");
  fireEvent.click(screen.getByRole("button", { name: L.cleanupLowRisk }));
  fireEvent.click(screen.getByRole("button", { name: new RegExp(L.cleanup) }));
  await screen.findByText(L.cleanupResultTitle);

  // The retry fails the same way.
  vi.mocked(api.fullCleanup).mockResolvedValue(report({
    deleted: 0, failed: 1,
    item_details: [{ path: "C:\\cache\\cargo", kind: "dir", status: "failed", message: "os error 32: being used by another process" }],
  }));
  vi.mocked(toast.success).mockClear();
  vi.mocked(toast.error).mockClear();
  fireEvent.click(screen.getByRole("button", { name: `${L.retryFailedItems} (1)` }));
  await waitFor(() => expect(api.fullCleanup).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(toast.error).toHaveBeenCalled());
  expect(toast.success, "a failed retry must not be reported as a success").not.toHaveBeenCalled();
});

it("still reports a retry that deleted something", async () => {
  const L = t();
  const items = [toolCache("C:\\cache\\uv", "dev", 2_097_152), toolCache("C:\\cache\\cargo", "dev", 1_048_576)];
  vi.mocked(api.fullCleanup).mockResolvedValueOnce(report({
    deleted: 1, failed: 1,
    item_details: [
      { path: "C:\\cache\\uv", kind: "dir", status: "deleted", message: "ok" },
      { path: "C:\\cache\\cargo", kind: "dir", status: "failed", message: "os error 32: being used by another process" },
    ],
  })).mockResolvedValueOnce(report({
    deleted: 1, failed: 0,
    item_details: [{ path: "C:\\cache\\cargo", kind: "dir", status: "deleted", message: "ok" }],
  }));
  panel(() => Promise.resolve(result(items)));
  await screen.findByText("C:\\cache\\uv");
  fireEvent.click(screen.getByRole("button", { name: L.cleanupLowRisk }));
  fireEvent.click(screen.getByRole("button", { name: new RegExp(L.cleanup) }));
  await screen.findByText(L.cleanupResultTitle);
  vi.mocked(toast.success).mockClear();
  fireEvent.click(screen.getByRole("button", { name: `${L.retryFailedItems} (1)` }));
  await waitFor(() => expect(toast.success).toHaveBeenCalledWith(L.cleanupRetriedDone(1), expect.anything()));
});
it("states all four cleanup outcomes, not just deleted and failed", async () => {
  const L = t();
  vi.mocked(api.fullCleanup).mockResolvedValue(report({
    deleted: 17, failed: 3, skipped: 4, delayed: 2,
    item_details: [{ path: "C:\\cache\\uv", kind: "dir", status: "deleted", message: "ok" }],
  }));
  panel(() => Promise.resolve(result([toolCache("C:\\cache\\uv", "dev", 2_097_152)])));
  fireEvent.click(await screen.findByText("C:\\cache\\uv"));
  fireEvent.click(screen.getByRole("button", { name: new RegExp(L.cleanup) }));
  await waitFor(() => expect(toast.error).toHaveBeenCalled());
  expect(vi.mocked(toast.error).mock.calls[0]![0]).toBe(L.cleanupOutcome(17, 3, 4, 2));
  expect(screen.getByText(L.cleanupOutcome(17, 3, 4, 2))).toBeTruthy();
});

it("keeps the aborted cleanup reason and skips the automatic refresh", async () => {
  const L = t();
  const item = toolCache("C:\\Fixture\\Cache", "browser");
  const scan = vi.fn(async () => result([item]));
  vi.mocked(api.fullCleanup).mockResolvedValueOnce(report({ aborted: true, deleted: 0,
    errors: ["file example: named data streams cannot be backed up or restored"] }));
  panel(scan);
  fireEvent.click(await screen.findByText(item.path));
  fireEvent.click(screen.getByRole("button", { name: `${L.cleanup} (1)` }));
  expect(await screen.findByText(L.backendBackupNamedStreams)).toBeTruthy();
  expect(screen.queryByText(L.regenCleaning)).toBeNull();
  expect(scan).toHaveBeenCalledOnce();
});

it("names the suspected / shared-root category in the cleanup confirmation", async () => {
  const L = t();
  const { requestConfirmEx } = await import("../lib/confirm");
  panel(() => Promise.resolve(result([sharedChild("C:\\cache\\npm-child", "dev", 1_024)])));
  fireEvent.click(await screen.findByText("C:\\cache\\npm-child"));
  fireEvent.click(screen.getByRole("button", { name: new RegExp(L.cleanup) }));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalled());
  const message = vi.mocked(requestConfirmEx).mock.calls[0]![0].message ?? "";
  // The item count appears exactly once — no double counting.
  const countMatches = message.match(new RegExp(L.cleanupConfirmOptionalBackup(1, false).replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "g")) ?? [];
  expect(countMatches.length).toBe(1);
  expect(message).toContain(L.riskBitSuspected);
  expect(message).not.toContain(`${L.riskTierPrefix(L.riskTierLow)} ${1}`);
});

// the updater rows sit under a panel that says "not app leftovers", yet
// their reason line claimed "possible leftover of the software".
it("does not call an updater cache a suspected app leftover", async () => {
  const L = t();
  installerPanel(() => Promise.resolve(result([updaterDir("C:\\ProgramData\\Acme\\Downloads", 1_024)])));
  await screen.findByText("C:\\ProgramData\\Acme\\Downloads");
  expect(screen.getByText(L.reasonUpdaterCache, { exact: false })).toBeTruthy();
  expect(screen.queryByText(L.reasonSuspect, { exact: false })).toBeNull();
});

// "linked to this app's install/config" names an app the panel invented.
it("describes a confirmed tool cache by its bucket, not as app-linked", async () => {
  const L = t();
  panel(() => Promise.resolve(result([toolCache("C:\\Users\\u\\AppData\\Local\\uv\\cache", "dev", 1_024)])));
  await screen.findByText("C:\\Users\\u\\AppData\\Local\\uv\\cache");
  // The group header carries the same bucket label, so the row's reason line is
  // one of (at least) two occurrences.
  expect(screen.getAllByText(L.toolcacheDomainDev, { exact: false }).length).toBeGreaterThan(0);
  expect(screen.queryByText(L.reasonBelongs, { exact: false })).toBeNull();
});

// both installer groups used to carry the panel title as their header.
it("gives the two installer groups distinguishable headers", async () => {
  const L = t();
  const { container } = installerPanel(() => Promise.resolve(result([
    updaterDir("C:\\ProgramData\\Acme\\Downloads", 1_024),
    installerFile("C:\\Users\\u\\Downloads\\Acme.msi", 2_048),
  ])));
  await screen.findByText("C:\\ProgramData\\Acme\\Downloads");
  const headers = [...container.querySelectorAll('[role="presentation"]')].map(el => el.textContent ?? "");
  expect(headers.some(h => h.includes(L.scanEvidenceLabel("updater_cache", "")))).toBe(true);
  expect(headers.some(h => h.includes(L.scanEvidenceLabel("installer_package", "")))).toBe(true);
});

// "select all" must not select the keep class (user library here).
it("select-all leaves keep-class rows unchecked", async () => {
  const L = t();
  const highRisk = { ...updaterDir("C:\\ProgramData\\Acme\\Downloads", 2_048), risk: "high" as const };
  panel(() => Promise.resolve(result([
    toolCache("C:\\cache\\uv", "dev", 1_024),
    highRisk,
  ])));
  await screen.findByText("C:\\ProgramData\\Acme\\Downloads");
  fireEvent.click(screen.getByRole("button", { name: L.cleanupLowRisk }));
  expect(screen.getByRole("button", { name: new RegExp(L.cleanup) }).textContent).toContain("1");
});

// "biggest first" also holds between groups.
it("orders bucket groups by their largest item", async () => {
  const tinyA = toolCache("C:\\cache\\a-tiny", "browser", 1_024);
  const hugeB = toolCache("C:\\cache\\b-huge", "dev", 4_194_304);
  const { container } = panel(() => Promise.resolve(result([tinyA, hugeB])));
  await screen.findByText("C:\\cache\\b-huge");
  const headers = [...container.querySelectorAll('[role="presentation"]')].map(el => el.textContent ?? "");
  expect(headers[0]).toContain(backendText("dev", "scan"));
});

// the toast expires; the finding stays in the header.
it("keeps the last scan count after the toast is gone", async () => {
  const L = t();
  panel(() => Promise.resolve(result([toolCache("C:\\cache\\uv", "dev", 1_024)])));
  await screen.findByText("C:\\cache\\uv");
  expect(screen.getByText(`${L.orphanJustScanned} · 1`)).toBeTruthy();
});

// a degraded scan must not announce a complete result.
it("does not claim a complete scan when a root was unreadable", async () => {
  const L = t();
  panel(() => Promise.resolve(result([], { degraded: ["downloads_root_missing"] })));
  await waitFor(() => expect(toast.info).toHaveBeenCalledWith(
    L.scanCompleteIncomplete(0),
    expect.anything(),
  ));
});

it.each([panel, installerPanel])("keeps refusal counts independent of limits and clears both on rescan", async mount => {
  const L = t();
  const scan = vi.fn()
    .mockResolvedValueOnce(result([], { unverified: 3 }))
    .mockResolvedValueOnce(result([], { unverified: 1, omitted: 7 }))
    .mockResolvedValueOnce(result([]));
  const view = mount(scan);
  const root = view.container.querySelector(".scope-results")!;
  await waitFor(() => expect(root.getAttribute("data-scan-state")).toBe("partial"));
  expect(screen.getByText(L.scopeUnverified(3))).toBeTruthy();
  expect(screen.queryByText(L.scanOmitted(3))).toBeNull();
  expect(screen.queryByText(L.scanEmptyNone)).toBeNull();
  expect(screen.queryByRole("checkbox")).toBeNull();
  expect(toast.info).toHaveBeenCalledWith(expect.stringContaining(L.scopeUnverified(3)), expect.anything());
  const again = () => fireEvent.click(screen.getByRole("button", { name: L.scanStart }));
  again();
  await screen.findByText(L.scanOmitted(7));
  expect(screen.getByText(L.scopeUnverified(1))).toBeTruthy();
  again();
  await waitFor(() => expect(root.getAttribute("data-scan-state")).toBe("complete"));
  expect(screen.queryByText(L.scopeUnverified(1))).toBeNull();
  expect(screen.queryByText(L.scanOmitted(7))).toBeNull();
  expect(api.fullCleanup).not.toHaveBeenCalled();
});

it.each([true,false])("localizes clipboard completion after a language change (%s)",async saved=>{

  const previous=Object.getOwnPropertyDescriptor(navigator,"clipboard");
  let finish!:()=>void;
  const writeText=vi.fn(()=>new Promise<void>((resolve,reject)=>{finish=()=>saved?resolve():reject(new Error("clipboard"));}));
  Object.defineProperty(navigator,"clipboard",{configurable:true,value:{writeText}});
  const path="D:\\Fixture\\tool.exe";
  try {
    setLang("zh");
    panel(async()=>result([toolCache(path,"browser")]));
    fireEvent.click(await screen.findByText(t().copyPath));
    setLang("en");
    finish();
    await waitFor(()=>expect(saved?toast.success:toast.error).toHaveBeenCalledWith(saved?t().pathCopied:t().pathCopyFailed));
    expect(writeText).toHaveBeenCalledExactlyOnceWith(path);
  } finally {
    if(previous)Object.defineProperty(navigator,"clipboard",previous);
    else Reflect.deleteProperty(navigator,"clipboard");
    setLang("zh");
  }
});

it.each(["toolcache", "installer"] as const)("shows a read-only receipt on remount for %s", async source => {
  const L = t();
  const path = "C:\\Fixture\\review";
  const scan = vi.fn(async () => result([source === "installer" ? updaterDir(path) : toolCache(path, "dev")], { scope_revision: 91 }));
  const show = (tool: typeof source) => render(<ScopedScanPanel title="Test" hint="" appName="Example" scan={scan}
    cleanupSource={tool} onClose={vi.fn()} onLastReport={vi.fn()} onError={vi.fn()} />);
  let finish!: () => void;
  vi.mocked(api.fullCleanup).mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve(report({ deleted: 0, failed: 1, item_details: [
      { path, kind: "dir", status: "failed", message: "os error 32" },
    ] }));
  }));
  const view = show(source);
  fireEvent.click(await screen.findByText(path));
  fireEvent.click(screen.getByRole("button", { name: L.cleanup + " (1)" }));
  await waitFor(() => expect(api.fullCleanup).toHaveBeenCalledOnce());
  view.unmount();
  const other = show(source === "toolcache" ? "installer" : "toolcache");
  await screen.findByText(path);
  expect(screen.queryByText(L.regenCleaning)).toBeNull();
  other.unmount();
  show(source);
  await act(async () => finish());
  await screen.findByText(L.cleanupOutcome(0, 1, 0, 0));
  expect(screen.queryByRole("button", { name: new RegExp(L.retryFailedItems) })).toBeNull();
  expect(api.fullCleanup).toHaveBeenCalledOnce();
});

it.each([["toolcache","main"],["installer","main"],["toolcache","retry"],["installer","retry"]] as const)("remaining targets %s %s",async(source,mode)=>{
 const L=t(), a="C:\\Fixture\\first",b="C:\\Fixture\\second";
 const item=source==="toolcache"?(path:string,n:number)=>toolCache(path,"dev",n):updaterDir;
 const scan=vi.fn(async()=>result([item(a,2097152),item(b,1048576)],{scope_revision:41}));
 const failed={path:b,kind:"dir",status:"failed",message:"os error 32"} as const;
 const write=vi.mocked(api.fullCleanup).mockResolvedValueOnce(report({failed:1,item_details:[{path:a,kind:"dir",status:"deleted",message:"ok"},failed]})).mockResolvedValueOnce(report({deleted:0,failed:1,item_details:[failed]}));
 render(<ScopedScanPanel title={L.toolcacheTitle} hint="" appName={L.toolcacheTitle} scan={scan} cleanupSource={source} onClose={vi.fn()} onLastReport={vi.fn()} onError={vi.fn()}/>);
 fireEvent.click(await screen.findByText(a));fireEvent.click(screen.getByText(b));
 fireEvent.click(screen.getByRole("button",{name:L.cleanup+" (2)"}));
 const retry=await screen.findByRole("button",{name:L.retryFailedItems+" (1)"});
 const current=screen.getByRole("button",{name:new RegExp("^"+L.cleanup+" \\(")});
 const selectedSummary=document.body.textContent;
 const checked=screen.getAllByRole<HTMLInputElement>("checkbox").filter(box=>box.checked).length;

 fireEvent.click(mode==="main"?current:retry);
 await waitFor(()=>expect(write).toHaveBeenCalledTimes(2));
 const targets=write.mock.calls.map(([,items])=>items.map(row=>row.path));

 expect(targets).toEqual([[a,b],[b]]);
 expect(checked).toBe(1);
 expect(selectedSummary).toContain(L.orphanSelectedMeta(1,formatSize(1048576)));
});

it.each(["missing","rejected","ambiguous"])("requires a fresh choice after a %s cleanup receipt", async mode => {
  const items=["a","b"].map(key=>toolCache("C:\\Lab\\"+key,"dev",400));
  const scan=vi.fn(async()=>result(items,{scope_revision:13}));
  if (mode === "rejected") vi.mocked(api.fullCleanup).mockRejectedValueOnce("cache:rescan");
  else vi.mocked(api.fullCleanup).mockResolvedValueOnce(report({deleted:1,failed:1,item_details:mode === "missing" ? [] : [
    {path:items[0]!.path,kind:"dir",status:"deleted",message:"ok"},
    {path:items[0]!.path,kind:"dir",status:"failed",message:"os error 32"},
  ]}));
  panel(scan);
  await screen.findByText(items[0]!.path);
  fireEvent.click(screen.getByRole("button",{name:t().cleanupLowRisk}));
  fireEvent.click(screen.getByRole("button",{name:t().cleanup+" (2)"}));
  await waitFor(()=>expect(scan).toHaveBeenCalledTimes(2));
  expect(screen.getByRole("button",{name:t().cleanup+" (0)"})).toHaveProperty("disabled",true);
  expect(api.fullCleanup).toHaveBeenCalledOnce();
});

it.each(["zh","en"] as const)("keeps a stable keyboard target after clearing or scanning (%s)",async lang=>{
  setLang(lang);
  const L=t();
  panel(async()=>result([toolCache("C:\\Fixture\\test","dev",22)]));
  fireEvent.click(await screen.findByRole("checkbox"));
  const clear=screen.getByRole("button",{name:L.clearSelection});
  clear.focus();
  fireEvent.click(clear);
  const scan=screen.getByRole("button",{name:L.scanStart});
  expect(document.activeElement).toBe(scan);
  fireEvent.click(scan);
  expect(document.activeElement?.textContent).toBe(L.toolcacheTitle);
  await screen.findByRole("checkbox");
  expect(document.activeElement?.textContent).toBe(L.toolcacheTitle);
});
