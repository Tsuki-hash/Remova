// @vitest-environment jsdom
// Render the real App and domain hooks, substituting page surfaces
// and native IO. Assert observable state and API calls across the App boundary.
// Page internals are covered by their own real-component suites:
// softwarePageIdentity (SoftwarePage), moreReleases + moreExportReport (MorePage),
// orphanSummary (OrphanPage), manageListPage (ManageListPage).
import { cleanupItemKey } from "../lib/cleanupPlan";
import { DISK_RADAR_SNAPSHOT_KEY, snapshotDiskRadar } from "../lib/diskRadarSnapshot";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { requestBackupSession, useBackupSessionRequest, clearBackupSessionRequest } from "../lib/backupSessionNavigation";
import type { ComponentProps } from "react";
import { useImperativeHandle } from "react";
import type { SoftwarePage } from "../components/SoftwarePage";
import type { MorePage } from "../components/MorePage";
import { MonitorPanel } from "../components/MonitorPanel";
import type { OrphanPage } from "../components/OrphanPage";
import type { ManageListPage } from "../components/ManageListPage";
import type { AppDetailPanel } from "../components/AppDetailPanel";
import type { CleanupReport, FullCleanupReport, InstalledApp, InstalledAppsSnapshot, OfficialUninstallResult, ScanResult } from "../types";

const native = vi.hoisted(() => ({
  suggestIgnoreRules:vi.fn(),applyIgnoreSuggestions:vi.fn(),
  ignoredPathFlags:vi.fn(), inspectCleanupRequest:vi.fn(), prepareBatch: vi.fn(), listApps: vi.fn(), analyze: vi.fn(), dryRun: vi.fn(), fullCleanup: vi.fn(), officialUninstall: vi.fn(),
  orphanScan: vi.fn(), beginCleanupOperation: vi.fn(), cancelCleanup: vi.fn(),
  openPath: vi.fn(), elevateRestart: vi.fn(), takePendingAnalyze: vi.fn(),
  ignorePublisher: vi.fn(), ignoreAppName: vi.fn(),
  beginInstallMonitor: vi.fn(), endInstallMonitor: vi.fn(),
  installMonitorStatus: vi.fn(), discardInstallMonitorRecovery: vi.fn(),
  verifyCleanupReport: vi.fn(), aiSummarizeReport: vi.fn(),
  checkLatestRelease: vi.fn(), requestConfirmEx: vi.fn(), requestConfirm: vi.fn(),
  listLocalDrives: vi.fn(), listTopDirSizes: vi.fn(), diskRadarVolumeId: vi.fn(),
  regenerableLayouts: vi.fn(), deleteRegenerableLayouts: vi.fn(),
  activeReportHistoryId: vi.fn(), rebootGateStatus: vi.fn(async () => "clear"), history: vi.fn(), backupSessions: vi.fn(), pendingMigrations: vi.fn(),
  showRealSoftwarePage: false,
  showRealDetail: false,
  scanAppCaches: vi.fn(),
  setTrayLanguage: vi.fn(async (_lang: string) => {}),
  showRealOrphanPage: false,
  returnToToolRoot: vi.fn(),
  drag: undefined as undefined | ((event: { payload: { type: string; paths: string[] } }) => void),
}));
const pages = vi.hoisted(() => ({
  software: undefined as ComponentProps<typeof SoftwarePage> | undefined,
  more: undefined as ComponentProps<typeof MorePage> | undefined,
  orphan: undefined as ComponentProps<typeof OrphanPage> | undefined,
  manage: undefined as ComponentProps<typeof ManageListPage> | undefined,
  detail: undefined as ComponentProps<typeof AppDetailPanel> | undefined,
}));

vi.mock("../lib/vendorReview", async (original) => ({
  ...await original<typeof import("../lib/vendorReview")>(), confirmVendor: async () => "reviewed",
}));
vi.mock("../lib/api", () => ({ api: {
  ...native,
  pendingUninstallReviews: vi.fn(async () => []),
  checkPendingUninstallReview: vi.fn(), matchPendingInstall: vi.fn(),
  beginWindowInspection: vi.fn(async () => "session"),
  closeWindowInspection: vi.fn(async () => {}),
  listWindows: vi.fn(async () => ({ items: [{id:"candidate",label:"DemoHelper.exe",title:null,denied:false}], omitted:0 })),
  windowIcon: vi.fn(async () => null),
  inspectWindow: vi.fn(async () => ({
    candidate_id:"candidate", image_path:"C:\\Apps\\Demo\\DemoHelper.exe", app_key:appKey(demo),
    coverage:{status:"complete",roots_scanned:4,failed_roots:[]},state:"matched",hidden_conflict:false,unresolved:false,
    installs:[{name:demo.name,location:demo.install_location,version:demo.version,source:demo.source,
      publisher:demo.publisher,registration:"demo",relation:"matches"}],
  })),
  windowStartupEntries: vi.fn(async()=>({entries:[],missing:0,invalid:0,denied:0,limited:false,legacy:0})),
  compareInventory: vi.fn(async()=>({id:"preview",state:"first",path:"inventory.json",previous:null,
    captured_at:1,coverage:{status:"complete",roots_scanned:4,failed_roots:[]},items:[],changes:[]})),
  closeInventory: vi.fn(async()=>{}),
  matchPrevious: vi.fn(),
  closeLeftoverLocator: vi.fn(async()=>{}),
  auditProfileRoot: vi.fn(async () => "C:\\Users\\Fixture"),
  closeAppCache: vi.fn(async () => {}),
  reviewBeforeUninstall: vi.fn(async () => ({ id: "reviewed", reasons: [], locations: [], siblings: [] })),
  beginAssociationScan: vi.fn(async () => 1),
  cancelAssociationScan: vi.fn(async () => {}),
  associationScanProgress: vi.fn(async () => null),
  inspectFolderReferences: vi.fn(async () => ({ references: [], incomplete: [], omitted: 0 })),
  isElevated: vi.fn().mockResolvedValue(false),
  getAiConfig: vi.fn().mockResolvedValue({ enabled: false }),
  loadIgnore: vi.fn().mockResolvedValue({ publishers: [], names: [] }),
  diskUsage: vi.fn().mockResolvedValue({ free_gb: 10, total_gb: 100, drive: "C:" }),
} }));
vi.mock("../lib/updateCheck", () => ({
  RELEASES_URL: "https://example.com/releases",
  checkLatestRelease: native.checkLatestRelease,
}));
vi.mock("../lib/confirm", async (importOriginal) => ({
  ...await importOriginal<typeof import("../lib/confirm")>(),
  requestConfirmEx: native.requestConfirmEx, requestConfirm: native.requestConfirm,
}));
vi.mock("../lib/exportHtmlReport", () => ({ exportHtmlReport: vi.fn() }));
const pendingAnalysisEvent = vi.hoisted(() => ({
  listener: undefined as undefined | (() => void),
}));
vi.mock("@tauri-apps/api/event", async (importOriginal) => ({
  ...await importOriginal<typeof import("@tauri-apps/api/event")>(),
  listen: async (event: string, handler: () => void) => {
    if (event === "pending-analyze") pendingAnalysisEvent.listener = handler;
    return () => { if (event === "pending-analyze") pendingAnalysisEvent.listener = undefined; };
  },
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => { throw new Error("test has no native window"); },
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async (cb: typeof native.drag) => { native.drag = cb; return vi.fn(); },
  }),
}));
vi.mock("../components/WindowControls", () => ({ WindowControls: () => null }));
vi.mock("../components/ui/ConfirmHost", () => ({ ConfirmHost: () => null }));
vi.mock("../components/SoftwarePage", async (importOriginal) => {
  const { SoftwarePage: RealSoftwarePage } = await importOriginal<typeof import("../components/SoftwarePage")>();
  return {
    SoftwarePage: (props: ComponentProps<typeof SoftwarePage>) => {
      pages.software = props;
      return <section data-testid="software">
        {native.showRealSoftwarePage ? <RealSoftwarePage {...props} /> : props.detailPanel}
      </section>;
    },
  };
});
vi.mock("../components/MorePage", () => ({
  MorePage: (props: ComponentProps<typeof MorePage>) => {
    useImperativeHandle(props.ref, () => ({ returnToRoot: native.returnToToolRoot }));
    pages.more = props;
    return <section data-testid="more" />;
  },
}));
vi.mock("../components/ManageListPage", () => ({
  ManageListPage: (props: ComponentProps<typeof ManageListPage>) => {
    pages.manage = props;
    return <section data-testid={props.tab} />;
  },
}));
vi.mock("../components/OrphanPage", async (importOriginal) => {
  const { OrphanPage: RealOrphanPage } = await importOriginal<typeof import("../components/OrphanPage")>();
  return {
    OrphanPage: (props: ComponentProps<typeof OrphanPage>) => {
      pages.orphan = props;
      return <section data-testid="orphans">{native.showRealOrphanPage && <RealOrphanPage {...props} />}</section>;
    },
  };
});
vi.mock("../components/AppDetailPanel", async (load) => {
  const { AppDetailPanel: Detail } = await load<typeof import("../components/AppDetailPanel")>();
  return {
    AppDetailPanel: (props: ComponentProps<typeof AppDetailPanel>) => {
      pages.detail = props;
      return native.showRealDetail ? <Detail {...props} /> : <aside data-testid="detail" />;
    },
  };
});

import App from "../App";
import * as i18n from "../i18n";
import { exportHtmlReport } from "../lib/exportHtmlReport";
import { appKey } from "../lib/appKey";
import { getConfirm, settleConfirm } from "../lib/confirm";
import { appForPath } from "../hooks/useAppNavAssist";
import { toast } from "../lib/toast";
import { saveRescanAfterUninstall } from "../lib/rescanPref";
import { saveLaunchPage } from "../lib/theme";
import { reviewSessionFor, reviewVerdictFor } from "../lib/rescanRounds";

const demo: InstalledApp = {
  name: "Demo", version: "1", publisher: "Acme", install_location: "C:\\Apps\\Demo",
  uninstall_string: "un.exe", quiet_uninstall_string: "", source: "HKLM64",
  registry_key: "demo", estimated_size_kb: 100, install_date: "", display_icon: "",
};
const modelSetup = { enabled:true, ready:true, provider:"ollama", model:"sample", base_url:"http://localhost:11434/v1",
  allow_cloud_paths:false, has_api_key:false };
const other: InstalledApp = { ...demo, name: "Other", registry_key: "other" };
function inventory(...apps: InstalledApp[]): InstalledAppsSnapshot {
  return { apps, completeness: { status: "complete", roots_scanned: 4, failed_roots: [] } };
}
const scan: ScanResult = {
  app_name: demo.name, app_key: appKey(demo),
  items: [{ path: "C:\\Apps\\Demo\\cache", kind: "dir", score: 90,
    confidence: "confirmed", risk: "low", reason: "install", evidence: [] }],
};
const report: FullCleanupReport = {
  app_name: demo.name, app_key: appKey(demo), dry_run: false, backup_dir: "", uninstall_ok: true, uninstall_review: 42,
  uninstall_message: "", deleted: 1, failed: 0, skipped: 0, delayed: 0,
  aborted: false, restore_point_ok: false, restore_point_msg: "", errors: [], item_details: [],
};
const dryReport: CleanupReport = {
  app_name: demo.name, dry_run: true, uninstall_command: [], uninstall_message: "",
  deleted_planned: 1, skipped: 0, errors: [], item_details: [],
};
const software = () => pages.software!;
const detail = () => pages.detail!;
const more = () => pages.more!;

async function mount() {
  const view = render(<App />);
  await screen.findByTestId("software", undefined, { timeout: 3000 });
  await waitFor(() => expect(software().loading).toBe(false));
  return view;
}
async function nav(id: "startup" | "services" | "tasks" | "orphans" | "more" | "software") {
  const labels = { startup: i18n.t().navStartup, services: i18n.t().navServices,
    tasks: i18n.t().navTasks, orphans: i18n.t().navOrphans,
    more: i18n.t().navMore, software: i18n.t().navSoftware };
  if (id === "orphans") {
    fireEvent.click(screen.getByRole("button", { name: i18n.t().navHome }));
    fireEvent.click(screen.getByRole("button", { name: i18n.t().homeLooseEnds }));
  } else if (id === "startup") {
    fireEvent.click(screen.getByRole("button", { name: i18n.t().navBoot }));
  } else {
    const root = id === "software" || id === "more" ? within(screen.getByRole("navigation")) : screen;
    fireEvent.click(root.getByRole("button", { name: labels[id] }));
  }
  await screen.findByTestId(id);
}
async function analyzeDemo() {
  act(() => software().listAnalyze(demo));
  await waitFor(() => expect(software().scan).toEqual(scan));
}

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  // The first-run safety card has its own tests; keep the integration suite
  // focused on the features it asserts.
  localStorage.setItem("remova_onboarded_v1", "seen");
  saveLaunchPage("software");
  native.history.mockResolvedValue([]);
  native.backupSessions.mockResolvedValue([]);
  native.pendingMigrations.mockResolvedValue({ entries: [], incomplete: false });
  native.listLocalDrives.mockResolvedValue([]);
  i18n.setLang("zh");
  for (const key of Object.keys(pages) as (keyof typeof pages)[]) pages[key] = undefined;
  native.drag = undefined;
  native.showRealSoftwarePage = false;
  native.showRealDetail = false;
  native.showRealOrphanPage = false;
  native.listApps.mockResolvedValue(inventory(demo, other));
  native.analyze.mockResolvedValue(scan);
  native.suggestIgnoreRules.mockReset().mockResolvedValue([]);
  native.applyIgnoreSuggestions.mockReset();
  native.dryRun.mockResolvedValue(dryReport);
  native.fullCleanup.mockResolvedValue(report);
  native.prepareBatch.mockImplementation(async (targets: unknown[]) => ({states: targets.map(() => "ready"), stamps: targets.map(() => "133900000000000001"), account:"current", rules:"unchanged"}));
  native.beginCleanupOperation.mockResolvedValue(51);
  native.cancelCleanup.mockResolvedValue(true);
  native.installMonitorStatus.mockResolvedValue("idle");
  native.discardInstallMonitorRecovery.mockResolvedValue(undefined);
  native.officialUninstall.mockResolvedValue({ ok: true, had_command: true, message: "finished", uninstall_review: 42 });
  native.openPath.mockResolvedValue(undefined);
  native.elevateRestart.mockResolvedValue(undefined);
  native.takePendingAnalyze.mockResolvedValue(null);
  native.checkLatestRelease.mockResolvedValue({ ok: false, reason: "offline" });
  native.requestConfirmEx.mockResolvedValue({ ok: false, checked: false });
  native.requestConfirm.mockResolvedValue(false);
  native.ignorePublisher.mockResolvedValue({ publishers: [demo.publisher] });
  native.ignoreAppName.mockResolvedValue({ names: [demo.name] });
  native.beginInstallMonitor.mockResolvedValue(undefined);
  native.endInstallMonitor.mockResolvedValue({
    diff: { added_files: [scan.items[0]!.path], added_reg_values: [] }, items: scan.items,
  });
  native.verifyCleanupReport.mockResolvedValue([]);
  native.aiSummarizeReport.mockResolvedValue(null);
});
afterEach(() => { cleanup(); toast.clear(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

it("keeps home first and sends a home search to the full inventory without authorizing an action", async () => {
  localStorage.removeItem("remova_launch_page");
  await mount();
  const L = i18n.t();
  const sidebar = within(screen.getByRole("navigation", { name: L.navRegion }));
  const buttons = sidebar.getAllByRole("button");
  expect(buttons[0]?.textContent).toBe(L.navHome);
  expect(sidebar.getByRole("button", { name: L.navSoftware }).getAttribute("aria-current")).toBe("page");
  act(() => software().onCategory("recent"));
  fireEvent.click(buttons[0]!);
  const input = screen.getByRole("searchbox", { name: L.search });
  fireEvent.change(input, { target: { value: demo.publisher } });
  fireEvent.submit(input.closest("form")!);
  await screen.findByTestId("software");
  await waitFor(() => expect(software().filtered).toContainEqual(demo));
  expect(software().q).toBe(demo.publisher);
  expect(software().category).toBe("all");
  expect(native.officialUninstall).not.toHaveBeenCalled();
  expect(native.fullCleanup).not.toHaveBeenCalled();
});

it.each(["history", "restore", "selection"] as const)("retires a settled read failure when leaving %s", async source => {
  const {useAppCoreState} = await import("../hooks/useAppCoreState");
  const {useMoreHistory} = await import("../hooks/useMoreHistory");
  const {useMoreRestore} = await import("../hooks/useMoreRestore");
  const {result} = renderHook(() => {
    const core = useAppCoreState();
    return {core, hist: useMoreHistory(core.setError), rest: useMoreRestore(core.setError)};
  });
  if (source === "history") {
    native.history.mockRejectedValueOnce(new Error("history failed"));
    await act(async () => { await result.current.hist.loadHistory(); });
    expect(result.current.core.error).toBeTruthy();
    act(() => result.current.hist.closeHistory());
    await act(async () => { await result.current.rest.loadRestore(undefined, "records"); });
    expect(result.current.rest.restoreLoadError).toBeNull();
  } else if (source === "restore") {
    native.backupSessions.mockRejectedValueOnce(new Error("restore failed"));
    act(() => result.current.rest.setPreviewVisible(true));
    await act(async () => { await result.current.rest.loadRestore(undefined, "records", true); });
    expect(result.current.core.error).toBeTruthy();
    act(() => result.current.rest.setPreviewVisible(false));
  } else {
    native.backupSessions.mockResolvedValueOnce([{name:"valid",sealed:true,status:"pending_verification"}]);
    await act(async () => { await result.current.rest.loadRestore("missing", "records", true); });
    expect(result.current.core.error).toBeTruthy();
    act(() => result.current.rest.setRestorePick("valid"));
    expect(result.current.rest.restorePick).toBe("valid");
    expect(result.current.rest.restoreLoadError).toBeNull();
  }
  expect(result.current.core.error).toBeNull();
});

it.each(["preflight","analyze","cleanup","temporary","analysis-expired","cleanup-expired"])("checks terminal batch states (%s)",async reason=>{
  native.listApps.mockResolvedValue(inventory(demo));
  native.requestConfirmEx.mockResolvedValue({ok:true,checked:false});
  native.fullCleanup.mockResolvedValueOnce({...report,uninstall_ok:true,uninstall_review:42,failed:1,deleted:1});
  await mount();
  act(()=>software().toggleMulti(appKey(demo)));
  await act(async()=>software().batchCleanup());
  await waitFor(()=>expect(software().batching).toBe(false));
  expect(software().batchResults[0]?.uninstallReview).toBe(42);
  const message=reason.endsWith("-expired")?"uninstall review expired":"uninstall review found an installed application";
  if(reason==="analyze"||reason==="analysis-expired") native.analyze.mockRejectedValueOnce(new Error(message));
  if(reason.startsWith("cleanup")) native.fullCleanup.mockResolvedValueOnce({...report,uninstall_ok:false,uninstall_review:undefined,deleted:0,aborted:true,uninstall_message:message});
  if(reason==="preflight"||reason==="temporary") native.prepareBatch.mockResolvedValueOnce({account:"current",rules:"unchanged",states:[reason==="temporary"?"unverified":"expired"],stamps:[null]});
  await act(async()=>software().retryFailedBatch());
  await waitFor(()=>expect(software().batching).toBe(false));
  const {eligible}=await import("../lib/batchSession");
  const row=software().batchResults[0]!;
  const reviews=native.prepareBatch.mock.calls.length;
  if(reason!=="temporary")native.prepareBatch.mockResolvedValue({account:"current",rules:"unchanged",states:["expired"],stamps:[null]});
  if(reason!=="temporary")await act(async()=>software().retryFailedBatch());
  expect(native.fullCleanup).toHaveBeenCalledTimes(reason.startsWith("cleanup")?2:1);
  expect(eligible(row,"retry")).toBe(reason==="temporary");
  expect(row.uninstallReview).toBe(reason==="temporary"?42:undefined);
  expect(native.prepareBatch).toHaveBeenCalledTimes(reviews);
  if(reason==="temporary") expect(row.detail).toBe(i18n.t().uninstallReviewUnverified);
});

it.each(["unverified","expired","ignored","publisher"] as const)("checks summary visibility (%s)",async mode=>{
  const state=mode==="publisher"?"ignored":mode;
  const blocker={...demo,name:"Third",registry_key:"third",install_location:"D:\\Third"};
  const a={...demo,install_location:mode==="publisher"?demo.install_location:"%APPS%\\Demo"};
  const b={...other,publisher:"Fixture",install_location:"D:\\Other",uninstall_string:"other.exe"};
  native.listApps.mockResolvedValue(inventory(a,b,blocker));
  native.analyze.mockImplementation(async (app:InstalledApp)=>({...scan,app_key:appKey(app),app_name:app.name,items:[{...scan.items[0]!,path:app.name===demo.name?"D:\\Cache\\private-marker":app.install_location+"\\Cache"}]}));
  native.requestConfirmEx.mockImplementation(async (options:{toggle?:{onChange:(stop:boolean)=>void}})=>{options.toggle?.onChange(false);return {ok:true,checked:false};});
  native.fullCleanup.mockImplementation(async(app:InstalledApp,_items,options)=>({...report,app_key:appKey(app),app_name:app.name,
    uninstall_ok:!options.skip_official_uninstall,uninstall_review:app.name===demo.name?42:43,failed:options.skip_official_uninstall?0:1,deleted:1,item_details:app.name===demo.name?[{kind:"file",path:"D:\\Cache\\private-marker",message:"retained",status:"failed"}]:[]}));
  let excluded=false;
  native.prepareBatch.mockReset().mockImplementation(async (targets:{app:InstalledApp}[])=>({states:targets.map(({app})=>app.name===demo.name && excluded?state:"ready"),
    stamps:targets.map(()=> "133900000000000001"),account:"current",rules:"unchanged"}));
  await mount();
  act(()=>{software().toggleMulti(appKey(a));software().toggleMulti(appKey(b));});
  await act(async()=>software().batchCleanup());
  await waitFor(()=>expect(software().batching).toBe(false));
  expect(native.fullCleanup).toHaveBeenCalledTimes(2);
  native.ignoredPathFlags.mockImplementation(async (list:string[])=>list.map(p=>state==="ignored"&&p===a.install_location));
  const rules=mode==="publisher"?{paths:[],names:[],publishers:[demo.publisher]}:{paths:["C:\\Apps\\Demo"],names:[],publishers:[]};
  native.listApps.mockResolvedValue(inventory(b));
  if (mode==="publisher"){
    let publish!:()=>void;
    native.ignorePublisher.mockImplementationOnce(()=>new Promise(ok=>{publish=()=>ok(rules);}));
    act(()=>software().listIgnorePublisher(blocker));
    native.requestConfirmEx.mockImplementationOnce(async()=>{publish();return {ok:true,checked:false};});
  }else await act(async()=>software().onIgnoreApplied([],[],rules.paths));
  excluded=true;
  await act(async()=>software().retryFailedBatch());
  await waitFor(()=>expect(software().batching).toBe(false));
  expect(native.fullCleanup).toHaveBeenCalledTimes(3);

  const {BatchSummaryPanel}=await import("../components/BatchPanels");
  const L=i18n.t();
  const view=render(<BatchSummaryPanel results={software().batchResults} rules={rules} onDismiss={vi.fn()} onRetryFailed={vi.fn()}/>);
  await waitFor(()=>expect(view.container.textContent).toContain(b.name));
  const headings=Array.from(view.container.querySelectorAll("summary")).filter(e=>e.textContent===L.rvRecord);
  for(const header of headings){
    const details=header.closest("details")!;
    await act(async()=>{details.open=true;fireEvent(details,new Event("toggle"));});
  }
  const text=view.container.textContent??"";
  expect(native.fullCleanup.mock.calls.map(c=>c[0].name)).toEqual([demo.name,b.name,b.name]);
  if (state==="ignored"){
    expect(text).not.toContain("private-marker");
    expect(headings).toHaveLength(1);
  }else {
    expect(text).toContain("private-marker");
    expect(text).toContain(state==="unverified"?L.uninstallReviewUnverified:L.uninstallReviewExpired);
  }
});

it.each([false,true])("checks pending panel requests on repeated navigation, first error %s",async fails=>{
  const {api}=await import("../lib/api");
  const {WhitelistPanel}=await import("../components/WhitelistPanel");
  let finish!:()=>void;
  const read=vi.mocked(api.loadIgnore).mockReset().mockImplementationOnce(()=>new Promise((resolve,reject)=>{finish=()=>fails?reject(new Error("unavailable")):resolve({publishers:[],names:[]});}))
    .mockResolvedValue({publishers:["Recovered"],names:[]});
  const show=()=>render(<WhitelistPanel onClose={()=>{}} onError={vi.fn()}/>);
  for(let i=0;i<3;i++)show().unmount();
  const last=show();
  expect(read).toHaveBeenCalledTimes(1);
  await act(async()=>finish());
  await last.findByText("Recovered");
  read.mockResolvedValue({names:[],publishers:[]});
  expect(read).toHaveBeenCalledTimes(2);
});

it.each(["start","scan"])("checks recovery of a failed orphan view %s",async mode=>{
  const {api}=await import("../lib/api");
  native.showRealOrphanPage=true;
  const item={...scan.items[0]!,path:"D:\\Synthetic\\Test"};
  if(mode==="start") vi.mocked(api.beginAssociationScan).mockRejectedValueOnce("scan:busy");
  native.orphanScan.mockReset().mockResolvedValue({items:[item],omitted:0,cleanup_allowed:true,scope_revision:90,
    completeness:{status:"complete",roots_scanned:1,failed_roots:[]}});
  if(mode==="scan") native.orphanScan.mockRejectedValueOnce(new Error("orphan read failed"));
  await mount();
  await nav("orphans");
  await waitFor(()=>expect(screen.getAllByRole("alert").length).toBeGreaterThan(0));
  const retry=screen.getByRole("button",{name:i18n.t().orphanScan});
  await act(async()=>fireEvent.click(retry));
  await screen.findByRole("checkbox",{name:item.path});
  expect(screen.queryByRole("alert")).toBeNull();
  await nav("software");
   expect(software().error).toBeNull();
  expect(native.fullCleanup).not.toHaveBeenCalled();
});
it("only retires the read error that the retry actually replaced",async()=>{
  const {useAppCoreState}=await import("../hooks/useAppCoreState");
  const {renderHook}=await import("@testing-library/react");
  const {result}=renderHook(()=>useAppCoreState());
  let release!:()=>void;
  act(()=>{release=result.current.setError("one");});
  act(()=>{result.current.setError("one");});
  act(()=>release());
  expect(result.current.error).toBe("one");
  act(()=>{release=result.current.setError("different request");});
  act(()=>release());
  expect(result.current.error).toBeNull();
});

it.each(["startup","changed","hidden","read-failed","other-error","queued"])("refreshes an outdated suggestion snapshot without replaying a write: %s",async mode=>{
  const {api}=await import("../lib/api");
  const {getToasts}=await import("../lib/toast");
  const {IgnoreSuggestBar}=await import("../components/IgnoreSuggestBar");
  const root="C:\\Program Files\\Microsoft Shared";
  const empty={names:[],publishers:[],paths:[]};
  const saved={...empty,names:["Unrelated"],paths:mode==="hidden"?[root]:[]};
  const read=vi.mocked(api.loadIgnore).mockReset().mockResolvedValue(empty);
  if(mode==="startup") read.mockRejectedValueOnce("inventory:rules");
  else read.mockResolvedValueOnce(empty);
  if(mode==="read-failed") read.mockRejectedValueOnce(new Error("offline"));
  let finish!:()=>void;
  if(mode==="queued") read.mockImplementationOnce(()=>new Promise(ok=>{finish=()=>ok(saved);}));
  read.mockResolvedValueOnce(saved);
  native.analyze.mockResolvedValue({...scan,items:[{...scan.items[0]!,path:root+"\\Data",shared:true}]});
  native.suggestIgnoreRules.mockResolvedValue([{kind:"path",value:root,reason:"shared_root"}]);
  let writes=0;
  native.applyIgnoreSuggestions.mockImplementation(async(_items,expected)=>{
    if(mode==="other-error") throw new Error("unavailable");
    if(expected?.names.join()!=="Unrelated") throw new Error("ignore:changed");
    writes++;
    return {...saved,paths:[root]};
  });
  if(mode==="changed") native.applyIgnoreSuggestions.mockRejectedValueOnce("ignore:changed");
  const run=async()=>{
    act(()=>software().listAnalyze(demo));
    await waitFor(()=>expect(software().ignoreSuggestions[0]?.value).toBe(root));
    const view=render(<IgnoreSuggestBar expected={software().ignoreRules} suggestions={software().ignoreSuggestions}
      onApplied={software().onIgnoreApplied} onDismiss={vi.fn()}/>);
    await act(async()=>{fireEvent.click(within(view.container).getByText(i18n.t().ignoreSuggestApply));});
    view.unmount();
  };
  try {
    await mount();
    await run();
    expect(writes).toBe(0);
    expect(native.applyIgnoreSuggestions).toHaveBeenCalledOnce();
    expect(read).toHaveBeenCalledTimes(mode==="other-error"?1:2);
    expect(native.fullCleanup).not.toHaveBeenCalled();
    if(mode==="queued"){
      native.ignoreAppName.mockResolvedValueOnce({...saved,names:[...saved.names,other.name]});
      act(()=>{void software().listIgnoreApp(other);});
      expect(native.ignoreAppName).not.toHaveBeenCalled();
      await act(async()=>finish());
      await waitFor(()=>expect(software().ignoreRules?.names).toEqual([...saved.names,other.name]));
      expect(native.ignoreAppName).toHaveBeenCalledOnce();
      expect(native.applyIgnoreSuggestions).toHaveBeenCalledOnce();
      return;
    }
    if(mode==="other-error" || mode==="read-failed"){
      expect(software().ignoreRules).toEqual(empty);
      expect(getToasts().some(t=>t.kind==="error" && t.message!==i18n.t().ignoreSuggestionsChanged)).toBe(true);
      if(mode==="read-failed") expect(getToasts().some(t=>t.message===i18n.t().ignoreReloadFailed)).toBe(true);
      return;
    }
    expect(getToasts().some(t=>t.message===i18n.t().ignoreSuggestionsChanged)).toBe(true);
    expect(software().ignoreRules).toEqual(saved);
    expect(software().ignoreSuggestions).toHaveLength(0);
    if(mode==="hidden"){
      expect(software().scan?.items).toEqual([]);
      return;
    }
    await act(async()=>software().onBack());
    await run();
    expect(native.applyIgnoreSuggestions).toHaveBeenCalledTimes(2);
    expect(native.applyIgnoreSuggestions.mock.calls[1]?.[1]).toEqual(saved);
    expect(writes).toBe(1);
    expect(software().ignoreRules).toEqual({...saved,paths:[root]});
  } finally {
    read.mockReset().mockResolvedValue(empty);
  }
});

it.each(["zh","en"] as const)("reports unavailable orphan rules once and recovers in %s",async lang=>{
 native.showRealOrphanPage=true;
 const path="D:\\Test\\Synthetic";
 native.orphanScan.mockReset().mockResolvedValueOnce({
   items:[],omitted:0,cleanup_allowed:false,completeness:{status:"failed",roots_scanned:0,failed_roots:["inventory:rules"]},
 }).mockResolvedValue({items:[{...scan.items[0]!,path}],omitted:0,cleanup_allowed:true,scope_revision:77,completeness:{status:"complete",roots_scanned:1,failed_roots:[]}});
 await mount();
 if (i18n.currentLang()!==lang) fireEvent.click(screen.getByRole("button",{name:i18n.t().langToggle}));
 await nav("orphans");
 const L=i18n.t();
 await screen.findByText(L.inventoryRules);
 const shown=[L.inventoryRules,L.orphanReadOnly,L.scanCompletenessFailed,L.scanEmptyNone,L.orphanScanEmpty].filter(t=>screen.queryByText(t));
 expect(screen.queryByRole("checkbox",{name:path})).toBeNull();
 expect(screen.queryByRole("button",{name:L.cleanup+" (1)"})).toBeNull();
 fireEvent.click(screen.getByRole("button",{name:L.orphanScan}));
 await screen.findByRole("checkbox",{name:path});
 expect(screen.queryByText(L.inventoryRules)).toBeNull();
 expect(native.fullCleanup).not.toHaveBeenCalled();
 expect(shown).toEqual([L.inventoryRules]);
 expect(shown).not.toContain(L.orphanReadOnly);
});

it.each([0,1])("checks clipped orphan results in checkup %i",async count=>{
  native.showRealSoftwarePage=true;
  native.orphanScan.mockReset().mockResolvedValue({
    items:scan.items.slice(0,count),omitted:4,cleanup_allowed:true,
    completeness:{status:"complete",failed_roots:[],roots_scanned:3}});
  await mount();
  const L=i18n.t();
  act(()=>software().setCheckupOpen(true));
  const panel=within(screen.getByRole("dialog",{name:L.checkupTitle}));
  fireEvent.click(panel.getByRole("button",{name:L.checkupRunOrphan}));
  await waitFor(()=>expect(software().checkupOrphanCount).toBe(count));
  const row=panel.getByText(L.checkupStepOrphan).parentElement?.textContent;
  expect(panel.getByText(L.orphanOmitted(4))).toBeTruthy();
  expect(row).not.toContain("✓");
  expect(panel.queryByText(L.checkupOrphanFound(count))).toBeNull();
});
it.each([0,1])("checks clipped orphan results in repeated scans %i",async count=>{
  native.showRealOrphanPage=true;
  native.orphanScan.mockReset().mockResolvedValue({
    items:scan.items.slice(0,count),omitted:4,cleanup_allowed:true,scope_revision:77,
    completeness:{status:"complete",failed_roots:[],roots_scanned:3}});
  await mount();
  await nav("orphans");
  const L=i18n.t();
  await screen.findByText(L.orphanOmitted(4));
  const scanButton=screen.getByRole("button",{name:L.orphanScan});
  await act(async()=>{fireEvent.click(scanButton);});
  await screen.findByText(L.orphanOmitted(4));
  expect(native.orphanScan).toHaveBeenCalledTimes(2);
  const {getToasts}=await import("../lib/toast");
  expect(screen.queryAllByText(L.orphanConverged)).toHaveLength(0);
  expect(screen.queryAllByText(L.orphanScanEmpty)).toHaveLength(0);
  expect(getToasts().map(x=>x.message)).not.toContain(L.orphanScanEmpty);
  expect(native.fullCleanup).not.toHaveBeenCalled();
  if(count) expect(screen.getByRole("checkbox",{name:scan.items[0]!.path})).toHaveProperty("disabled",false);
});

it.each(["zh","en"] as const)("explains why orphan results are unavailable in %s",async lang=>{
  i18n.setLang(lang);
  const {ScanCompletenessNotice}=await import("../components/ScanCompletenessNotice");
  const view=render(<ScanCompletenessNotice completeness={{status:"failed",roots_scanned:0,failed_roots:["inventory:rules"]}}/>);
  expect(view.container.textContent).toContain(i18n.t().inventoryRules);
  expect(view.container.textContent).not.toContain("inventory:rules");
});

it.each(["reply","error"])("discards a late suggestion %s after a path is hidden", async outcome => {
  const a = "C:\\Program Files\\Common Files", b = "C:\\Windows\\assembly";
  let finish!: () => void;
  const suggestion = (value:string) => ({kind:"path",value,reason:"shared_root"});
  native.analyze.mockResolvedValue({...scan,items:[a,b].map(path=>({...scan.items[0]!,path:path+"\\Data",shared:true}))});
  native.suggestIgnoreRules.mockImplementationOnce(()=>new Promise((resolve,reject)=>{
    finish=()=>outcome==="reply" ? resolve([suggestion(a),suggestion(b)]) : reject(new Error("read failed"));
  })).mockResolvedValue([suggestion(b)]);
  await mount();
  act(()=>software().listAnalyze(demo));
  await waitFor(()=>expect(native.suggestIgnoreRules).toHaveBeenCalledOnce());
  await act(async()=>software().onIgnoreApplied([],[],[a]));
  await waitFor(()=>expect(software().ignoreSuggestions).toEqual([suggestion(b)]));
  expect(native.suggestIgnoreRules).toHaveBeenLastCalledWith(demo.publisher,[b+"\\Data"]);
  act(()=>software().onDismissIgnore());
  await act(async()=>finish());
  expect(software().ignoreSuggestions).toEqual([]);
  expect(native.applyIgnoreSuggestions).not.toHaveBeenCalled();
});

it.each(["same","shared"])("checks shrinking suggestions after an earlier save completes %s",async mode=>{
 const {IgnoreSuggestBar}=await import("../components/IgnoreSuggestBar");
 const target={...demo,install_location:"D:\\Apps\\A"};
 const next={...other,install_location:"D:\\Apps\\B",publisher:"Second"};
 const a="C:\\Program Files\\Microsoft Shared";
 const b="C:\\Windows\\assembly";
 let finish!:()=>void;
 native.suggestIgnoreRules.mockImplementation(async (pub:string,paths:string[])=>{
   const list=[a,b].filter(root=>paths.some(path=>path.startsWith(root)));
   return [...list.map(value=>({kind:"path",value,reason:"shared_root"})),
     ...(list.length>1?[{kind:"publisher",value:pub,reason:"publisher_shared_paths"}]:[])];
 });
 native.applyIgnoreSuggestions.mockImplementationOnce(()=>new Promise(ok=>{finish=()=>ok({names:[],publishers:[],paths:[a]});}));
 native.listApps.mockResolvedValue(inventory(target,next));
 native.analyze.mockImplementation(async (app:InstalledApp)=>({...scan,app_name:app.name,app_key:appKey(app),items:(app.name===target.name||mode==="same"?[a]:[a,b]).map(path=>({...scan.items[0]!,path:path+"\\Data",shared:true}))}));
 await mount();
 act(()=>software().listAnalyze(target));
 await waitFor(()=>expect(software().ignoreSuggestions[0]?.value).toBe(a));
 const expected = software().ignoreRules;
 const view=render(<IgnoreSuggestBar expected={expected} suggestions={software().ignoreSuggestions} onApplied={software().onIgnoreApplied} onDismiss={vi.fn()}/>);
 fireEvent.click(view.getByText(i18n.t().ignoreSuggestApply));
 view.unmount();
 await act(async()=>software().onBack());
 act(()=>software().listAnalyze(next));
 await waitFor(()=>expect(software().ignoreSuggestions).toHaveLength(mode==="same"?1:3));
 await act(async()=>finish());
 expect(native.applyIgnoreSuggestions).toHaveBeenCalledOnce();
 expect(native.applyIgnoreSuggestions.mock.calls[0]?.[1]).toEqual(expected);
 expect(software().ignoreRules?.paths).toEqual([a]);
 expect(software().scan?.app_name).toBe(next.name);

 await waitFor(()=>expect(software().ignoreSuggestions.map(s=>s.value)).toEqual(mode==="same"?[]:[b]));
});

it.each(["retry","cancel","new"] as const)("checks removing one row from this run only (%s)",async mode=>{
  const b={...other,publisher:"Fixture",install_location:"D:\\Other",uninstall_string:"other.exe"};
  native.listApps.mockResolvedValue(inventory(demo,b));
  native.analyze.mockImplementation(async (app:InstalledApp)=>({...scan,app_key:appKey(app),app_name:app.name,items:[{...scan.items[0]!,path:app.install_location+"\\Cache"}]}));
  native.requestConfirmEx.mockImplementation(async (options:{toggle?:{onChange:(stop:boolean)=>void}})=>{options.toggle?.onChange(false);return {ok:true,checked:false};});
  native.fullCleanup.mockImplementation(async(app:InstalledApp,_items,options)=>({...report,app_key:appKey(app),app_name:app.name,
    uninstall_ok:!options.skip_official_uninstall,uninstall_review:app.name===demo.name?42:43,failed:options.skip_official_uninstall?0:1,deleted:1}));
  await mount();
  const defer=()=>native.requestConfirmEx.mockImplementationOnce(async (spec:{remove:{label:string;run:()=>void}[]})=>{
    const first=spec.remove.find(x=>x.label.includes(demo.name))!;
    first.run(); return {ok:false,checked:false};
  }).mockImplementationOnce(async()=>({ok:mode!=="cancel",checked:false}));
  if(mode==="new") defer();
  act(()=>{software().toggleMulti(appKey(demo));software().toggleMulti(appKey(b));});
  await act(async()=>software().batchCleanup());
  await waitFor(()=>expect(software().batching).toBe(false));
  if(mode!=="new") {
    expect(native.fullCleanup).toHaveBeenCalledTimes(2);
    defer();
    await act(async()=>software().retryFailedBatch());
    await waitFor(()=>expect(software().batching).toBe(false));
  }
  const held = software().batchResults.find(r=>r.app?.name===demo.name)!;
  const {eligible}=await import("../lib/batchSession");
  if(mode==="new"){
    expect(held).toMatchObject({status:"skipped",skipReason:"excluded"});
    expect(native.fullCleanup.mock.calls[0]?.[0].name).toBe(b.name);
    expect(native.fullCleanup).toHaveBeenCalledTimes(1);
  }else{
    expect(held.uninstallReview).toBe(42);
    expect(eligible(held,"retry")).toBe(true);
    expect(native.fullCleanup).toHaveBeenCalledTimes(mode==="cancel"?2:3);
    if(mode==="retry"){
      expect(native.fullCleanup.mock.calls[2]?.[0].name).toBe(b.name);
      expect(native.fullCleanup.mock.calls[2]?.[2]).toMatchObject({uninstall_review:43,skip_official_uninstall:true});
      await act(async()=>software().retryFailedBatch());
      await waitFor(()=>expect(software().batching).toBe(false));
      expect(native.fullCleanup).toHaveBeenCalledTimes(4);
      expect(native.fullCleanup.mock.calls[3]?.[2]).toMatchObject({uninstall_review:42,skip_official_uninstall:true});
    }
  }
});

it("checks independent suggestions after an earlier save completes",async()=>{
 const {IgnoreSuggestBar}=await import("../components/IgnoreSuggestBar");
 const target={...demo,install_location:"D:\\Apps\\A"};
 const next={...other,install_location:"D:\\Apps\\B",publisher:"Second"};
 const a="C:\\Program Files\\Microsoft Shared";
 const b="C:\\Windows\\assembly";
 let finish!:()=>void;
 native.suggestIgnoreRules.mockImplementation(async (pub:string)=>[{kind:"path",value:pub===target.publisher?a:b,reason:"shared_root"}]);
 native.applyIgnoreSuggestions.mockImplementationOnce(()=>new Promise(ok=>{finish=()=>ok({names:[],publishers:[],paths:[a]});}));
 native.listApps.mockResolvedValue(inventory(target,next));
 native.analyze.mockImplementation(async (app:InstalledApp)=>({...scan,app_name:app.name,app_key:appKey(app),items:[{...scan.items[0]!,path:(app.name===target.name?a:b)+"\\Data",shared:true}]}));
 await mount();
 act(()=>software().listAnalyze(target));
 await waitFor(()=>expect(software().ignoreSuggestions[0]?.value).toBe(a));
 const view=render(<IgnoreSuggestBar suggestions={software().ignoreSuggestions} onApplied={software().onIgnoreApplied} onDismiss={vi.fn()}/>);
 fireEvent.click(view.getByText(i18n.t().ignoreSuggestApply));
 view.unmount();
 await act(async()=>software().onBack());
 act(()=>software().listAnalyze(next));
 await waitFor(()=>expect(software().ignoreSuggestions[0]?.value).toBe(b));
 await act(async()=>finish());
 expect(native.applyIgnoreSuggestions).toHaveBeenCalledOnce();
 expect(software().ignoreRules?.paths).toEqual([a]);
 expect(software().scan?.app_name).toBe(next.name);
 expect(software().ignoreSuggestions[0]?.value).toBe(b);
});

it("clears the read error after keyboard reload in ignore settings", async()=>{
  const {api}=await import("../lib/api");
  const {WhitelistPanel}=await import("../components/WhitelistPanel");
  vi.mocked(api.loadIgnore).mockReset().mockRejectedValueOnce(new Error("inventory:rules"))
    .mockRejectedValueOnce(new Error("settings read unavailable")).mockResolvedValue({names:[other.name],publishers:[]});
  await mount();
  await nav("more");
  const panel=render(<WhitelistPanel onError={more().onError} onClose={()=>{}} onListsChange={more().onIgnoreListsChange}/>);
  const retry=await screen.findByRole("button",{name:i18n.t().manageReload});
  retry.focus();
  await act(async()=>{fireEvent.click(retry);});
  await screen.findByText(other.name);
  expect(screen.queryByText(/settings read unavailable/)).toBeNull();
  const focus=panel.container.contains(document.activeElement);
  panel.unmount();
  await nav("software");
  expect(software().error).toBeNull();
  expect(focus).toBe(true);
});

it("serializes both ignore changes across software and history",async()=>{
  let finish!:()=>void;
  native.ignoreAppName.mockReset()
    .mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve({names:[demo.name],publishers:[],paths:[]});}))
    .mockResolvedValue({names:[demo.name,other.name],publishers:[],paths:[]});
  native.history.mockResolvedValue([{id:"record",app_name:other.name,deleted:1,failed:0,skipped:0}]);
  await mount();
  act(()=>software().listIgnoreApp(demo));
  act(()=>software().listIgnoreApp(other));
  const started=native.ignoreAppName.mock.calls.length;
  await act(async()=>finish());
  const after=software().filtered.map(app=>app.name);
  await nav("more");
  const names=more().ignoredNames;
  fireEvent.click(screen.getByRole("button",{name:i18n.t().navHome}));
  await screen.findByText(i18n.t().homeCleanupCounts(1,0,0));
  expect(screen.queryByText(other.name)).toBeNull();
  expect(started).toBe(1);
  expect(native.ignoreAppName.mock.calls.map(([name])=>name)).toEqual([demo.name,other.name]);
  expect(after).toEqual([]);
  expect(names).toEqual([demo.name,other.name]);
});

it.each(["success","empty","failure","late-error"])("uses only the newest inventory when retrying rules before startup completes (%s)", async mode=>{
  const {api}=await import("../lib/api");
  vi.mocked(api.loadIgnore).mockReset().mockRejectedValueOnce(new Error("inventory:rules")).mockResolvedValue({names:[],publishers:[]});
  let finish!:()=>void;
  native.listApps.mockImplementationOnce(()=>new Promise((resolve,reject)=>{
    finish=()=>mode==="late-error"?reject(new Error("old request")):resolve(inventory(demo));
  }));
  if(mode==="failure") native.listApps.mockRejectedValueOnce(new Error("current request"));
  else native.listApps.mockResolvedValueOnce(mode==="empty"?inventory():inventory(other));
  render(<App/>);
  await screen.findByTestId("software");
  await act(async()=>{fireEvent.click(await screen.findByRole("button",{name:i18n.t().retry}));});
  const snapshot={loading:software().loading,names:software().apps.map(app=>app.name)};
  await act(async()=>finish());
  const names=mode==="empty"||mode==="failure"?[]:[other.name];
  expect(snapshot).toEqual({loading:false,names});
  expect(software().apps.map(app=>app.name)).toEqual(names);
  expect(software().inventoryIncomplete).toBe(mode==="failure");
  expect(software().error??"").not.toContain("old request");
});

it.each(["zh","en"] as const)("records a final replacement even after the cleanup report closes %s",async lang=>{
  i18n.setLang(lang);
  native.showRealSoftwarePage=true;
  const next={...demo,registry_key:"changed-key",version:"2"};
  native.listApps.mockResolvedValueOnce(inventory(demo)).mockResolvedValue(inventory(next));
  saveRescanAfterUninstall(false);
  native.requestConfirmEx.mockResolvedValue({ok:true,checked:false});
  native.fullCleanup.mockResolvedValueOnce({...report,aborted:true,deleted:0,uninstall_review:undefined,
    uninstall_ok:true,uninstall_status:"ok",uninstall_message:"uninstall review found an installed application"});
  await mount();
  await analyzeDemo();
  act(()=>software().onCleanup());
  await waitFor(()=>expect(software().uninstallReviews).toHaveLength(1));
  await act(async()=>software().onBack());
  const region=await screen.findByRole("region",{name:i18n.t().uninstallReviewList});
  const saved=software().uninstallReviews[0]!;
  expect(native.fullCleanup).toHaveBeenCalledOnce();
  expect(saved.receipt).toBeUndefined();
  expect(saved.rescan.phase).toBe("installed");
  for(const explanation of [i18n.t().pendingReviewInstalled,i18n.t().uninstallReviewInstalled]){
    expect(explanation).toMatch(lang==="zh"?/目录/:/folder/i);
  }
  expect(region.textContent).toContain(i18n.t().uninstallReviewInstalled);
  expect(region.querySelectorAll("button")).toHaveLength(0);
});

it.each(["unverified","expired"] as const)("limits mixed retries to checked receipts (%s)",async state=>{
  const b={...other,publisher:"Fixture",install_location:"D:\\Other",uninstall_string:"other.exe"};
  native.listApps.mockResolvedValue(inventory(demo,b));
  native.analyze.mockImplementation(async (app:InstalledApp)=>({...scan,app_key:appKey(app),app_name:app.name,items:[{...scan.items[0]!,path:app.install_location+"\\Cache"}]}));
  native.requestConfirmEx.mockImplementation(async (options:{toggle?:{onChange:(stop:boolean)=>void}})=>{options.toggle?.onChange(false);return {ok:true,checked:false};});
  native.fullCleanup.mockImplementation(async(app:InstalledApp,_items,options)=>({...report,app_key:appKey(app),app_name:app.name,
    uninstall_ok:!options.skip_official_uninstall,uninstall_review:app.name===demo.name?42:43,failed:options.skip_official_uninstall?0:1,deleted:1}));
  let excluded=false;
  native.prepareBatch.mockImplementation(async (targets:{app:InstalledApp}[])=>({states:targets.map(({app})=>app.name===demo.name && excluded?state:"ready"),
    stamps:targets.map(()=> "133900000000000001"),account:"current",rules:"unchanged"}));
  await mount();
  act(()=>{software().toggleMulti(appKey(demo));software().toggleMulti(appKey(b));});
  await act(async()=>software().batchCleanup());
  await waitFor(()=>expect(software().batching).toBe(false));
  expect(native.fullCleanup).toHaveBeenCalledTimes(2);
  excluded=true;
  await act(async()=>software().retryFailedBatch());
  await waitFor(()=>expect(software().batching).toBe(false));
  expect(native.fullCleanup).toHaveBeenCalledTimes(3);
  const held=software().batchResults.find(r=>r.app?.name===demo.name);
  expect(held?.status).toBe(state==="unverified"?"failed":"skipped");
  expect(held?.detail).toBe(state==="unverified"?i18n.t().uninstallReviewUnverified:i18n.t().uninstallReviewExpired);
  expect(native.fullCleanup.mock.calls[2]?.[0].name).toBe(b.name);
  expect(native.fullCleanup.mock.calls[2]?.[2]).toMatchObject({uninstall_review:43,skip_official_uninstall:true});
  excluded=false;
  await act(async()=>software().retryFailedBatch());
  await waitFor(()=>expect(software().batching).toBe(false));
  expect(native.fullCleanup).toHaveBeenCalledTimes(state==="unverified"?4:3);
  if(state==="unverified"){
    expect(native.fullCleanup.mock.calls[3]?.[0].name).toBe(demo.name);
    expect(native.fullCleanup.mock.calls[3]?.[2]).toMatchObject({uninstall_review:42,skip_official_uninstall:true});
  }
  expect(native.officialUninstall).not.toHaveBeenCalled();
});

it.each(["boot","retry","newer"])("a late rule read never replaces a newer saved snapshot (%s)",async mode=>{
  const {api}=await import("../lib/api");
  const load=vi.mocked(api.loadIgnore).mockReset();
  let finish!:()=>void;
  if(mode!=="boot") load.mockRejectedValueOnce(new Error("inventory:rules"));
  load.mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve({names:[],publishers:[],paths:[]});}))
    .mockResolvedValue({names:[],publishers:[],paths:[]});
  native.history.mockResolvedValue([{id:"record",app_name:demo.name,deleted:1,failed:0,skipped:0}]);
  await mount();
  if(mode!=="boot"){
    const retry=screen.getByRole("button",{name:i18n.t().retry});
    retry.focus();
    await act(async()=>{fireEvent.click(retry);});
    expect(retry.getAttribute("aria-disabled")).toBe("true");
    expect(document.activeElement).toBe(retry);
  }
  if(mode!=="retry") await act(async()=>software().onIgnoreApplied(["Fixture"],[demo.name],["D:\\Demo"]));
  await act(async()=>finish());
  expect(load).toHaveBeenCalledTimes(mode==="boot"?1:2);
  if(mode==="retry") expect(document.activeElement?.getAttribute("role")).toBe("status");
  await nav("more");
  expect(more().ignoredNames).toEqual(mode==="retry"?[]:[demo.name]);
  fireEvent.click(screen.getByRole("button",{name:i18n.t().navHome}));
  await screen.findByText(i18n.t().homeCleanupCounts(1,0,0));
  expect(screen.queryByText(demo.name)!==null).toBe(mode==="retry");
  expect(native.fullCleanup).not.toHaveBeenCalled();
});

it.each(["panel","suggestions","publisher","app"])("retrieves rules after a transient startup read failure %s",async mode=>{
  const {api}=await import("../lib/api");
  const {WhitelistPanel}=await import("../components/WhitelistPanel");
  const loaded={names:[other.name],publishers:[demo.publisher],paths:["D:\\Shared"]};
  const read=vi.mocked(api.loadIgnore).mockReset().mockRejectedValueOnce(new Error("inventory:rules")).mockResolvedValue({publishers:[],names:[]});
  if (mode==="panel") read.mockResolvedValueOnce(loaded);
  native.history.mockResolvedValue([{id:"record",app_name:"Verified app",deleted:1,failed:0,skipped:0}]);
  await mount();
  if(mode==="panel"){
    await nav("more");
    expect(more().ignoredNames).toBeNull();
    const panel=render(<WhitelistPanel onError={vi.fn()} onClose={()=>{}} onListsChange={more().onIgnoreListsChange}/>);
    await screen.findByText(demo.publisher);
    expect(read).toHaveBeenCalledTimes(2);
    panel.unmount();
  } else {
    if(mode==="suggestions") await act(async()=>software().onIgnoreApplied(loaded.publishers,loaded.names,loaded.paths));
    else if(mode==="publisher"){
      native.ignorePublisher.mockResolvedValueOnce(loaded);
      await act(async()=>software().listIgnorePublisher(demo));
    } else {
      native.ignoreAppName.mockResolvedValueOnce(loaded);
      await act(async()=>software().listIgnoreApp(other));
    }
    await nav("more");
  }
  const names=more().ignoredNames;
  fireEvent.click(screen.getByRole("button",{name:i18n.t().navHome}));
  await screen.findByText(i18n.t().homeCleanupCounts(1,0,0));
  expect(names).toEqual(loaded.names);
  expect(screen.queryByText("Verified app")).toBeTruthy();
});

it.each(["hidden","visible"])("withdraws earlier approval during a pending path decision (%s)",async mode=>{
  const data={...scan,items:[{...scan.items[0]!,path:"%APPS%\\Sensitive"}, {...scan.items[0]!,path:"D:\\Keep\\B"}]};
  native.analyze.mockResolvedValueOnce(data);
  let finish!:(flags:boolean[])=>void;
  native.ignoredPathFlags.mockReset()
    .mockImplementationOnce(()=>new Promise(resolve=>{finish=resolve;}))
    .mockResolvedValue([false]);
  await mount();
  act(()=>software().listAnalyze(demo));
  await waitFor(()=>expect(software().scan).toEqual(data));
  act(()=>software().setSelectedPaths(new Set(data.items.map(item=>cleanupItemKey(item)))));
  act(()=>software().onDryRun());
  await waitFor(()=>expect(software().report?.dry_run).toBe(true));
  await act(async()=>software().onIgnoreApplied([],[],["C:\\Apps\\Sensitive"]));
  const before={count:software().selectedPaths.size, rows:software().scan?.items.map(row=>row.path),dry:!!software().report?.dry_run};
  native.requestConfirmEx.mockResolvedValue({ok:false,checked:false});
  await act(async()=>software().onCleanup());
  const confirms = native.requestConfirmEx.mock.calls.length;
  await act(async()=>finish([mode==="hidden"]));
  expect(before.dry).toBe(false);
  expect(before.rows).toEqual(["D:\\Keep\\B"]);
  expect(software().selectedPaths.size).toBe(0);
  expect(native.fullCleanup).not.toHaveBeenCalled();
  expect([before.count, confirms]).toEqual([0,0]);
});

it("checks pending scope after removing an unrelated rule in settings",async()=>{
  const data={...scan,items:[{...scan.items[0]!,path:"D:\\VENDOR~1\\Sensitive"}, {...scan.items[0]!,path:"D:\\Keep\\B"}]};
  const paths=["D:\\Common Files","C:\\Program Files\\Common Files"];
  vi.mocked((await import("../lib/api")).api.loadIgnore).mockReset().mockResolvedValueOnce({paths,publishers:[],names:[]}).mockResolvedValue({publishers:[],names:[]});
  native.analyze.mockResolvedValueOnce(data);
  let finish!:(flags:boolean[])=>void;
  native.ignoredPathFlags.mockReset().mockResolvedValue([false]);
  await mount();
  act(()=>software().listAnalyze(demo));
  await waitFor(()=>expect(software().scan).toEqual(data));
  act(()=>software().setSelectedPaths(new Set(data.items.map(item=>cleanupItemKey(item)))));
  await nav("more");
  native.ignoredPathFlags.mockImplementationOnce(()=>new Promise(resolve=>{finish=resolve;}));
  await act(async()=>more().onIgnoreListsChange?.({names:[],publishers:[],paths:paths.slice(0,1)}));
  await nav("software");
  const count=software().selectedPaths.size;
  const rows=software().scan?.items.map(row=>row.path);
  native.requestConfirmEx.mockResolvedValue({ok:false,checked:false});
  await act(async()=>software().onCleanup());
  const calls=native.requestConfirmEx.mock.calls;
  await act(async()=>finish([false]));
  expect(rows).toEqual(["D:\\Keep\\B"]);
  expect(native.fullCleanup).not.toHaveBeenCalled();
  expect([count,calls.length]).toEqual([0,0]);
});

it.each(["variable","short","rule"])("retires the whole old selection when replacement rules remove a direct row %s",async mode=>{
  const target={...demo,install_location:mode==="variable"?"%APPS%\\Demo":mode==="short"?"C:\\APPFOL~1\\Demo":"C:\\Apps\\Demo"};
  const rule=mode==="rule"?"%APPS%\\Demo":mode==="short"?"C:\\App Folder":"C:\\Apps\\Demo";
  const data={...scan,items:[{...scan.items[0]!,path:"D:\\Other\\A"}, {...scan.items[0]!,path:"D:\\Keep\\B"}]};
  native.analyze.mockResolvedValueOnce(data);
  native.listApps.mockResolvedValue(inventory(target));
  let finish!:()=>void;
  native.ignoredPathFlags.mockImplementationOnce((paths:string[])=>new Promise(resolve=>{finish=()=>resolve(paths.map(()=>true));})).mockImplementation(async (paths:string[])=>paths.map(()=>false));
  await mount();
  act(()=>software().listAnalyze(target));
  await waitFor(()=>expect(software().scan).toEqual(data));
  act(()=>software().setSelectedPaths(new Set(data.items.map(item=>cleanupItemKey(item)))));
  expect(software().selectedPaths.size).toBe(2);
  await nav("more");
  await act(async()=>more().onIgnoreListsChange?.({names:[],publishers:[],paths:[rule]}));
  expect(native.ignoredPathFlags).toHaveBeenCalledOnce();
  await act(async()=>more().onIgnoreListsChange?.({names:[],publishers:[],paths:["D:\\Other"]}));
  await act(async()=>finish());
  await nav("software");
  expect(native.fullCleanup).not.toHaveBeenCalled();
  expect(software().selectedPaths.size).toBe(0);
  expect(software().scan).toBeNull();
});

it.each(["visible","hidden","stale"])("does not revive a selection or preview after a failed check (%s)",async mode=>{
  const data={...scan,items:[{...scan.items[0]!,path:"%APPS%\\Sensitive"}, {...scan.items[0]!,path:"D:\\Keep\\B"}]};
  native.analyze.mockResolvedValueOnce(data);
  let finish!:(flags:boolean[])=>void;
  native.ignoredPathFlags.mockReset().mockRejectedValueOnce(new Error("inventory:rules"))
    .mockImplementationOnce(()=>new Promise(resolve=>{finish=resolve;}))
    .mockResolvedValue([false]);
  await mount();
  act(()=>software().listAnalyze(demo));
  await waitFor(()=>expect(software().scan).toEqual(data));
  act(()=>software().setSelectedPaths(new Set(data.items.map(item=>cleanupItemKey(item)))));
  act(()=>software().onDryRun());
  await waitFor(()=>expect(software().report?.dry_run).toBe(true));
  await act(async()=>software().onIgnoreApplied([],[],["C:\\Apps\\Sensitive"]));
  expect(software().scan?.items.map(row=>row.path)).toEqual(["D:\\Keep\\B"]);
  expect(software().selectedPaths.size).toBe(0);
  expect(software().report).toBeNull();
  if (mode==="visible") {
    let deliver!: (report: CleanupReport) => void;
    native.dryRun.mockReturnValueOnce(new Promise<CleanupReport>(resolve => {deliver=resolve;}));
    act(()=>software().setSelectedPaths(new Set([cleanupItemKey(data.items[1]!)])));
    act(()=>software().onDryRun());
    await waitFor(()=>expect(native.dryRun).toHaveBeenCalledTimes(2));
    expect(native.dryRun.mock.calls[1]?.[1]).toEqual([data.items[1]]);
    expect(software().report).toBeNull();
    const preview={...dryReport,uninstall_message:"second preview"};
    await act(async()=>deliver(preview));
    await waitFor(()=>expect(software().report).toEqual(preview));
    expect(software().report?.dry_run).toBe(true);
    act(()=>software().setSelectedPaths(new Set()));
  }
  await act(async()=>{fireEvent.click(screen.getByRole("button",{name:i18n.t().retry}));});
  expect(software().scan?.items.length).toBe(1);
  if(mode==="stale") await act(async()=>software().onIgnoreApplied([],[],[]));
  await act(async()=>finish([mode==="hidden"]));
  if(mode==="stale") expect(software().scan).toBeNull();
  else expect(software().scan?.items.length).toBe(mode==="hidden"?1:2);
  expect(software().selectedPaths.size).toBe(0);
  expect(software().report).toBeNull();
  expect(native.fullCleanup).not.toHaveBeenCalled();
});

it("withdraws direct suggestions before accepting a new selection",async()=>{
  const target={...demo,install_location:"D:\\Fixture"};
  const data={...scan,items:[{...scan.items[0]!,path:"C:\\Program Files\\Common Files\\Demo\\Cache"}, {...scan.items[0]!,path:"D:\\Keep\\B"}]};
  native.analyze.mockResolvedValueOnce(data);
  native.listApps.mockResolvedValue(inventory(target));
  await mount();
  act(()=>software().listAnalyze(target));
  await waitFor(()=>expect(software().scan).toEqual(data));
  act(()=>software().setSelectedPaths(new Set(data.items.map(item=>cleanupItemKey(item)))));
  expect(software().selectedPaths.size).toBe(2);
  await act(async()=>software().onIgnoreApplied([],[],["C:\\Program Files\\Common Files"]));
  expect(software().scan?.items.length).toBe(1);
  expect(software().selectedPaths.size).toBe(0);
  act(()=>software().onCleanup());
  expect(native.requestConfirmEx).not.toHaveBeenCalled();
  expect(native.fullCleanup).not.toHaveBeenCalled();
  act(()=>software().setUseOfficial(false));
  act(()=>software().setSelectedPaths(new Set([cleanupItemKey(data.items[1]!)])));
  native.requestConfirmEx.mockResolvedValue({ok:true,checked:false});
  act(()=>software().onCleanup());
  await waitFor(()=>expect(native.fullCleanup).toHaveBeenCalledOnce());
  expect(native.fullCleanup.mock.calls[0]?.[1]).toEqual([data.items[1]]);
  expect(native.fullCleanup.mock.calls[0]?.[2]).toMatchObject({skip_official_uninstall:true,cleanup_source:"force"});
});

it.each(["variable","variableRule","short"])("retries native rules without another operation for retained results and review receipts (%s)",async mode=>{
  const location=mode==="variable"?"%APPS%\\Demo":mode==="short"?"C:\\APPFOL~1\\Demo":demo.install_location;
  const rule=mode==="variableRule"?"%APPS%\\Demo":mode==="short"?"C:\\App Folder":"C:\\Apps\\Demo";
  const target={...demo,name:"HiddenCaption",install_location:location};
  const data={...scan,app_name:target.name,app_key:appKey(target)};
  const completed={...report,app_name:target.name,app_key:appKey(target),backup_dir:"C:\\backup\\session",backup_verified:true};
  native.listApps.mockResolvedValueOnce(inventory(target)).mockResolvedValue(inventory());
  native.analyze.mockResolvedValueOnce(data);
  native.fullCleanup.mockResolvedValueOnce(completed);
  native.requestConfirmEx.mockResolvedValue({ok:true,checked:false});
  saveRescanAfterUninstall(false);

  native.ignoredPathFlags.mockRejectedValueOnce(new Error("inventory:rules")).mockResolvedValue([false]);
  await mount();
  act(()=>software().listAnalyze(target));
  await waitFor(()=>expect(software().scan?.app_name).toBe(target.name));
  act(()=>software().onCleanup());
  await waitFor(()=>expect(software().uninstallReviews[0]?.receipt).toBe(42));
  await nav("more");
  await act(async()=>more().onIgnoreListsChange?.({paths:[rule+"Extra"],names:[],publishers:[]}));
  expect(more().lastReport?.app_name).toBe(i18n.t().backendAppIgnored);
  await nav("software");
  expect(software().uninstallReviews).toHaveLength(0);
  expect(native.ignoredPathFlags).toHaveBeenCalledOnce();
  if (mode==="variableRule") {
    await act(async()=>fireEvent.click(screen.getByRole("button",{name:i18n.t().retry})));
  } else {
    await act(async()=>software().refreshInventory?.());
  }
  expect(screen.queryByText(i18n.t().inventoryRules)).toBeNull();
  await nav("more");
  expect(native.ignoredPathFlags).toHaveBeenCalledTimes(2);
  expect(more().lastReport?.app_name).toBe(target.name);
  await nav("software");
  expect(software().uninstallReviews[0]?.receipt).toBe(42);
  expect(native.fullCleanup).toHaveBeenCalledOnce();
});


it("shares the latest home history while mounted again and expires it after a write",async()=>{
  const {notifyHistoryChanged}=await import("../lib/historyRevision");
  let finish!:()=>void;
  native.history.mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve([]);}));
  await mount();
  for(let i=0;i<3;i++){
    if(i) await nav("software");
    fireEvent.click(screen.getByRole("button",{name:i18n.t().navHome}));
  }
  expect(native.history).toHaveBeenCalledOnce();
  await act(async()=>notifyHistoryChanged());
  await act(async()=>finish());
  expect(native.history).toHaveBeenCalledTimes(2);
});

it.each(["reboot_gate_status","restore_session_by_name"])("keeps Ctrl+K distinct from active writes during %s", async command=>{
  const {trackNativeCall,hasPendingNativeWrites,acquireUpdateSlot} = await import("../lib/nativeActivity");
  await mount();
  let finish!:()=>void;
  const held=trackNativeCall(()=>new Promise<void>(resolve=>{finish=resolve;}),command);
  try {
    expect(acquireUpdateSlot()).toBeNull();
    if (command === "restore_session_by_name") expect(hasPendingNativeWrites()).toBe(true);
    fireEvent.keyDown(window,{key:"k",ctrlKey:true});
    if (command === "reboot_gate_status") {
      await screen.findByTestId("more");
      expect(more().focusSearch).toBeGreaterThan(0);
    } else {
      await act(async () => {});
      expect(screen.getByTestId("software")).toBeTruthy();
      expect(screen.queryByTestId("more")).toBeNull();
    }
  }finally{finish();await held;}
});

it("consumes a batch shortcut once even when switching via keyboard and the guide", async () => {
  native.showRealSoftwarePage = true;
  await mount();
  await nav("more");
  act(() => more().onShortcut!("batch"));
  fireEvent.click(await screen.findByRole("button", { name: i18n.t().batchExit }));
  fireEvent.keyDown(window, { key: "k", ctrlKey: true });
  await screen.findByTestId("more");
  expect(more().focusSearch).toBeGreaterThan(0);
  act(() => more().onSearchFocused!());
  expect(more().focusSearch).toBe(0);
  act(() => more().onStartGuide!());
  await screen.findByTestId("software");
  expect(screen.queryByRole("button", { name: i18n.t().batchExit })).toBeNull();
  expect(software().initialBatch).toBe(false);
  expect(native.fullCleanup).not.toHaveBeenCalled();
});

it("opens model settings from a scan and retains the scan on return", async () => {
  await mount();
  await analyzeDemo();
  act(() => software().onOpenSettings());
  await screen.findByTestId("more");
  expect(more().settingsOnly).toBe(true);
  expect(more().toolRequest).toEqual({tool:"ai"});
  act(() => more().onPreviewLaunch!("software"));
  await screen.findByTestId("software");
  expect(software().scan).toEqual(scan);
  expect(native.fullCleanup).not.toHaveBeenCalled();
});

it("routes each records action without turning an entry request into a write", async () => {
  await mount();
  await nav("more");
  for (const tool of ["restore", "pending", "history", "report"] as const) {
    act(() => more().onOpenRecord!(tool));
    expect(more().area).toBe("records");
    expect(more().toolRequest).toEqual({tool});
    act(() => more().onToolRequestHandled!(more().toolRequest!));
    expect(more().toolRequest).toBeNull();
  }
  act(() => more().onHistory!());
  expect(more().toolRequest?.tool).toBe("history");
  act(() => more().onShortcut!("settings"));
  expect(more().settingsOnly).toBe(true);
  act(() => more().onTheme!("dark"));
  expect(more().theme).toBe("dark");
  act(() => more().onShortcut!("startup"));
  await screen.findByTestId("startup");
  await nav("more");
  act(() => more().onShortcut!("filter"));
  await screen.findByTestId("software");
  expect(software().openFilter).toBe(true);
  act(() => software().onFilterOpened!());
  expect(software().openFilter).toBe(false);
  await nav("more");
  act(() => more().onShortcut!("software"));
  await screen.findByTestId("software");
  expect(software().openFilter).toBe(false);
  expect(native.officialUninstall).not.toHaveBeenCalled();
  expect(native.fullCleanup).not.toHaveBeenCalled();
});

it("opens the chosen task home and routes directly to disk overview", async () => {
  saveLaunchPage("home");
  const L = i18n.t();
  const latest = { id: "last", app_name: "Latest cleanup", dry_run: false, aborted: false,
    deleted: 2, failed: 0, skipped: 1, delayed: 1, backup_dir: "", created_at: "2026-11-30T00:00:00Z" };
  native.history.mockResolvedValue({ entries: [{ ...latest, app_name: "Preview only", dry_run: true }, latest], corrupt_rows: 0 });
  render(<App />);

  expect(await screen.findByRole("heading", { name: L.homeChooseTask })).toBeTruthy();
  expect(await screen.findByText("Latest cleanup")).toBeTruthy();
  expect(await screen.findByText(L.installedCount(2))).toBeTruthy();
  expect(await screen.findByText(`C: 10.0 / 100 GB · ${L.homeDriveSpace}`)).toBeTruthy();
  expect(screen.queryByText("Preview only")).toBeNull();
  expect(screen.queryByTestId("software")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: L.homeLowSpace }));
  await screen.findByTestId("more");
  expect(pages.more?.toolRequest).toEqual({ tool: "diskoverview" });
  const request = more().toolRequest!;
  act(() => more().onToolRequestHandled?.({ tool: "history" }));
  expect(more().toolRequest).toBe(request);
  act(() => more().onToolRequestHandled?.(request));
  expect(more().toolRequest).toBeNull();
  expect(native.officialUninstall).not.toHaveBeenCalled();
  expect(native.fullCleanup).not.toHaveBeenCalled();
});

it("keeps the inventory total off home when an installation source is unavailable", async () => {
  saveLaunchPage("home");
  native.listApps.mockResolvedValueOnce({
    apps: [demo],
    completeness: { status: "partial", roots_scanned: 3, failed_roots: ["HKCU"] },
  } satisfies InstalledAppsSnapshot);
  render(<App />);
  await screen.findByRole("heading", { name: i18n.t().homeChooseTask });
  await screen.findByText(/10\.0 \/ 100 GB/);
  expect(screen.queryByText(i18n.t().installedCount(1))).toBeNull();
  fireEvent.click(within(screen.getByRole("main")).getByRole("button", { name: i18n.t().homeUninstall }));
  await screen.findByTestId("software");
  expect(software().inventoryIncomplete).toBe(true);
});

it.each(["retry","same-message","dismissed"] as const)(
  "retires only the failed preview banner on a successful retry (%s)",async mode=>{
    await mount();
    await analyzeDemo();
    native.dryRun.mockRejectedValueOnce("inventory:rules").mockResolvedValueOnce({...dryReport,app_key:appKey(demo)});
    act(()=>software().onDryRun());
    await waitFor(()=>expect(software().error).toBe(i18n.t().inventoryRules));
    const text=software().error;
    if(mode==="same-message")act(()=>software().setError(text));
    if(mode==="dismissed")act(()=>software().setError(null));
    act(()=>software().onDryRun());
    await waitFor(()=>expect(software().report?.dry_run).toBe(true));
    expect(software().error).toBe(mode==="same-message"?text:null);
    expect(native.dryRun).toHaveBeenCalledTimes(2);
    expect(native.fullCleanup).not.toHaveBeenCalled();
  },
);

it.each(["reject","late","identity","size"] as const)(
  "retires an obsolete dry run and preserves ordinary size updates (%s)",async mode=>{
    await mount();
    await analyzeDemo();
    const plan={...dryReport,app_key:appKey(demo)};
    native.dryRun.mockResolvedValueOnce(plan);
    act(()=>software().onDryRun());
    await waitFor(()=>expect(software().report?.dry_run).toBe(true));
    const refresh=async()=>{
      const updated=mode==="size"?{...demo,estimated_size_kb:3000}:{...demo,version:demo.version+"-changed"};
      native.listApps.mockResolvedValueOnce(inventory(updated));
      await act(async()=>software().refreshInventory?.());
    };
    if(mode==="identity"||mode==="size"){
      await refresh();
      if(mode==="size")expect(software().report).toEqual(plan);
      else expect(software().report).toBeNull();
    }else{
      let finish!:()=>void;
      native.dryRun.mockImplementationOnce(()=>new Promise((resolve,reject)=>{
        finish=()=>mode==="late"?resolve(plan):reject(new Error("app is not from the latest scan"));
      }));
      act(()=>software().onDryRun());
      await waitFor(()=>expect(native.dryRun).toHaveBeenCalledTimes(2));
      expect.soft(software().report).toBeNull();
      if(mode==="late")await refresh();
      await act(async()=>finish());
      expect.soft(software().report).toBeNull();
      if(mode==="reject"){
        expect(software().error).toBeTruthy();
        act(()=>software().setError(null));
        expect.soft(software().report).toBeNull();
        native.dryRun.mockResolvedValueOnce(plan);
        act(()=>software().onDryRun());
        await waitFor(()=>expect(software().report).toEqual(plan));
      }
    }
    expect(native.fullCleanup).not.toHaveBeenCalled();
    expect(native.officialUninstall).not.toHaveBeenCalled();
  },
);

it.each(["analysis","preview"] as const)("retranslates the active %s banner without starting another operation",async mode=>{
  await mount();
  if(mode==="analysis"){
    native.analyze.mockRejectedValueOnce("inventory:rules");
    act(()=>software().listAnalyze(demo));
  }else{
    await analyzeDemo();
    native.dryRun.mockRejectedValueOnce("inventory:rules");
    act(()=>software().onDryRun());
  }
  const initial=i18n.t().inventoryRules;
  await waitFor(()=>expect(software().error).toBe(initial));
  fireEvent.click(screen.getByRole("button",{name:i18n.t().langToggle}));
  await waitFor(()=>expect(i18n.t().inventoryRules).not.toBe(initial));
  expect.soft(software().error).toBe(i18n.t().inventoryRules);
  expect(native.analyze).toHaveBeenCalledOnce();
  expect(native.dryRun).toHaveBeenCalledTimes(Number(mode==="preview"));
  expect(native.fullCleanup).not.toHaveBeenCalled();
});

it.each(["boot","refresh"])("retranslates a retained inventory failure from %s without retrying", async mode=>{
  if(mode==="boot")native.listApps.mockRejectedValueOnce("inventory:rules");
  await mount();
  if(mode==="refresh"){
    native.listApps.mockRejectedValueOnce(new Error("inventory:rules"));
    await act(async()=>software().refreshInventory?.());
  }
  const reads=native.listApps.mock.calls.length;
  const previous=i18n.t().inventoryRules;
  expect(software().error).toBe(previous);
  fireEvent.click(screen.getByRole("button",{name:i18n.t().langToggle}));
  await waitFor(()=>expect(i18n.t().inventoryRules).not.toBe(previous));
  expect.soft(software().error).toBe(i18n.t().inventoryRules);
  expect(native.listApps).toHaveBeenCalledTimes(reads);
  await act(async()=>software().refreshInventory?.());
  expect(software().error).toBeNull();
});

it("counts visible installations after rule changes and keeps an unavailable total unknown", async ()=>{
  vi.mocked((await import("../lib/api")).api.loadIgnore).mockResolvedValueOnce({names:[other.name],publishers:[],paths:[]});
  await mount();
  await waitFor(()=>expect(software().apps).toHaveLength(1));
  expect(screen.getByText(i18n.t().installedCount(1))).toBeTruthy();
  native.listApps.mockRejectedValueOnce("read failed");
  await act(async()=>software().refreshInventory?.());
  expect(software().inventoryIncomplete).toBe(true);
  expect(screen.queryByText(i18n.t().installedCount(1))).toBeNull();
  await act(async()=>software().refreshInventory?.());
  expect(screen.getByText(i18n.t().installedCount(1))).toBeTruthy();
  expect(software().error).toBeNull();
});

it("does not reveal the latest history name before the ignore rules arrive", async()=>{
  saveLaunchPage("home");
  let finish!:(rules:{names:string[];publishers:string[]})=>void;
  vi.mocked((await import("../lib/api")).api.loadIgnore).mockReturnValueOnce(new Promise(resolve=>{finish=resolve;}));
  native.history.mockResolvedValue([{id:"record",app_name:demo.name,deleted:1,failed:0,skipped:0}]);
  render(<App/>);
  await screen.findByText(i18n.t().homeCleanupCounts(1,0,0));
  expect(screen.queryByText(demo.name)).toBeNull();
  await act(async()=>finish({names:[demo.name],publishers:[]}));
  expect(screen.queryByText(demo.name)).toBeNull();
  expect(screen.getByText(i18n.t().backendAppIgnored)).toBeTruthy();
});

it("refreshes an initially filtered inventory after the first rule read fails and removal succeeds",async()=>{
  vi.mocked((await import("../lib/api")).api.loadIgnore).mockRejectedValueOnce(new Error("read unavailable"));
  native.listApps.mockResolvedValueOnce(inventory(other));
  await mount();
  expect(software().apps).toHaveLength(1);
  await nav("more");
  await act(async()=>more().onIgnoreListsChange?.({names:[],publishers:[],paths:[]}));
  await nav("software");
  await waitFor(()=>expect(software().apps).toHaveLength(2));
  expect(native.listApps).toHaveBeenCalledTimes(2);
});

it.each(["variable","variableRule","short"])("uses native visibility for retained results and review receipts (%s)",async mode=>{
  const location=mode==="variable"?"%APPS%\\Demo":mode==="short"?"C:\\APPFOL~1\\Demo":demo.install_location;
  const rule=mode==="variableRule"?"%APPS%\\Demo":mode==="short"?"C:\\App Folder":"C:\\Apps\\Demo";
  const target={...demo,name:"HiddenCaption",install_location:location};
  const data={...scan,app_name:target.name,app_key:appKey(target)};
  const completed={...report,app_name:target.name,app_key:appKey(target),backup_dir:"C:\\backup\\session",backup_verified:true};
  native.listApps.mockResolvedValueOnce(inventory(target)).mockResolvedValue(inventory());
  native.analyze.mockResolvedValueOnce(data);
  native.fullCleanup.mockResolvedValueOnce(completed);
  native.requestConfirmEx.mockResolvedValue({ok:true,checked:false});
  saveRescanAfterUninstall(false);
  let finish!:(flags:boolean[])=>void;
  native.ignoredPathFlags.mockImplementationOnce(()=>new Promise(resolve=>{finish=resolve;})).mockResolvedValue([false]);
  await mount();
  act(()=>software().listAnalyze(target));
  await waitFor(()=>expect(software().scan?.app_name).toBe(target.name));
  act(()=>software().onCleanup());
  await waitFor(()=>expect(software().uninstallReviews[0]?.receipt).toBe(42));
  await nav("more");
  const change=(paths:string[])=>act(()=>more().onIgnoreListsChange?.({paths,names:[],publishers:[]}));
  change([rule]);
  expect(more().lastReport?.app_name).toBe(i18n.t().backendAppIgnored);
  expect(native.ignoredPathFlags).toHaveBeenCalledWith([location],[rule]);
  await act(async()=>finish([true]));
  const visible=more().lastReport!;
  expect(visible.deleted).toBe(completed.deleted);
  const {recoveryFor}=await import("../lib/reportVisibility");
  expect(recoveryFor(visible)).toBe("session");
  const {buildAuditJson}=await import("../lib/exportAuditReport");
  const {buildHtmlReport}=await vi.importActual<typeof import("../lib/exportHtmlReport")>("../lib/exportHtmlReport");
  expect(JSON.stringify(buildAuditJson(visible,0,null))).not.toContain(target.name);
  expect(buildHtmlReport(visible,i18n.t())).not.toContain(target.name);
  await nav("software");
  expect(software().report?.app_name).toBe(i18n.t().backendAppIgnored);
  expect(software().uninstallReviews).toHaveLength(0);
  await nav("more");
  let stale!:(flags:boolean[])=>void;
  native.ignoredPathFlags.mockImplementationOnce(()=>new Promise(resolve=>{stale=resolve;}));
  change([rule+"Extra"]);
  expect(more().lastReport?.app_name).toBe(i18n.t().backendAppIgnored);
  change([]);
  await act(async()=>stale([true]));
  expect(more().lastReport?.app_name).toBe(target.name);
  change([rule+"Extra"]);
  await waitFor(()=>expect(more().lastReport?.app_name).toBe(target.name));
  await nav("software");
  expect(software().uninstallReviews[0]?.receipt).toBe(42);
  expect(native.fullCleanup).toHaveBeenCalledOnce();
});

it.each(["variable","short","rule"])("retires an existing scan when the native path decision hides its app (%s)",async mode=>{
  const target={...demo,install_location:mode==="variable"?"%APPS%\\Demo":mode==="short"?"C:\\APPFOL~1\\Demo":"C:\\Apps\\Demo"};
  const rule=mode==="rule"?"%APPS%\\Demo":mode==="short"?"C:\\App Folder":"C:\\Apps\\Demo";
  native.listApps.mockResolvedValueOnce(inventory(target)).mockResolvedValue(inventory());
  native.ignoredPathFlags.mockImplementation(async (paths:string[])=>paths.map(()=>true));
  await mount();
  act(()=>software().listAnalyze(target));
  await waitFor(()=>expect(software().scan).toEqual(scan));
  expect(software().selectedPaths.size).toBeGreaterThan(0);
  await nav("more");
  await act(async()=>more().onIgnoreListsChange?.({names:[],publishers:[],paths:[rule]}));
  await nav("software");
  expect(software().scan).toBeNull();
  expect(software().selectedPaths.size).toBe(0);
  act(()=>software().onCleanup());
  expect(native.fullCleanup).not.toHaveBeenCalled();
  await nav("more");
  await act(async()=>more().onIgnoreListsChange?.({names:[],publishers:[],paths:[]}));
  await nav("software");
  expect(software().scan).toBeNull();
  expect(software().selectedPaths.size).toBe(0);
});

it.each(["variable","short","rule"])("retires pending choices before a rule reversal when the native path decision hides its app (%s)",async mode=>{
  const target={...demo,install_location:mode==="variable"?"%APPS%\\Demo":mode==="short"?"C:\\APPFOL~1\\Demo":"C:\\Apps\\Demo"};
  const rule=mode==="rule"?"%APPS%\\Demo":mode==="short"?"C:\\App Folder":"C:\\Apps\\Demo";
  native.listApps.mockResolvedValueOnce(inventory(target)).mockResolvedValue(inventory());
  let finish!:()=>void;
  native.ignoredPathFlags.mockImplementation((paths:string[])=>new Promise(resolve=>{finish=()=>resolve(paths.map(()=>true));}));
  await mount();
  act(()=>software().listAnalyze(target));
  await waitFor(()=>expect(software().scan).toEqual(scan));
  expect(software().selectedPaths.size).toBeGreaterThan(0);
  await nav("more");
  await act(async()=>more().onIgnoreListsChange?.({names:[],publishers:[],paths:[rule]}));
  expect(native.ignoredPathFlags).toHaveBeenCalledOnce();
  await act(async()=>more().onIgnoreListsChange?.({names:[],publishers:[],paths:[]}));
  await act(async()=>finish());
  await nav("software");
  expect(software().scan).toBeNull();
  expect(software().selectedPaths.size).toBe(0);
  act(()=>software().onCleanup());
  expect(native.fullCleanup).not.toHaveBeenCalled();
});


it.each(["variable","short","direct","neighbor"])("preserves manual mode during native filtering %s",async mode=>{
 const target={...demo,install_location:"D:\\Fixture"};
 const path=mode==="variable"?"%ProgramFiles%\\Common Files\\Demo":mode==="short"?"C:\\PROGRA~1\\COMMON~1\\Demo":mode==="direct"?"C:\\Program Files\\Common Files\\Demo":"C:\\Program Files\\Common Files Plus\\Demo";
 const data={...scan,items:[{...scan.items[0]!,path}, {...scan.items[0]!,path:"D:\\Fixture\\Cache"}]};
 native.analyze.mockResolvedValueOnce(data);native.listApps.mockResolvedValue(inventory(target));
 native.ignoredPathFlags.mockResolvedValue([true]);
 await mount();
 act(()=>software().listAnalyze(target));
 await waitFor(()=>expect(software().scan).toEqual(data));
 act(()=>software().setUseOfficial(false));
 await nav("more");
 await act(async()=>more().onIgnoreListsChange?.({names:[],publishers:[],paths:["C:\\Program Files\\Common Files"]}));
 await nav("software");
 expect(software().scan?.items.length).toBe(mode==="neighbor"?2:1);
 expect(software().useOfficial).toBe(false);
 expect(native.fullCleanup).not.toHaveBeenCalled();
 act(()=>software().setSelectedPaths(new Set([cleanupItemKey(data.items[1]!)])));
 native.requestConfirmEx.mockResolvedValue({ok:true,checked:false});
 act(()=>software().onCleanup());
 await waitFor(()=>expect(native.fullCleanup).toHaveBeenCalledOnce());
 expect(native.fullCleanup.mock.calls[0]?.[2]).toMatchObject({skip_official_uninstall:true,cleanup_source:"force"});
 expect(native.officialUninstall).not.toHaveBeenCalled();
});
it("rechecks variable installation paths natively on a new path rule", async()=>{
  const neighbor={...other,install_location:"C:\\Apps\\DemoLite"};
  const variable={...demo, install_location:"%APPS%\\Demo"};
  native.listApps.mockResolvedValueOnce(inventory(variable,neighbor));
  await mount();
  await nav("more");
  let finish!:(value:InstalledAppsSnapshot)=>void;
  native.listApps.mockReturnValueOnce(new Promise(resolve=>{finish=resolve;}));
  act(()=>more().onIgnoreListsChange?.({names:[],publishers:[],paths:["C:\\Apps\\Demo"]}));
  expect(native.listApps).toHaveBeenCalledTimes(2);
  await nav("software");
  expect(software().apps).not.toContainEqual(variable);
  await act(async()=>finish(inventory(neighbor)));
  expect(software().apps).toEqual([neighbor]);
  expect(software().inventoryIncomplete).toBe(false);
});

it("restores omitted rows after removing a rule and ignores stale reads without clearing another error", async()=>{
  vi.mocked((await import("../lib/api")).api.loadIgnore).mockResolvedValueOnce({names:[demo.name],publishers:[]});
  native.listApps.mockResolvedValueOnce(inventory(other));
  await mount();
  expect(software().apps).toHaveLength(1);
  await nav("more");
  let reject!:(e:string)=>void;
  native.listApps.mockReturnValueOnce(new Promise((_,fail)=>{reject=fail;}));
  act(()=>more().onIgnoreListsChange?.({names:[],publishers:[],paths:[]}));
  expect(native.listApps).toHaveBeenCalledTimes(2);
  await nav("software");
  act(()=>software().setError("unrelated"));
  await act(async()=>software().refreshInventory?.());
  await act(async()=>reject("stale"));
  expect(software().inventoryIncomplete).toBe(false);
  expect(software().apps).toHaveLength(2);
  expect(software().error).toBe("unrelated");
});

it("returns only to a live report matching the persisted operation, never a namesake",async()=>{
  const L=i18n.t();
  const latest={...report, id:"saved", created_at:"1700000000"};
  native.history.mockResolvedValue([latest]);
  native.activeReportHistoryId.mockResolvedValue("saved");
  await mount();
  act(()=>software().setReport({...report, report_id:"ephemeral"}));
  const home=()=>fireEvent.click(screen.getByRole("button",{name:L.navHome}));
  home();
  fireEvent.click(await screen.findByText(L.homeSeeDetails));
  const link=await screen.findByRole("button",{name:L.resumeReport});
  native.activeReportHistoryId.mockResolvedValueOnce(null);
  fireEvent.click(link);
  await waitFor(()=>expect(screen.queryByText(L.resumeReport)).toBeNull());
  expect(screen.queryByTestId("software")).toBeNull();
  await nav("software");
  native.activeReportHistoryId.mockResolvedValueOnce("different");
  home();
  await screen.findByText(L.savedReportOnly);
  expect(screen.queryByText(L.resumeReport)).toBeNull();
  await nav("software");
  home();
  fireEvent.click(await screen.findByText(L.homeSeeDetails));
  fireEvent.click(await screen.findByRole("button",{name:L.resumeReport}));
  await screen.findByTestId("software");
  expect(software().report).toMatchObject({ report_id:"ephemeral" });
  act(()=>software().setReport(null));
  home();
  await screen.findByText(L.savedReportOnly);
  expect(screen.queryByText(L.resumeReport)).toBeNull();
  expect(native.fullCleanup).not.toHaveBeenCalled();
  expect(native.officialUninstall).not.toHaveBeenCalled();
});

it("returns to each shortcut owner and follows the inventory link without launching a cleanup",async()=>{
  const L=i18n.t();
  await mount();
  const visit = async (name:string, open:()=>void) => {
    act(open);
    const dialog = await screen.findByRole("dialog",{name});
    fireEvent.keyDown(dialog,{key:"Escape"});
    await waitFor(()=>expect(screen.queryByRole("dialog",{name})).toBeNull());
  };
  await visit(L.folderInspectTitle,()=>software().onInspectFolder!());
  await visit(L.inventoryTitle,()=>software().onShowInventory!());
  act(()=>software().onOpenMonitor!());
  await screen.findByTestId("more");
  expect(more().toolRequest?.tool).toBe("monitor");
  act(()=>more().onToolRequestHandled!(more().toolRequest!));
  await visit(L.windowIdentify,()=>more().onShortcut!("inspector"));
  await visit(L.folderInspectTitle,()=>more().onShortcut!("inspect"));
  await visit(L.homePending,()=>more().onShortcut!("pending"));
  act(()=>more().onShortcut!("inventory"));
  const inventory=await screen.findByRole("dialog",{name:L.inventoryTitle});
  fireEvent.click(await within(inventory).findByRole("button",{name:new RegExp(L.inventoryOrphans)}));
  await screen.findByTestId("orphans");
  expect(native.officialUninstall).not.toHaveBeenCalled();
  expect(native.fullCleanup).not.toHaveBeenCalled();
});

it("guides the first uninstall without starting a write", async () => {
  const L = i18n.t();
  await mount();
  await analyzeDemo();
  await nav("more");
  act(() => more().onReopenOnboarding?.());
  fireEvent.click(screen.getByRole("button", { name: L.guideStart }));
  await screen.findByText(L.guideChoose);
  expect(software().scan).toBeNull();
  await analyzeDemo();
  await screen.findByText(L.guideConfirm);
  await nav("more");
  fireEvent.click(screen.getByRole("button", { name: L.guideReturn }));
  await screen.findByTestId("software");
  act(() => software().setReport(report));
  await screen.findByText(L.guideResult);
  fireEvent.click(screen.getByRole("button", { name: L.guideFinish }));
  expect(screen.queryByText(L.guideTitle)).toBeNull();
  expect(native.officialUninstall).not.toHaveBeenCalled();
  expect(native.fullCleanup).not.toHaveBeenCalled();
});

it("routes the remaining home choices and dismisses pending work", async () => {
  const L = i18n.t();
  saveLaunchPage("home");
  render(<App />);
  const goHome = () => fireEvent.click(screen.getByRole("button", { name: L.navHome }));
  fireEvent.click(await within(screen.getByRole("main")).findByRole("button", { name: L.homeUninstall }));
  await screen.findByTestId("software");
  goHome();
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: L.homeLargeFolders }));
    await vi.dynamicImportSettled();
  });
  const radar = await screen.findByRole("dialog", { name: L.diskRadarShortcut });
  fireEvent.keyDown(radar, { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("dialog", { name: L.diskRadarShortcut })).toBeNull());
  fireEvent.click(screen.getByRole("button", { name: L.homeLooseEnds }));
  await screen.findByTestId("orphans");
  goHome();
  fireEvent.click(screen.getByRole("button", { name: L.homeOpenPending }));
  const pending = await screen.findByRole("dialog", { name: L.homePending });
  await within(pending).findByText(L.pendingNoneOther);
  fireEvent.click(within(pending).getByRole("button", { name: L.pendingClose }));
  fireEvent.click(screen.getByRole("button", { name: L.homeShowHistory }));
  await screen.findByTestId("more");
  expect(more().toolRequest).toEqual({ tool: "history" });
});

it("shows actionable local backup and migration reminders in the global pending dialog", async () => {
  const L = i18n.t();
  native.backupSessions.mockResolvedValue([
    { name: "Soon", sealed: true, status: "pending_verification", expires_at_unix: Date.now() / 1000 + 3600 },
    { name: "Later", sealed: true, status: "pending_verification", expires_at_unix: Date.now() / 1000 + 172800 },
  ]);
  const move = { source: "C:\\fixture", target: "D:\\fixture", state: "cutover" };
  const legacy = { source: "E:\\legacy", target: "F:\\old-copy", state: "inconsistent", manual_only: true };
  native.pendingMigrations.mockResolvedValue({ entries: [move, legacy], incomplete: true });
  render(<App />);
  await screen.findByTestId("software");
  fireEvent.click(screen.getByRole("button", { name: L.homePending }));
  const dialog = await screen.findByRole("dialog", { name: L.homePending });
  expect(await within(dialog).findByText(L.pendingExpiringBackup(1))).toBeTruthy();
  expect(within(dialog).getByText(L.pendingSourcesIncomplete)).toBeTruthy();
  expect(within(dialog).getByText(L.pendingMoveManualVolume)).toBeTruthy();
  expect(within(dialog).getByText([legacy.source, legacy.target].join(" → "))).toBeTruthy();
  expect(within(dialog).queryByRole("button", { name: [L.pendingOpenMove, legacy.source].join(" ") })).toBeNull();
  fireEvent.click(within(dialog).getByRole("button", { name: `${L.pendingOpenMove} ${move.source}` }));
  await screen.findByTestId("more");
  expect(pages.more?.toolRequest).toMatchObject({ tool: "migrate", migration: { source: move.source, target: move.target } });
  expect(screen.queryByRole("dialog", { name: L.homePending })).toBeNull();
});

describe("App orchestration", () => {
  it.each(["ToolCache", "Installer", "Orphan"])("keeps a %s report local even with a matching display name", async source => {
    native.showRealSoftwarePage = true;
    await mount();
    await nav("more");
    act(() => more().onAiEnabledChange?.(true, modelSetup));
    await nav("software");
    act(() => software().setReport({...report, app_key:appKey({...demo,source, registry_key:""})}));
    for (const viaRecords of [false,true]) {
      if (viaRecords) {
        await nav("more");
        act(() => more().onOpenRecord!("report"));
        expect(more().area).toBe("records");
        act(() => more().onToolRequestHandled!(more().toolRequest!));
        await nav("software");
      }
      expect(screen.queryByRole("button",{name:i18n.t().aiReportSummary})).toBeNull();
      expect(screen.getByText(i18n.t().aiReportLocalOnly)).toBeTruthy();
      act(() => software().onRegenerateAiReport());
      expect(native.aiSummarizeReport).not.toHaveBeenCalled();
    }
  });
  it.each([
    ["zh", "en", "resolve"], ["zh", "en", "reject"],
    ["en", "zh", "resolve"], ["en", "zh", "reject"],
  ] as const)("regenerates the real report after %s to %s and old %s without duplicate manual requests", async (from, to, outcome) => {
    native.showRealSoftwarePage = true;
    const requests: { resolve: (value: string) => void; reject: (error: Error) => void }[] = [];
    native.aiSummarizeReport.mockReset().mockImplementation(() => new Promise<string>((resolve, reject) => {
      requests.push({ resolve, reject });
    }));
    await mount();
    if (i18n.currentLang() !== from) fireEvent.click(screen.getByRole("button", { name: i18n.t().langToggle }));
    act(() => software().setReport(report));
    await nav("more");
    act(() => more().onAiEnabledChange?.(true, modelSetup));
    await nav("software");
    expect(requests).toHaveLength(0);
    expect(screen.getByText(/localhost:11434/)).toBeTruthy();
    expect(screen.getByText(i18n.t().aiScopeReport)).toBeTruthy();
    expect(screen.getByText(i18n.t().aiScopeNoPaths)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: i18n.t().aiReportSummary }));
    await waitFor(() => expect(requests).toHaveLength(1));
    expect(screen.getByRole<HTMLButtonElement>("button", { name: i18n.t().aiReportBusy }).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: i18n.t().langToggle }));
    expect(i18n.currentLang()).toBe(to);
    expect(requests).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: i18n.t().aiReportSummary }));
    await waitFor(() => expect(requests).toHaveLength(2));
    await act(async () => {
      if (outcome === "resolve") requests[0]!.resolve("old-language result");
      else requests[0]!.reject(new Error("old-language failure"));
    });
    expect(software().aiReportBusy).toBe(true);
    expect(software().aiReportNote).toBeNull();
    await act(async () => { requests[1]!.resolve("current-language result"); });
    expect(screen.getByText("current-language result")).toBeTruthy();
    const button = screen.getByRole<HTMLButtonElement>("button", { name: i18n.t().aiReportSummary });
    expect(button.disabled).toBe(false);
    const regenerate = software().onRegenerateAiReport;
    act(() => { fireEvent.click(button); regenerate(); });
    await waitFor(() => expect(requests).toHaveLength(3));
    await act(async () => { requests[2]!.resolve("manual result"); });
    expect(software().aiReportBusy).toBe(false);
    expect(screen.getByText("manual result")).toBeTruthy();
    expect(screen.queryByText("old-language result")).toBeNull();
  });

  it.each(["zh", "en"] as const)("keeps orphan results across navigation without showing another cleanup's details (%s)", async lang => {
    native.showRealOrphanPage = true;
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    const path = "C:\\Apps\\Reused";
    const orphanReport: FullCleanupReport = { ...report, app_name: "Orphans", app_key: undefined,
      uninstall_ok: false, uninstall_review: undefined, deleted: 0, skipped: 1, item_details: [
        { path, kind: "dir", status: "skipped", message: "orphan directory now has an installed owner; scan again" },
      ] };
    native.orphanScan.mockReset().mockResolvedValueOnce({
      items: [{ ...scan.items[0]!, path }], omitted: 0, cleanup_allowed: true, scope_revision: 73,
      completeness: { status: "complete", roots_scanned: 4, failed_roots: [] },
    }).mockResolvedValue({ items: [], omitted: 0, cleanup_allowed: true, scope_revision: 74,
      completeness: { status: "complete", roots_scanned: 4, failed_roots: [] } });
    native.fullCleanup.mockResolvedValueOnce(orphanReport);
    await mount();
    if (i18n.currentLang() !== lang) fireEvent.click(screen.getByRole("button", { name: i18n.t().langToggle }));
    await nav("orphans");
    fireEvent.click(await screen.findByRole("checkbox",{name:path}));
    fireEvent.click(await screen.findByRole("button", { name: `${i18n.t().cleanup} (1)` }));
    await screen.findByText(i18n.t().orphanScanEmpty);
    expect(screen.getByRole("region", { name: i18n.t().orphanCleanupResult })).toBeTruthy();
    await nav("software");
    expect(software().report).toEqual(orphanReport);
    act(() => software().setReport({ ...report, app_name: "Other", item_details: [
      { path: "C:\\Apps\\Other", kind: "dir", status: "deleted", message: "" },
    ] }));
    fireEvent.click(screen.getByRole("button", { name: i18n.t().langToggle }));
    await nav("orphans");
    const result = screen.getByRole("region", { name: i18n.t().orphanCleanupResult });
    fireEvent.click(within(result).getByText(`${i18n.t().reportSkipped} · 1`, { selector: "summary" }));
    expect(within(result).getByText(path)).toBeTruthy();
    expect(within(result).getByText(i18n.t().backendOrphanOwnerChanged)).toBeTruthy();
    expect(within(result).queryByText("C:\\Apps\\Other")).toBeNull();
    expect(screen.queryByRole("checkbox", { name: path })).toBeNull();
    expect(native.fullCleanup).toHaveBeenCalledOnce();
    expect(native.orphanScan).toHaveBeenCalledTimes(3);
  });

  it("shows readable apps during a partial inventory and clears the notice on retry", async () => {
    native.showRealSoftwarePage = true;
    native.listApps.mockResolvedValueOnce({
      apps: [demo],
      completeness: { status: "partial", roots_scanned: 3, failed_roots: ["HKCU"] },
    } satisfies InstalledAppsSnapshot);
    await mount();
    expect(software().apps).toEqual([demo]);
    expect(screen.getByText(i18n.t().appInventoryPartial)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: i18n.t().retry }));
    await waitFor(() => expect(screen.queryByText(i18n.t().appInventoryPartial)).toBeNull());
    expect(software().apps).toEqual([demo, other]);
  });

  it.each(["complete", "partial", "unknown"] as const)("shows orphan completeness from IPC in software checkup (%s)", async (status) => {
    native.showRealSoftwarePage = true;
    const items = scan.items;
    native.orphanScan.mockResolvedValueOnce(status === "unknown" ? items : {
      items,
      omitted: 0,
      completeness: {
        status,
        roots_scanned: 3,
        failed_roots: status === "partial" ? ["inventory:HKCU"] : [],
      },
    });
    await mount();
    act(() => software().setCheckupOpen(true));
    const dialog = within(screen.getByRole("dialog", { name: i18n.t().checkupTitle }));
    fireEvent.click(dialog.getByRole("button", { name: i18n.t().checkupRunOrphan }));

    await waitFor(() => expect(software().checkupOrphanCount).toBe(1));
    const row = dialog.getByText(i18n.t().checkupStepOrphan).parentElement;
    expect(row?.textContent).toContain(status === "complete" ? "✓" : "○");
    expect(row?.textContent).toContain(status === "complete" ? "1" : status === "partial" ? "1+" : "—");
    expect(Boolean(dialog.queryByText(i18n.t().checkupOrphanFound(1)))).toBe(status === "complete");
    if (status === "partial") expect(dialog.getByText("inventory:HKCU")).toBeTruthy();
    if (status === "unknown") expect(dialog.getByText(i18n.t().scanCompletenessUnknown)).toBeTruthy();
  });

  it("reopens the safety card on More instead of only setting hidden state", async () => {
    await mount();
    await nav("more");
    expect(screen.queryByRole("region", { name: i18n.t().onboardingTitle })).toBeNull();
    act(() => more().onReopenOnboarding?.());
    const guide = screen.getByRole("region", { name: i18n.t().onboardingTitle });
    expect(within(guide).getByText(i18n.t().introGuide)).toBeTruthy();
    expect(within(guide).getByText(i18n.t().onboardingPoint2)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: i18n.t().onboardingDismiss }));
    expect(screen.queryByRole("region", { name: i18n.t().onboardingTitle })).toBeNull();
  });

  it("clears old report notes and rejects verification belonging to another report", async () => {
    saveRescanAfterUninstall(false);
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    await mount();
    await nav("more");
    act(() => more().onAiEnabledChange?.(true, modelSetup));
    await nav("software");
    await analyzeDemo();
    native.aiSummarizeReport.mockResolvedValueOnce("Previous summary");
    act(() => software().onCleanup());
    await waitFor(() => expect(software().report).not.toBeNull());
    expect(software().aiReportNote).toBeNull();
    act(() => software().onRegenerateAiReport());
    await waitFor(() => expect(software().aiReportNote).toBe("Previous summary"));
    await analyzeDemo();
    let resolveVerify!: (rows: { row: number; state: string }[]) => void;
    native.fullCleanup.mockResolvedValueOnce({...report,report_id:"current-test-report",item_details:[
      {path:"old-path",kind:"file",status:"deleted",message:""},
    ]});
    native.verifyCleanupReport.mockReturnValueOnce(new Promise(resolve => { resolveVerify = resolve; }));
    act(() => software().onCleanup());
    await waitFor(() => expect(native.verifyCleanupReport).toHaveBeenCalledWith("current-test-report",[0],expect.any(Number)));
    await nav("more");
    act(() => more().onLastReport?.({ ...report, app_name: "New tool report" }));
    await act(async () => resolveVerify([{ row: 0, state: "present" }]));
    await nav("software");
    expect(software().aiReportNote).toBeNull();
    expect(software().report?.app_name).toBe("New tool report");
  });

  it("rescans from the report without preselecting new findings", async () => {
    saveRescanAfterUninstall(false);
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    await mount();
    await analyzeDemo();
    act(() => software().onCleanup());
    await waitFor(() => expect(software().report).not.toBeNull());
    // Cleanup clears the prior selection; the rescan must not repopulate it.
    expect(software().selectedPaths.size).toBe(0);
    act(() => software().listAnalyze(demo, { afterCleanup: true, uninstallReview: 42 }));
    await waitFor(() => expect(native.analyze).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(software().residualFromUninstall).toBe(true));
    expect(software().selectedPaths.size).toBe(0);
    expect(software().report).not.toBeNull();
  });

  it("discards the dry-run preview on rescan without marking the app uninstalled", async () => {
    saveRescanAfterUninstall(false);
    await mount();
    await analyzeDemo();
    act(() => software().onDryRun());
    await waitFor(() => expect(software().report?.dry_run).toBe(true));
    act(() => software().listAnalyze(demo, { keepReport: true }));
    await waitFor(() => expect(native.analyze).toHaveBeenCalledTimes(2));
    expect(software().residualFromUninstall).toBe(false);
    expect(software().selectedPaths.size).toBe(0);
    expect(software().report).toBeNull();
  });

  it("hides an old or late cleanup preview after the selected action changes", async () => {
    const directory = scan.items[0]!;
    const path = { ...directory, kind: "path" as const };
    native.analyze.mockResolvedValue({ ...scan, items: [directory, path] });
    let finish!: (preview: CleanupReport) => void;
    native.dryRun.mockReturnValueOnce(new Promise<CleanupReport>(resolve => { finish = resolve; }));
    await mount();
    act(() => software().listAnalyze(demo));
    await waitFor(() => expect(software().scan?.items).toHaveLength(2));
    act(() => software().setSelectedPaths(new Set([cleanupItemKey(directory)])));
    act(() => software().onDryRun());
    expect(native.dryRun).toHaveBeenLastCalledWith(demo, [directory], expect.anything());

    act(() => software().setSelectedPaths(new Set([cleanupItemKey(path)])));
    await act(async () => { finish(dryReport); });
    expect(software().report).toBeNull();
    act(() => software().onDryRun());
    await waitFor(() => expect(software().report).toEqual(dryReport));
    expect(native.dryRun).toHaveBeenLastCalledWith(demo, [path], expect.anything());
    act(() => software().setSelectedPaths(new Set([cleanupItemKey(directory)])));
    expect(software().report).toBeNull();
  });

  it("matches full path boundaries in pending and drag entry points", async () => {
    const adjacent = { ...other, install_location: `${demo.install_location}Bar` };
    const nested = { ...other, name: "Nested", install_location: `${demo.install_location}\\Nested` };
    expect(appForPath([demo, adjacent], `${adjacent.install_location}\\file.exe`)).toEqual(adjacent);
    expect(appForPath([demo, nested], `${nested.install_location}\\file.exe`)).toEqual(nested);
    expect(appForPath([demo, { ...other, install_location: demo.install_location }], demo.install_location)).toBeNull();
    expect(appForPath([demo], "C:\\Apps")).toBeNull();
    native.listApps.mockResolvedValue(inventory(demo, adjacent));
    native.takePendingAnalyze.mockResolvedValueOnce(`${demo.install_location}Extra/app.exe`);
    await mount();
    await waitFor(() => expect(native.takePendingAnalyze).toHaveBeenCalled());
    expect(native.analyze).not.toHaveBeenCalled();
    await waitFor(() => expect(native.drag).toBeTruthy());
    act(() => native.drag!({ payload: { type: "drop", paths: ["C:\\Apps"] } }));
    expect(native.analyze).not.toHaveBeenCalled();
    const L = i18n.t();
    const inspector = await screen.findByRole("dialog", { name: L.folderInspectTitle });
    expect(within(inspector).getByRole<HTMLInputElement>("textbox", { name: L.folderInspectPath }).value).toBe("C:\\Apps");
    fireEvent.click(within(inspector).getByRole("button", { name: L.returnSoftwareList }));
    act(() => native.drag!({ payload: { type: "drop", paths: [`${adjacent.install_location}/app.exe`] } }));
    await waitFor(() => expect(native.analyze).toHaveBeenCalledWith(adjacent, expect.any(Number)));
  });

  it("does not replace the cache preview with a native drop until cleanup has settled", async () => {
    const path = "C:\\Windows\\Temp";
    const row = { path, name: "Temp", parent: "C:\\Windows", size_kb: 100 };
    const cache = { path, reason: "win_temp", size_kb: 100, deletable: true, size_capped: false, block_reason: null };
    localStorage.setItem(DISK_RADAR_SNAPSHOT_KEY, JSON.stringify(snapshotDiskRadar("test-volume", "system:v1", [row])));
    native.listLocalDrives.mockResolvedValue([{ letter: "C", is_system: true, total_gb: 10, free_gb: 1 }]);
    native.diskRadarVolumeId.mockResolvedValue("test-volume");
    native.listTopDirSizes.mockResolvedValue([{ ...row, size_kb: 200 }]);
    native.regenerableLayouts.mockResolvedValue({ items: [cache], omitted: 0, rules_stamp: "revision" });
    native.requestConfirmEx.mockResolvedValueOnce({ ok: true, checked: false });
    let finish!: (report: { cleaned: string[]; skipped: []; reclaimed_kb: null }) => void;
    native.deleteRegenerableLayouts.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
    await mount();
    const L = i18n.t();
    act(() => software().onOpenRadar!());
    fireEvent.click(await screen.findByRole("button", { name: `${L.diskRadarInspectGrowth}: ${path}` }));
    fireEvent.click(await screen.findByRole("button", { name: L.diskRadarCacheOpen }));
    const preview = within(screen.getByRole("dialog", { name: L.regenTitle }));
    fireEvent.click(await preview.findByRole("checkbox", { name: path }));
    fireEvent.click(preview.getByRole("button", { name: L.regenClean }));
    await waitFor(() => expect(native.deleteRegenerableLayouts).toHaveBeenCalledExactlyOnceWith([path], "revision"));
    await waitFor(() => expect(native.drag).toBeTruthy());
    const nextPath = "C:\\Dropped";
    const drop = () => native.drag!({ payload: { type: "drop", paths: [nextPath] } });
    act(drop);
    expect(screen.getByRole("dialog", { name: L.regenTitle })).toBeTruthy();
    await act(async () => { finish({ cleaned: [path], skipped: [], reclaimed_kb: null }); });
    act(drop);
    const inspector = await screen.findByRole("dialog", { name: L.folderInspectTitle });
    expect(within(inspector).getByRole<HTMLInputElement>("textbox", { name: L.folderInspectPath }).value).toBe(nextPath);
  });

  it("uses the active sidebar entry to return to its own root", async () => {
    await mount();
    await act(async () => { software().selectApp(demo); });
    expect(software().selected).toBe(demo);
    await nav("software");
    expect(software().selected).toBeNull();
    await nav("more");
    expect(native.returnToToolRoot).not.toHaveBeenCalled();
    await nav("more");
    expect(native.returnToToolRoot).toHaveBeenCalledOnce();
    fireEvent.click(screen.getByRole("button", { name: i18n.t().moreSectionHelp }));
    await waitFor(() => expect(more().settingsOnly).toBe(true));
    fireEvent.click(screen.getByRole("button", { name: i18n.t().moreSectionHelp }));
    expect(native.returnToToolRoot).toHaveBeenCalledTimes(2);
  });

  it("applies saved AI state and removed ignore rules immediately across pages", async () => {
    await mount();
    act(() => software().listIgnorePublisher(demo));
    await waitFor(() => expect(software().filtered).not.toContainEqual(demo));
    await nav("more");
    act(() => {
      more().onAiEnabledChange?.(true, modelSetup);
      more().onIgnoreListsChange?.({ publishers: [], names: [] });
    });
    await nav("software");
    expect(software().aiEnabled).toBe(true);
    expect(software().filtered).toContainEqual(demo);
    await nav("more");
    act(() => more().onAiEnabledChange?.(false, {...modelSetup,enabled:false,ready:false}));
    await nav("software");
    expect(software().aiEnabled).toBe(false);
  });

  it("boots, filters categories and toggles multi selection through page callbacks", async () => {
    await mount();
    expect(software().apps).toEqual([demo, other]);
    // The admin chip asks for consent (same dialog as the manage pages)
    // before firing UAC and relaunching.
    native.requestConfirm.mockResolvedValueOnce(true);
    fireEvent.click(screen.getByRole("button", { name: i18n.t().nonAdmin }));
    await waitFor(() => expect(native.elevateRestart).toHaveBeenCalledTimes(1));
    act(() => software().onCategory("store"));
    expect(localStorage.getItem("remova_cat")).toBe("store");
    expect(software().filtered).toEqual([]);
    act(() => { software().onCategory("all"); software().toggleMulti(appKey(demo)); });
    expect(software().multi).toEqual(new Set([appKey(demo)]));
    act(() => software().toggleMulti(appKey(demo)));
    expect(software().multi.size).toBe(0);
  });

  it("loads saved language once and keeps it when the theme changes", async () => {
    localStorage.setItem("remova_lang", "en");
    const load = vi.spyOn(i18n, "loadLang");
    await mount();
    expect(i18n.currentLang()).toBe("en");
    const before = document.documentElement.dataset.theme;
    fireEvent.click(screen.getByRole("button", { name: i18n.t().themeDark }));
    expect(document.documentElement.dataset.theme).not.toBe(before);
    expect(screen.getByRole("button", { name: i18n.t().themeDark }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("button", { name: i18n.t().themeSystem }).getAttribute("aria-pressed")).toBe("false");
    expect(load).toHaveBeenCalledTimes(1);
    expect(i18n.currentLang()).toBe("en");
    fireEvent.click(screen.getByRole("button", { name: i18n.t().langToggle }));
    expect(i18n.currentLang()).toBe("zh");
    expect(screen.getByRole("heading", { name: i18n.t().navSoftware })).toBeTruthy();
  });

  it("routes all lazy pages, shares errors and preserves the latest full report", async () => {
    await mount();
    for (const tab of ["startup", "services", "tasks"] as const) {
      await nav(tab);
      expect(pages.manage?.tab).toBe(tab);
      act(() => pages.manage!.onError?.("manage:broken"));
      expect(screen.getByText("manage:broken")).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: i18n.t().errorDismiss }));
      expect(screen.queryByText("manage:broken")).toBeNull();
    }
    await nav("orphans");
    act(() => pages.orphan!.onLastReport?.(report));
    await nav("more");
    expect(more().lastReport).toEqual(report);
    await act(async () => { more().onExportReport(); });
    expect(native.requestConfirm).toHaveBeenLastCalledWith(expect.objectContaining({ message: i18n.t().exportReportPrivacy }));
    expect(exportHtmlReport).not.toHaveBeenCalled();
    native.requestConfirm.mockResolvedValueOnce(true);
    await act(async () => { more().onExportReport(); });
    expect(exportHtmlReport).toHaveBeenCalledExactlyOnceWith(report, i18n.t());
    act(() => more().onCloseModeChange("quit"));
    expect(more().closeMode).toBe("quit");
    act(() => more().onLastReport?.({ ...report, deleted: 2 }));
    expect(more().lastReport?.deleted).toBe(2);
    act(() => more().onError("tools:broken"));
    expect(screen.getByText("tools:broken")).toBeTruthy();
    act(() => more().onGoSoftware());
    await screen.findByTestId("software");
    expect(software().error).toBe("tools:broken");
  });

  it("does not export without a report and wires manual update checks", async () => {
    await mount();
    await nav("more");
    await act(async () => { more().onExportReport(); });
    expect(exportHtmlReport).not.toHaveBeenCalled();
    // A failed check surfaces the localized reason only — it must not
    // auto-open the browser (the download CTA is the manual path).
    act(() => more().onCheckUpdate());
    await waitFor(() => expect(native.checkLatestRelease.mock.calls.length).toBeGreaterThanOrEqual(2));
    expect(native.openPath).not.toHaveBeenCalled();
  });

  it("guards list and bucket analysis while scanning, then drills only into matching scans", async () => {
    let finish!: (value: ScanResult) => void;
    native.analyze.mockReturnValueOnce(new Promise<ScanResult>((resolve) => { finish = resolve; }));
    await mount();
    act(() => software().selectApp(demo));
    act(() => detail().onDrillDown?.("registry"));
    expect(software().scanning).toBe(true);
    act(() => { software().listAnalyze(other); detail().onDrillDown?.("registry"); });
    await waitFor(() => expect(native.analyze).toHaveBeenCalledTimes(1));
    await act(async () => { finish(scan); });
    expect(software().kindFilter).toBeNull();
    act(() => detail().onDrillDown?.("registry"));
    expect(software().kindFilter).toBe("registry");
    act(() => software().selectApp(other));
    act(() => detail().onDrillDown?.("programFiles"));
    await waitFor(() => expect(native.analyze).toHaveBeenLastCalledWith(other, 1));
    act(() => detail().onClose?.());
    expect(software().selected).toBeNull();
    expect(screen.queryByTestId("detail")).toBeNull();
  });

  it("keeps search and sorting across preview return and refresh while clearing scan authorization", async () => {
    await mount();
    await analyzeDemo();
    act(() => {
      software().onQuery("Demo");
      software().sortBy("name");
      software().setUseOfficial(false);
      software().setEvidence("shared");
      software().setAiRisk("high");
      software().setAiReportNote("old");
      software().setSelectedPaths(new Set([cleanupItemKey(scan.items[0]!)]));
      software().setKindFilter("registry");
      software().setRiskFilter("keep");
      software().setShowBatchSummary(true);
    });
    native.listApps.mockRejectedValueOnce("refresh:broken");
    act(() => software().onBack());
    await waitFor(() => expect(software().error).toContain("refresh:broken"));
 // Returning to the list keeps the drawer selection, but resets the preview.
    expect(software()).toMatchObject({ selected: demo, scan: null, report: null,
      q: "Demo", sortCol: "name", sortDesc: false,
      useOfficial: true, residualFromUninstall: false, evidence: null, aiRisk: null,
      aiReportNote: null, kindFilter: null, riskFilter: null, showBatchSummary: false });
    expect(software().selectedPaths.size).toBe(0);
    await analyzeDemo();
    act(() => software().onBack());
    await waitFor(() => expect(native.listApps).toHaveBeenCalledTimes(3));
    expect(software()).toMatchObject({ q: "Demo", sortCol: "name", sortDesc: false, scan: null });
    expect(software().selectedPaths.size).toBe(0);
  });

  it("warns before unload only while dry-run is active and removes the listener on unmount", async () => {
    let finish!: (value: CleanupReport) => void;
    native.dryRun.mockReturnValueOnce(new Promise<CleanupReport>((resolve) => { finish = resolve; }));
    const view = await mount();
    await analyzeDemo();
    const unload = () => {
      const event = new Event("beforeunload", { cancelable: true });
      window.dispatchEvent(event);
      return event.defaultPrevented;
    };
    expect(unload()).toBe(false);
    act(() => software().onDryRun());
    expect(software().dryRunning).toBe(true);
    expect(unload()).toBe(true);
    await act(async () => { finish(dryReport); });
    expect(unload()).toBe(false);
    const remove = vi.spyOn(window, "removeEventListener");
    view.unmount();
    expect(remove).toHaveBeenCalledWith("beforeunload", expect.any(Function));
  });

  it("offers cancellation only for the active write and sends its exact operation ID", async () => {
    native.showRealSoftwarePage = true;
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    native.beginCleanupOperation.mockResolvedValueOnce(71).mockResolvedValueOnce(72);
    saveRescanAfterUninstall(false);
    let finishPreview!: (value: CleanupReport) => void;
    let finishWrite!: (value: FullCleanupReport) => void;
    let finishNext!: (value: FullCleanupReport) => void;
    native.dryRun.mockReturnValueOnce(new Promise(resolve => { finishPreview = resolve; }));
    native.fullCleanup.mockReturnValueOnce(new Promise(resolve => { finishWrite = resolve; }))
      .mockReturnValueOnce(new Promise(resolve => { finishNext = resolve; }));

    await mount();
    await analyzeDemo();
    act(() => software().onDryRun());
    expect(screen.getByText(i18n.t().dryRunRunning)).toBeTruthy();
    expect(screen.queryByRole("button", { name: i18n.t().cancelCleanup })).toBeNull();
    await nav("more");
    await nav("software");
    expect(software().dryRunning).toBe(true);
    expect(software().onCancelCleanup).toBeUndefined();
    expect(native.beginCleanupOperation).not.toHaveBeenCalled();
    expect(native.cancelCleanup).not.toHaveBeenCalled();

    await act(async () => finishPreview(dryReport));
    act(() => software().onCleanup());
    const button = await screen.findByRole("button", { name: i18n.t().cancelCleanup });
    expect(software().dryRunning).toBe(false);
    const oldCancel = software().onCancelCleanup!;
    fireEvent.click(button);
    expect(native.cancelCleanup).toHaveBeenCalledExactlyOnceWith(71);
    await act(async () => finishWrite(report));
    await waitFor(() => expect(software().busy).toBe(false));
    await analyzeDemo();
    act(() => software().onCleanup());
    await waitFor(() => expect(native.fullCleanup).toHaveBeenLastCalledWith(demo, scan.items, expect.anything(), 72));
    act(oldCancel);
    expect(native.cancelCleanup).toHaveBeenCalledTimes(1);
    fireEvent.click(await screen.findByRole("button", { name: i18n.t().cancelCleanup }));
    expect(native.cancelCleanup).toHaveBeenLastCalledWith(72);
    await act(async () => finishNext(report));
  });

  it("keeps a temporary final verification failure retryable without repeating the vendor uninstall", async () => {
    native.showRealSoftwarePage = true;
    saveRescanAfterUninstall(false);
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    native.fullCleanup.mockResolvedValueOnce({ ...report, aborted: true, deleted: 0,
      uninstall_message: "uninstall review could not verify installation" })
      .mockResolvedValueOnce({ ...report, uninstall_ok: false, uninstall_message: "skipped" });
    await mount();
    await analyzeDemo();
    act(() => software().onCleanup());
    await waitFor(() => expect(software().uninstallReviews[0]).toMatchObject({ receipt: 42, rescan: { phase: "unverified" } }));
    expect(software().scan).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: i18n.t().reportRescanApp }));
    await waitFor(() => expect(software().scanning).toBe(false));
    await waitFor(() => expect(software().scan).not.toBeNull());
    act(() => software().setSelectedPaths(new Set(scan.items.map(cleanupItemKey))));
    act(() => software().onCleanup());
    await waitFor(() => expect(native.fullCleanup).toHaveBeenCalledTimes(2));
    expect(native.fullCleanup.mock.calls.map(call => call[2].skip_official_uninstall)).toEqual([false, true]);
    expect(native.fullCleanup.mock.calls[1]?.[2].uninstall_review).toBe(42);
  });

  for (const lang of ["zh","en"] as const) {
    it.each(["preview","complete","direct","normal"] as const)("keeps "+lang+" cleanup mode through a report rescan (%s)", async mode => {
      native.showRealSoftwarePage = true;
      saveRescanAfterUninstall(false);
      native.dryRun.mockResolvedValue({...dryReport, app_key:appKey(demo)});
      native.fullCleanup.mockResolvedValue({...report,uninstall_ok:false,uninstall_message:"skipped",uninstall_review:undefined});
      native.requestConfirmEx.mockResolvedValue({ok:true,checked:false});
      await mount();
      if(i18n.currentLang()!==lang) fireEvent.click(screen.getByRole("button",{name:i18n.t().langToggle}));
      if(mode==="direct"||mode==="normal") {
        await analyzeDemo();
        if(mode==="direct") act(()=>software().setUseOfficial(false));
      } else {
        act(()=>software().listForceClean(demo));
        await waitFor(()=>expect(software().scan?.forceOnly).toBe(true));
      }
      const select=()=>act(()=>software().setSelectedPaths(new Set(scan.items.map(cleanupItemKey))));
      select();
      if(mode==="complete") act(()=>software().onCleanup());
      else act(()=>software().onDryRun());
      const rescan=await screen.findByRole("button",{name:i18n.t().reportRescanApp});
      await waitFor(()=>expect(software().busy).toBe(false));
      fireEvent.click(rescan);
      await waitFor(()=>expect(native.analyze).toHaveBeenCalledTimes(2));
      await waitFor(()=>expect(software().scan).not.toBeNull());
      expect(software().selectedPaths.size).toBe(0);
      expect(software().useOfficial).toBe(mode==="normal");
      expect(!!software().scan?.forceOnly).toBe(mode!=="normal");
      select();
      native.requestConfirmEx.mockClear();
      native.fullCleanup.mockClear();
      act(()=>software().onCleanup());
      await waitFor(()=>expect(native.fullCleanup).toHaveBeenCalledOnce());
      expect(native.fullCleanup.mock.calls[0]![2]).toMatchObject({
        cleanup_source:mode==="normal"?"uninstall":"force", skip_official_uninstall:mode!=="normal"
      });
      if(mode!=="normal"){
        expect(native.requestConfirmEx).toHaveBeenCalledOnce();
        expect(native.requestConfirmEx.mock.calls[0]![0]).toMatchObject({title:i18n.t().forceClean});
        expect(native.requestConfirmEx.mock.calls[0]![0].holdMs).not.toBe(0);
      }
    });
  }

  for (const lang of ["zh","en"] as const) {
    it.each([true,false])("retires "+lang+" dry runs when the vendor choice changes (was %s)",async wasOfficial=>{
      native.showRealSoftwarePage=true;
      native.dryRun.mockResolvedValue({...dryReport,app_key:appKey(demo)});
      await mount();
      if(i18n.currentLang()!==lang) fireEvent.click(screen.getByRole("button",{name:i18n.t().langToggle}));
      await analyzeDemo();
      if(!wasOfficial) act(()=>software().setUseOfficial(false));
      act(()=>software().onDryRun());
      await screen.findByRole("button",{name:i18n.t().reportRescanApp});
      act(()=>software().setUseOfficial(!wasOfficial));
      expect(software().previewStale).toBe(true);
      expect(screen.queryByRole("button",{name:i18n.t().reportRescanApp})).toBeNull();
      act(()=>software().setUseOfficial(wasOfficial));
      expect(software().previewStale).toBe(true);
      expect(native.officialUninstall).not.toHaveBeenCalled();
      expect(native.fullCleanup).not.toHaveBeenCalled();
    });

    it("keeps the "+lang+" review receipt on preview rescan after the app leaves inventory",async()=>{
      native.showRealSoftwarePage=true;
      native.listApps.mockResolvedValueOnce(inventory(demo)).mockResolvedValue(inventory());
      native.requestConfirmEx.mockResolvedValue({ok:true,checked:true});
      native.dryRun.mockResolvedValue({...dryReport,app_key:appKey(demo)});
      await mount();
      if(i18n.currentLang()!==lang) fireEvent.click(screen.getByRole("button",{name:i18n.t().langToggle}));
      act(()=>software().listStartUninstall(demo));
      await waitFor(()=>expect(software().residualFromUninstall).toBe(true));
      await waitFor(()=>expect(software().busy).toBe(false));
      act(()=>software().onDryRun());
      const button=await screen.findByRole("button",{name:i18n.t().reportRescanApp});
      expect(native.dryRun.mock.calls[0]?.[2]?.uninstall_review).toBe(42);
      fireEvent.click(button);
      await waitFor(()=>expect(native.analyze).toHaveBeenCalledTimes(2));
      expect(native.analyze.mock.calls[1]?.[2]).toBe(42);
      await waitFor(()=>expect(software().residualFromUninstall).toBe(true));
      expect(software().selectedPaths.size).toBe(0);
      act(()=>software().setSelectedPaths(new Set(scan.items.map(cleanupItemKey))));
      act(()=>software().onCleanup());
      await waitFor(()=>expect(native.fullCleanup).toHaveBeenCalledOnce());
      expect(native.fullCleanup.mock.calls[0]?.[2]).toMatchObject({skip_official_uninstall:true,uninstall_review:42});
      expect(native.officialUninstall).toHaveBeenCalledOnce();
    });
  }

  it("only skips official uninstall explicitly and resets the choice on a new scan", async () => {
    saveRescanAfterUninstall(false);
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    await mount();
    await analyzeDemo();
    act(() => software().setUseOfficial(false));
    act(() => software().onCleanup());
    await waitFor(() => expect(native.fullCleanup).toHaveBeenCalled());
    expect(native.requestConfirmEx).toHaveBeenCalledWith(expect.objectContaining({
      danger: true, title:i18n.t().forceClean, message:expect.stringContaining(i18n.t().forceCleanHint),
    }));
    expect(native.requestConfirmEx.mock.calls[0]![0].holdMs).not.toBe(0);
    expect(native.fullCleanup).toHaveBeenCalledWith(expect.anything(), expect.anything(),
      expect.objectContaining({ skip_official_uninstall: true }), 51);
    await waitFor(() => expect(software().busy).toBe(false));
    await analyzeDemo();
    expect(software().useOfficial).toBe(true);
  });

  it.each([true, false])("post-cleanup reanalysis follows preference %s", async (enabled) => {
    saveRescanAfterUninstall(enabled);
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    await mount();
    await analyzeDemo();
    expect(software().useOfficial).toBe(true);
    act(() => software().onCleanup());
    await waitFor(() => expect(native.fullCleanup).toHaveBeenCalled());
    expect(native.fullCleanup).toHaveBeenCalledWith(expect.anything(), expect.anything(),
      expect.objectContaining({ skip_official_uninstall: false }), 51);
    await waitFor(() => expect(native.analyze).toHaveBeenCalledTimes(enabled ? 2 : 1));
    await waitFor(() => expect(software().uninstallReviews[0]).toEqual({ app: demo, receipt: 42,
      rescan: enabled ? { phase: "complete", count: scan.items.length } : { phase: "not_started" } }));
    expect(software().residualFromUninstall).toBe(enabled);
    expect(software().report).toEqual(report);
    expect(software().selectedPaths.size).toBe(0);
  });

  it.each([true, false])("exports review rounds from the real report rescan button (automatic=%s)", async (automatic) => {
    native.showRealSoftwarePage = true;
    saveRescanAfterUninstall(automatic);
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    const blobs: Blob[] = [];
    vi.stubGlobal("crypto", { subtle: { digest: async () => new ArrayBuffer(32) } });
    vi.stubGlobal("URL", class extends URL {
      static createObjectURL(blob: Blob) { blobs.push(blob); return "blob:review-audit"; }
      static revokeObjectURL() {}
    });
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});

    await mount();
    await analyzeDemo();
    act(() => software().onCleanup());
    await waitFor(() => expect(software()).toMatchObject({ report, scanning: false, dryRunning: false }));
    expect(native.analyze).toHaveBeenCalledTimes(automatic ? 2 : 1);

    const rescan = async (count: number) => {
      fireEvent.click(screen.getByRole("button", { name: i18n.t().reportRescanApp }));
      await waitFor(() => {
        expect(native.analyze).toHaveBeenCalledTimes(count);
        expect(software().scanning).toBe(false);
      });
    };
    if (!automatic) await rescan(2);
    await rescan(3);

    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", Object.create(navigator, { clipboard: { value: { writeText } } }));
    native.requestConfirmEx.mockResolvedValueOnce({ ok: false, checked: false });
    fireEvent.click(screen.getByRole("button", { name: i18n.t().auditCopy }));
    await act(async () => {});
    expect(writeText).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: i18n.t().auditCopy }));
    await waitFor(() => expect(writeText).toHaveBeenCalledTimes(1));
    expect(writeText.mock.calls[0]![0]).toBe(native.requestConfirmEx.mock.calls.at(-1)![0].message);
    expect(writeText.mock.calls[0]![0]).toContain(i18n.t().rvSnapshot);
    expect(writeText.mock.calls[0]![0]).not.toContain(demo.install_location);
    expect(native.fullCleanup).toHaveBeenCalledTimes(1);
    const readExport = async (count: number) => {
      fireEvent.click(screen.getByRole("button", { name: i18n.t().auditExportJson }));
      await waitFor(() => expect(blobs).toHaveLength(count));
      const exported = await new Promise<string>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => {
          if (typeof reader.result === "string") resolve(reader.result);
          else reject(new Error("Expected a text audit report"));
        };
        reader.onerror = reject;
        reader.readAsText(blobs[count - 1]!);
      });
      return JSON.parse(exported);
    };
    expect(await readExport(1)).toMatchObject({ review_rounds: 2, review_converged: true });
    native.analyze.mockRejectedValueOnce("rescan denied");
    await rescan(4);
    expect(await readExport(2)).toMatchObject({
      review_rounds: 3,
      review_converged: null,
      review_unavailable_reason: "incomplete",
    });
    if (!automatic) {
      const previousSession = reviewSessionFor(report);
      act(() => software().listForceClean(demo));
      await waitFor(() => expect(software().scan?.forceOnly).toBe(true));
      expect(software().selectedPaths.size).toBe(0);
      expect(software().useOfficial).toBe(false);
      expect(native.fullCleanup).toHaveBeenCalledTimes(1);
      act(() => software().setSelectedPaths(new Set(software().scan!.items.map(cleanupItemKey))));
      act(() => software().onCleanup());
      await waitFor(() => {
        expect(native.fullCleanup).toHaveBeenCalledTimes(2);
        expect(reviewSessionFor(report)).not.toBe(previousSession);
      });
      expect(await readExport(3)).toMatchObject({
        review_rounds: 0,
        review_converged: null,
        review_unavailable_reason: "insufficient",
      });
    }
  });

  it.each(["empty", "remaining", "failed", "cancelled"] as const)("preserves cleanup results through a slow %s rescan without selecting stale targets", async (state) => {
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    await mount();
    await analyzeDemo();
    let finish!: (value: ScanResult) => void;
    let fail!: (reason: string) => void;
    native.analyze.mockReturnValueOnce(new Promise<ScanResult>((resolve, reject) => { finish = resolve; fail = reject; }));
    act(() => software().onCleanup());
    await waitFor(() => expect(native.analyze).toHaveBeenCalledTimes(2));
    expect(software()).toMatchObject({ report, scan: null, scanning: true });
    expect(software().selectedPaths.size).toBe(0);
    if (state === "cancelled") fireEvent.click(screen.getByRole("button", { name: i18n.t().cancelScan }));
    await act(async () => {
      if (state === "failed") fail("rescan denied");
      else finish({ ...scan, items: state === "empty" ? [] : scan.items });
    });
    await waitFor(() => expect(software().scanning).toBe(false));
    expect(software().report).toEqual(report);
    expect(software().selectedPaths.size).toBe(0);
    if (state === "failed" || state === "cancelled") {
      expect(software().scan).toBeNull();
      expect(software().uninstallReviews[0]).toEqual({ app: demo, receipt: 42, rescan: { phase: state } });
      expect(reviewVerdictFor(reviewSessionFor(report)).state).toBe("incomplete_round");
    }
    else expect(software().scan?.items.length).toBe(state === "empty" ? 0 : scan.items.length);
    if (state === "remaining") {
      act(() => software().setSelectedPaths(new Set([cleanupItemKey(scan.items[0]!)])));
      act(() => software().onCleanup());
      await waitFor(() => expect(native.fullCleanup).toHaveBeenCalledTimes(2));
      expect(native.fullCleanup).toHaveBeenLastCalledWith(expect.anything(), expect.anything(),
        expect.objectContaining({ skip_official_uninstall: true }), 51);
    }
  });

  it.each(["deep", "official"] as const)("shows the vendor wait only while the %s native call is pending", async entry => {
    native.showRealSoftwarePage = true;
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    native.requestConfirm.mockResolvedValue(true);
    let finish!: (result: OfficialUninstallResult) => void;
    native.officialUninstall.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
    await mount();
    if (entry === "deep") act(() => software().listStartUninstall(demo));
    else {
      act(() => software().selectApp(demo));
      await screen.findByTestId("detail");
      act(() => detail().onOfficialOnly?.(demo));
    }
    const L = i18n.t();
    await waitFor(() => expect(native.officialUninstall).toHaveBeenCalledOnce());
    expect((await screen.findByText(L.stageOfficial)).getAttribute("role")).toBe("status");
    await act(async () => finish({ ok: false, had_command: true, message: "uninstaller exited with Some(1602)" }));
    await waitFor(() => expect(screen.queryByText(L.stageOfficial)).toBeNull());
    expect(native.fullCleanup).not.toHaveBeenCalled();
  });

  it.each([true, false])("keeps official-only completion distinct from pending residual cleanup (scan=%s)", async checked => {
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked });
    await mount();
    act(() => software().listStartUninstall(demo));
    await waitFor(() => expect(native.officialUninstall).toHaveBeenCalledWith(demo, "reviewed"));
    await waitFor(() => expect(software().uninstallReviews[0]?.app).toEqual(demo));
    if (checked) await waitFor(() => expect(software().scan).toEqual(scan));
    else expect(software().scan).toBeNull();
    expect(software().residualFromUninstall).toBe(checked);
    expect(software().report).toBeNull();
    expect(native.fullCleanup).not.toHaveBeenCalled();
  });

  it.each(["scan:cancelled","scan:failed"])("starts a queue retry with no selection after a report rescan returns %s",async error=>{
    native.showRealSoftwarePage=true;
    native.listApps.mockResolvedValueOnce(inventory(demo)).mockResolvedValue(inventory());
    native.requestConfirmEx.mockResolvedValue({ok:true,checked:true});
    native.dryRun.mockResolvedValue({...dryReport,app_key:appKey(demo)});
    const next={...scan,items:scan.items.map(item=>({...item,path:item.path+"-new"}))};
    native.analyze.mockResolvedValueOnce(scan).mockRejectedValueOnce(Error(error)).mockResolvedValueOnce(next);
    await mount();
    act(()=>software().listStartUninstall(demo));
    await waitFor(()=>expect(software().residualFromUninstall).toBe(true));
    await waitFor(()=>expect(software().busy).toBe(false));
    expect(software().selectedPaths.size).toBeGreaterThan(0);
    act(()=>software().onDryRun());
    fireEvent.click(await screen.findByRole("button",{name:i18n.t().reportRescanApp}));
    await waitFor(()=>expect(native.analyze).toHaveBeenCalledTimes(2));
    await waitFor(()=>expect(software().busy).toBe(false));
    fireEvent.click(await screen.findByRole("button",{name:i18n.t().reportRescanApp+" · "+demo.name}));
    await waitFor(()=>expect(software().scan).toEqual(next));
    expect(software().selectedPaths.size).toBe(0);
    expect(native.analyze.mock.calls.map(call=>call[2])).toEqual([42,42,42]);
    expect(native.officialUninstall).toHaveBeenCalledOnce();
    expect(native.fullCleanup).not.toHaveBeenCalled();
  });

  it.each(["now","delayed","reboot","pending","cancel","unverified","expired","wrong","closed","newer","superseded","rejected"])(
    "links a joint vendor observation to its own report (%s)",async mode=>{
      native.showRealSoftwarePage=true;
      saveRescanAfterUninstall(false);
      native.requestConfirmEx.mockResolvedValue({ok:true,checked:false});
      const initial: FullCleanupReport={...report, report_id:"original",aborted:true,deleted:0,
        uninstall_ok:false, uninstall_status:"observing", uninstall_message:"vendor:timeout",uninstall_review:undefined};
      native.fullCleanup.mockResolvedValueOnce(initial);
      const ok=mode!=="cancel" && mode!=="unverified";
      const terminal={operation_id:mode==="wrong"?52:51,report:null,late:{
        ok,had_command:true,reboot_initiated:mode==="pending",
        message:mode==="reboot"?"uninstaller finished (reboot required): 3010":mode==="pending"?
          "official uninstaller initiated reboot; residual cleanup skipped":mode==="unverified"?
          "uninstall registration could not be verified":ok?"uninstaller finished: vendor.exe":"uninstaller exited with Some(1602) [user_cancelled]",
        uninstall_review:42}};
      let finish!:()=>void;
      if(mode==="now") native.inspectCleanupRequest.mockResolvedValueOnce(terminal);
      else native.inspectCleanupRequest.mockImplementationOnce(()=>new Promise((resolve,reject)=>{
        finish=()=>mode==="expired"?reject(new Error("batch:expired")):resolve(terminal);
      }));
      await mount();
      await analyzeDemo();
      act(()=>software().onCleanup());
      await waitFor(()=>expect(native.inspectCleanupRequest).toHaveBeenCalledWith(51,demo));
      const rescan=()=>screen.queryByRole("button",{name:i18n.t().reportRescanApp});
      if(mode!=="now"){
        expect(software().report).toMatchObject({uninstall_status:"observing"});
        expect(software().selectedPaths.size).toBe(0);
        expect(software().scan).toBeNull();
        expect(rescan()).toBeNull();
        if(mode==="closed") act(()=>software().setReport(null));
        if(mode==="newer") act(()=>software().setReport({...report,report_id:"newer"}));
        if(mode==="rejected"){
          native.officialUninstall.mockRejectedValueOnce(new Error("batch:running"));
          act(()=>software().listStartUninstall(demo));
          await waitFor(()=>expect(native.officialUninstall).toHaveBeenCalledOnce());
          await waitFor(()=>expect(software().uninstallingKey).toBeNull());
          await act(async()=>finish());
          expect(software().uninstallReviews[0]?.receipt).toBe(42);
          fireEvent.click(rescan()!);
          await waitFor(()=>expect(native.analyze).toHaveBeenCalledTimes(2));
          expect(native.analyze.mock.calls[1]?.[2]).toBe(42);
          expect(native.fullCleanup).toHaveBeenCalledOnce();
          return;
        }
        if(mode==="superseded"){
          native.officialUninstall.mockResolvedValueOnce({ok:true,had_command:true,message:"done",uninstall_review:53});
          act(()=>software().listStartUninstall(demo));
          await waitFor(()=>expect(software().uninstallReviews[0]?.receipt).toBe(53));
          await act(async()=>finish());
          expect(software().uninstallReviews[0]?.receipt).toBe(53);
          expect(native.fullCleanup).toHaveBeenCalledOnce();
          expect(native.officialUninstall).toHaveBeenCalledOnce();
          return;
        }
        await act(async()=>finish());
      }
      expect(native.analyze).toHaveBeenCalledOnce();
      expect(native.fullCleanup).toHaveBeenCalledOnce();
      expect(native.officialUninstall).not.toHaveBeenCalled();
      if(mode==="closed") return expect(software().report).toBeNull();
      if(mode==="newer") return expect(software().report).toMatchObject({report_id:"newer"});
      if(mode==="wrong"||mode==="expired"){
        expect(software().report).toMatchObject({uninstall_status:"unknown"});
        expect(rescan()).toBeNull();
        expect(software().uninstallReviews).toHaveLength(0);
        return;
      }
      const usable=mode==="now"||mode==="delayed";
      const messages=Array.from(document.querySelectorAll(".cleanup-report [role=status]"),el=>el.textContent);
      expect(messages.filter(text=>text===i18n.t().uninstallOk)).toHaveLength(usable?1:0);
      expect(software().report).toMatchObject({report_id:"original",uninstall_ok:ok,
        uninstall_message:terminal.late.message,aborted:true,deleted:0,uninstall_status:mode==="pending"?"reboot_initiated":
          mode==="reboot"?"reboot_required":ok?"ok":"failed"});
      expect((software().report as FullCleanupReport).uninstall_review).toBe(usable?42:undefined);
      if(!usable){
        expect(software().uninstallReviews[0]?.receipt).toBeUndefined();
        expect(rescan()).toBeNull();
        return;
      }
      expect(software().uninstallReviews[0]?.receipt).toBe(42);
      if(mode==="delayed") {
        act(()=>software().setReport(null));
        fireEvent.click(await screen.findByRole("button",{name:new RegExp(i18n.t().reportRescanApp)}));
      } else fireEvent.click(rescan()!);
      await waitFor(()=>expect(native.analyze).toHaveBeenCalledTimes(2));
      expect(native.analyze.mock.calls[1]?.[2]).toBe(42);
      await waitFor(()=>expect(software().residualFromUninstall).toBe(true));
      expect(software().selectedPaths.size).toBe(0);
      expect(native.fullCleanup).toHaveBeenCalledOnce();
      act(()=>software().setSelectedPaths(new Set(scan.items.map(cleanupItemKey))));
      native.fullCleanup.mockResolvedValueOnce({...report,uninstall_ok:false,uninstall_message:"skipped",uninstall_review:undefined});
      act(()=>software().onCleanup());
      await waitFor(()=>expect(native.fullCleanup).toHaveBeenCalledTimes(2));
      expect(native.fullCleanup.mock.calls[1]?.[2]).toMatchObject({skip_official_uninstall:true,uninstall_review:42});
      expect(native.officialUninstall).not.toHaveBeenCalled();
    });

  it.each(["separate","combined"])("signals direct vendor completion to open inventory panels (%s)",async entry=>{
    const pending=await import("../lib/pendingSources");
    const refresh=vi.fn();
    const stop=pending.onVendorChange(refresh);
    try {
      saveRescanAfterUninstall(false);
      native.requestConfirmEx.mockResolvedValue({ok:true,checked:false});
      native.officialUninstall.mockResolvedValue({had_command:true,ok:true,message:"done",uninstall_review:42});
      await mount();
      if(entry==="combined") {
        await analyzeDemo();
        act(()=>software().onCleanup());
      } else act(()=>software().listStartUninstall(demo));
      await waitFor(()=>expect(software().uninstallReviews[0]?.receipt).toBe(42));
      expect(refresh).toHaveBeenCalledOnce();
      expect(native.inspectCleanupRequest).not.toHaveBeenCalled();
      expect(native.officialUninstall.mock.calls.length+native.fullCleanup.mock.calls.length).toBe(1);
    } finally {stop();}
  });

  it("accepts late official-only delivery once without automatically scanning or running cleanup", async()=>{
    native.requestConfirmEx.mockResolvedValue({ok:true,checked:true});
    native.officialUninstall.mockResolvedValueOnce({ok:false,had_command:true,message:"vendor:wait",operation_id:87});
    native.inspectCleanupRequest.mockResolvedValue({operation_id:87,report:null,late:{
      ok:true,had_command:true,message:"done",uninstall_review:77}});
    await mount();
    act(()=>software().listStartUninstall(demo));
    await waitFor(()=>expect(native.inspectCleanupRequest).toHaveBeenCalledWith(87,demo));
    await waitFor(()=>expect(software().uninstallReviews[0]?.receipt).toBe(77));
    expect(native.analyze).not.toHaveBeenCalled();
    expect(native.officialUninstall).toHaveBeenCalledOnce();
    expect(native.fullCleanup).not.toHaveBeenCalled();
  });

  it("can retry a cancelled leftover scan and still runs the official uninstaller for a same-name variant", async () => {
    const sibling = { ...demo, source: "HKLM32" as const };
    native.listApps.mockResolvedValueOnce(inventory(demo, sibling)).mockResolvedValue(inventory(sibling));
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: true });
    native.analyze.mockRejectedValueOnce(new Error("scan:cancelled"));
    await mount();
    act(() => software().listStartUninstall(demo));
    await waitFor(() => expect(software().uninstallReviews[0]).toEqual({ app: demo, receipt: 42, rescan: { phase: "cancelled" } }));
    await waitFor(() => expect(software().selected).toBeNull());
    act(() => software().listAnalyze(demo, { fromUninstall: true, uninstallReview: 42 }));
    await waitFor(() => expect(software().scan).toEqual(scan));
    expect(software().residualFromUninstall).toBe(true);
    expect(native.officialUninstall).toHaveBeenCalledTimes(1);

    act(() => software().selectApp(sibling));
    expect(software().residualFromUninstall).toBe(false);
    native.analyze.mockResolvedValueOnce({ ...scan, app_key: appKey(sibling) });
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    act(() => software().listAnalyze(sibling));
    await waitFor(() => expect(software().scan?.app_key).toBe(appKey(sibling)));
    act(() => software().onCleanup());
    await waitFor(() => expect(native.fullCleanup).toHaveBeenCalledWith(sibling, scan.items,
      expect.objectContaining({ skip_official_uninstall: false }), 51));
  });

  it("keeps two uninstall reviews available after analyzing a third app and reopening Software", async () => {
    const retained = { ...demo, name: "Retained", registry_key: "retained", install_location: "C:\\Apps\\Retained" };
    const second = { ...other, name: demo.name, install_location: "C:\\Apps\\Second" };
    native.showRealSoftwarePage = true;
    native.listApps.mockResolvedValueOnce(inventory(demo, second, retained))
      .mockResolvedValueOnce(inventory(second, retained)).mockResolvedValue(inventory(retained));
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    native.officialUninstall.mockResolvedValueOnce({ ok: true, had_command: true, message: "finished", uninstall_review: 42 })
      .mockResolvedValueOnce({ ok: true, had_command: true, message: "finished", uninstall_review: 43 });
    native.analyze.mockResolvedValueOnce({ ...scan, app_name: retained.name, app_key: appKey(retained) })
      .mockResolvedValueOnce(scan);

    await mount();
    for (const app of [demo, second]) {
      act(() => software().listStartUninstall(app));
      await waitFor(() => expect(software().uninstallReviews[0]?.app).toEqual(app));
      await waitFor(() => expect(software().uninstallingKey).toBeNull());
    }
    act(() => software().listAnalyze(retained));
    await waitFor(() => expect(software().scan?.app_key).toBe(appKey(retained)));
    act(() => software().onBack());
    expect(software().scan).toBeNull();
    await nav("more");
    await nav("software");
    expect(software().uninstallReviews.map(review => review.receipt)).toEqual([43, 42]);
    const queue = within(screen.getByRole("region", { name: i18n.t().uninstallReviewList }));
    const buttons = queue.getAllByRole("button", { name: new RegExp(i18n.t().reportRescanApp) });
    expect(buttons).toHaveLength(2);
    fireEvent.click(buttons[1]!);
    await waitFor(() => expect(native.analyze).toHaveBeenLastCalledWith(demo, expect.anything(), 42));
    await waitFor(() => expect(software().scanReviewReceipt).toBe(42));
    expect(software().uninstallReviews[0]?.receipt).toBe(43);
  });

  it("retires the retry after a reinstall refusal and keeps a new ordinary scan independent", async () => {
    native.showRealSoftwarePage = true;
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    native.analyze.mockRejectedValueOnce("uninstall review found an installed application").mockResolvedValueOnce(scan);
    await mount();
    act(() => software().listStartUninstall(demo));
    await waitFor(() => expect(software().uninstallReviews[0]?.receipt).toBe(42));
    await waitFor(() => expect(software().uninstallingKey).toBeNull());
    const queue = within(screen.getByRole("region", { name: i18n.t().uninstallReviewList }));
    fireEvent.click(queue.getByRole("button", { name: new RegExp(i18n.t().reportRescanApp) }));
    await waitFor(() => expect(software().uninstallReviews[0]?.rescan.phase).toBe("installed"));
    expect(queue.queryByRole("button")).toBeNull();
    act(() => software().listAnalyze(demo));
    await waitFor(() => expect(software().scan).toEqual(scan));
    expect(native.analyze).toHaveBeenLastCalledWith(demo, expect.anything());
    expect(software().scanReviewReceipt).toBeUndefined();
  });

  it.each([
    ["deep", "zh", true], ["official", "en", false],
    ["deep", "en", false], ["official", "zh", true],
  ] as const)("keeps the %s 3010 notice visible in %s (verified=%s) after the toast closes", async (entry, language, verified) => {
    i18n.setLang(language);
    const L = i18n.t();
    native.showRealSoftwarePage = true;
    native.listApps.mockResolvedValueOnce(inventory(demo, other))
      .mockResolvedValue(verified ? inventory(other) : inventory(demo, other));
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    native.requestConfirm.mockResolvedValue(true);
    saveRescanAfterUninstall(false);
    native.officialUninstall.mockResolvedValueOnce({
      ok: verified, had_command: true,
      message: verified ? "uninstaller finished (reboot required): msiexec.exe" : "uninstall requires reboot before verification",
      ...(verified && { uninstall_review: 42 }),
    });
    await mount();
    if (entry === "deep") act(() => software().listStartUninstall(demo));
    else {
      act(() => software().selectApp(demo));
      await screen.findByTestId("detail");
      act(() => detail().onOfficialOnly?.(demo));
    }
    await waitFor(() => expect(software().uninstallingKey).toBeNull());
    const notice = verified ? L.backendRebootRequired : L.backendUninstallRebootBeforeVerify;
    expect(await screen.findAllByText(notice)).not.toHaveLength(0);
    act(() => toast.clear());
    await nav("more");
    await nav("software");
    const queue = within(screen.getByRole("region", { name: L.uninstallReviewList }));
    expect(queue.getByText(notice)).toBeTruthy();
    expect(queue.queryByText((_,el)=>el?.tagName==="STRONG" && !!el.textContent?.includes(L.uninstallOk))).toBeNull();
    expect(queue.queryByText(L.cleanupRescanUnknown)).toBeNull();
    expect(queue.queryByRole("button")).toBeNull();
    expect(native.analyze).not.toHaveBeenCalled();
  });

  it("blocks native drops and a new uninstall until the automatic rescan and refresh settle", async () => {
    const dropped = { ...other, install_location: "C:\\Apps\\Dropped" };
    const third = { ...demo, name: "Third", registry_key: "third", install_location: "C:\\Apps\\Third" };
    let finishScan!: (value: ScanResult) => void;
    let finishRefresh!: (value: InstalledAppsSnapshot) => void;
    native.listApps.mockResolvedValueOnce(inventory(demo, dropped, third))
      .mockReturnValueOnce(new Promise(resolve => { finishRefresh = resolve; }));
    native.analyze.mockReturnValueOnce(new Promise(resolve => { finishScan = resolve; }))
      .mockResolvedValueOnce({ ...scan, app_name: dropped.name, app_key: appKey(dropped) });
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: true });
    await mount();
    await waitFor(() => expect(native.drag).toBeTruthy());
    act(() => software().listStartUninstall(demo));
    await waitFor(() => expect(software().scanning).toBe(true));
    const drop = () => native.drag!({ payload: { type: "drop", paths: [`${dropped.install_location}\\app.exe`] } });
    act(() => { drop(); software().listStartUninstall(third); });
    expect(software().selected).toEqual(demo);
    expect(native.analyze).toHaveBeenCalledTimes(1);
    expect(native.requestConfirmEx).toHaveBeenCalledTimes(1);
    await act(async () => finishScan(scan));
    await waitFor(() => expect(native.listApps).toHaveBeenCalledTimes(2));
    act(() => { drop(); software().listStartUninstall(third); });
    expect(native.analyze).toHaveBeenCalledTimes(1);
    expect(native.officialUninstall).toHaveBeenCalledTimes(1);
    await act(async () => finishRefresh(inventory(dropped, third)));
    await waitFor(() => expect(software().uninstallingKey).toBeNull());
    act(drop);
    await waitFor(() => expect(native.analyze).toHaveBeenLastCalledWith(dropped, expect.anything()));
    expect(software().uninstallReviews[0]?.receipt).toBe(42);
  });

  it("allows withdrawal during the final batch check and blocks competing dialogs", async () => {
    const ready={stamps:["1"],states:["ready"],account:"current",rules:"unchanged"};
    let finish!:()=>void;
    native.prepareBatch.mockResolvedValueOnce(ready).mockImplementationOnce(()=>new Promise(resolve=>{
      finish=()=>resolve(ready);
    }));
    native.requestConfirmEx.mockResolvedValueOnce({ok:true,checked:true});
    await mount();
    act(()=>software().toggleMulti(appKey(demo)));
    act(()=>software().batchCleanup());
    await waitFor(()=>expect(native.prepareBatch).toHaveBeenCalledTimes(2));
    expect(software().batchCurrent).toBe(i18n.t().batchChecking);
    const elevate=screen.getByRole<HTMLButtonElement>("button",{name:i18n.t().nonAdmin});
    expect(elevate.disabled).toBe(true);
    fireEvent.click(elevate);
    expect(native.elevateRestart).not.toHaveBeenCalled();
    const pending = screen.getByRole<HTMLButtonElement>("button",{name:i18n.t().homePending});
    expect(pending.disabled).toBe(true);
    fireEvent.click(pending);
    expect(screen.queryByRole("dialog")).toBeNull();
    for (const name of [i18n.t().navBoot,i18n.t().navSpace,i18n.t().navRecords,i18n.t().navMore]) {
      const button = screen.getByRole<HTMLButtonElement>("button",{name});
      expect(button.disabled).toBe(true);
      fireEvent.click(button);
      expect(screen.getByTestId("software")).toBeTruthy();
    }
    act(()=>{ software().onShowInspector?.(); software().onShowInventory?.(); });
    fireEvent.click(screen.getByRole("button",{name:i18n.t().navHome}));
    await screen.findByText(i18n.t().homeChooseTask);
    expect(screen.getByRole<HTMLButtonElement>("button",{name:i18n.t().homeOpenPending}).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button",{name:i18n.t().batchCancel}));
    await act(async()=>finish());
    await nav("software");
    expect(software().batching).toBe(false);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(native.fullCleanup).not.toHaveBeenCalled();
    expect(native.beginCleanupOperation).not.toHaveBeenCalled();
    expect(software().multi.has(appKey(demo))).toBe(true);
  });

  it("allows retry after a failed cancellation transport but never sends a duplicate",async()=>{
    let finish!:(value:FullCleanupReport)=>void;
    native.fullCleanup.mockReturnValueOnce(new Promise<FullCleanupReport>(resolve=>{finish=resolve;}));
    native.requestConfirmEx.mockResolvedValue({ok:true,checked:false});
    native.cancelCleanup.mockRejectedValueOnce(new Error("cancel failed")).mockResolvedValueOnce(true);
    await mount();
    act(()=>software().toggleMulti(appKey(demo)));
    act(()=>software().batchCleanup());
    await waitFor(()=>expect(native.fullCleanup).toHaveBeenCalledOnce());
    try{
      await act(async()=>{software().cancelBatch();software().cancelBatch();});
      expect(native.cancelCleanup).toHaveBeenCalledOnce();
      await act(async()=>{software().cancelBatch();software().cancelBatch();});
      expect(native.cancelCleanup).toHaveBeenCalledTimes(2);
      expect(native.cancelCleanup.mock.calls[0]).toEqual(native.cancelCleanup.mock.calls[1]);
      act(()=>software().cancelBatch());
      expect(native.cancelCleanup).toHaveBeenCalledTimes(2);
    }finally{await act(async()=>finish(report));}
    expect(native.fullCleanup).toHaveBeenCalledOnce();
  });

  it("protects unload during a batch and releases it when the batch completes", async () => {
    let finish!: (value: FullCleanupReport) => void;
    native.fullCleanup.mockReturnValueOnce(new Promise<FullCleanupReport>((resolve) => { finish = resolve; }));
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    await mount();
    act(() => software().toggleMulti(appKey(demo)));
    act(() => software().batchCleanup());
    await waitFor(() => expect(software().batching).toBe(true));
    const event = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    await act(async () => { finish(report); });
    await waitFor(() => expect(software().batching).toBe(false));
    const idle = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(idle);
    expect(idle.defaultPrevented).toBe(false);
    expect(software().multi.size).toBe(0);
    expect(software().showBatchSummary).toBe(true);
  });

  it.each([
    ["zh", "name"], ["en", "name"], ["zh", "publisher"], ["en", "publisher"],
  ] as const)("only confirms and processes eligible batch targets (%s, %s)", async (lang, rule) => {
    i18n.setLang(lang);
    const visible = { ...other, publisher: "Other publisher", install_location: "C:\\Apps\\Other" };
    native.listApps.mockResolvedValue(inventory(demo, visible));
    native.analyze.mockResolvedValue({ app_name: visible.name, app_key: appKey(visible), items: [] });
    await mount();
    act(() => { software().toggleMulti(appKey(demo)); software().toggleMulti(appKey(visible)); });
    act(() => {
      if (rule === "name") software().listIgnoreApp(demo);
      else software().listIgnorePublisher(demo);
    });
    await waitFor(() => expect([...software().multi]).toEqual([appKey(visible)]));
    act(() => software().batchCleanup());
    await waitFor(() => expect(native.requestConfirmEx).toHaveBeenCalledTimes(1));
    const message = native.requestConfirmEx.mock.calls[0]?.[0].message;
    expect(message).toContain(i18n.t().batchConfirm(1, true));
    expect(message).toContain(visible.name);
    expect(message).not.toContain(demo.name);
    expect(native.analyze).not.toHaveBeenCalled();
    expect(native.fullCleanup).not.toHaveBeenCalled();
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    act(() => software().batchCleanup());
    await waitFor(() => expect(software().showBatchSummary).toBe(true));
    expect(native.analyze.mock.calls.map(([app]) => app.name)).toEqual([visible.name]);
    expect(native.fullCleanup).toHaveBeenCalledExactlyOnceWith(visible, [], expect.objectContaining({
      dry_run: false, skip_official_uninstall: false,
    }), 51);
    i18n.setLang("zh");
  });

  it("reconfirms when an ignored target disappears while the batch prompt is open", async () => {
    const visible = { ...other, publisher: "Other publisher", install_location: "C:\\Apps\\Other" };
    native.listApps.mockResolvedValue(inventory(demo, visible));
    native.analyze.mockResolvedValue({ app_name: visible.name, app_key: appKey(visible), items: [] });
    let confirmFirst!: (reply: { ok: boolean; checked: boolean }) => void;
    native.requestConfirmEx.mockImplementationOnce(() => new Promise(resolve => { confirmFirst = resolve; }));
    await mount();
    act(() => { software().toggleMulti(appKey(demo)); software().toggleMulti(appKey(visible)); });
    act(() => software().batchCleanup());
    await waitFor(() => expect(native.requestConfirmEx.mock.calls[0]?.[0].message).toContain(demo.name));
    act(() => software().listIgnoreApp(demo));
    await waitFor(() => expect([...software().multi]).toEqual([appKey(visible)]));
    native.requestConfirmEx.mockResolvedValueOnce({ ok: true, checked: true });
    await act(async () => confirmFirst({ ok: true, checked: true }));
    await waitFor(() => expect(software().showBatchSummary).toBe(true));
    const next = native.requestConfirmEx.mock.calls[1]?.[0];
    expect(next.message).not.toContain(demo.name);
    expect(next.message).toContain(visible.name);
    expect(next.checkbox.defaultChecked).toBe(true);
    expect(native.fullCleanup).toHaveBeenCalledExactlyOnceWith(visible, [], expect.objectContaining({
      backup_enabled: true,
    }), 51);
  });

  it("wires list and drawer uninstall, force-clean, path and ignore actions", async () => {
    await mount();
    act(() => software().selectApp(demo));
    act(() => detail().onOpenPath?.(demo.install_location));
    await waitFor(() => expect(native.openPath).toHaveBeenCalledWith(demo.install_location));
    act(() => software().listStartUninstall(demo));
    await waitFor(() => expect(native.requestConfirmEx).toHaveBeenCalledTimes(1));
    act(() => detail().onDeepUninstall(demo));
    await waitFor(() => expect(native.requestConfirmEx).toHaveBeenCalledTimes(2));
    act(() => detail().onOfficialOnly?.(demo));
    await waitFor(() => expect(native.requestConfirm).toHaveBeenCalled());
    act(() => detail().onAnalyze(demo));
    await waitFor(() => expect(software().scan).toEqual(scan));
    act(() => software().listForceClean(demo));
    await waitFor(() => expect(software().busy).toBe(false));
    act(() => detail().onForceClean?.(demo));
    await waitFor(() => expect(software().busy).toBe(false));
    expect(native.analyze).toHaveBeenCalledTimes(3);
    act(() => software().listIgnoreApp(demo));
    await waitFor(() => expect(native.ignoreAppName).toHaveBeenCalledWith(demo.name));
    act(() => software().listIgnorePublisher(demo));
    await waitFor(() => expect(native.ignorePublisher).toHaveBeenCalledWith(demo.publisher));
  });

  it.each(["zh","en"] as const)("connects monitor snapshots to cleanup and clears dismissed diffs from %s", async lang => {
    i18n.setLang(lang);
    await mount();
    await nav("more");
    act(() => more().onMonitorToCleanup());
    expect(native.analyze).not.toHaveBeenCalled();
    act(() => more().onToggleMonitor());
    await waitFor(() => expect(more().monitoring).toBe(true));
    act(() => more().onToggleMonitor());
    await waitFor(() => expect(more().monitorDiff).toBeTruthy());
    act(() => more().onMonitorToCleanup());
    await screen.findByTestId("software");
    expect(software().selected?.source).toBe("Monitor");
    const prior=i18n.t().monitorDiff;
    fireEvent.click(screen.getByRole("button",{name:i18n.t().langToggle}));
    await waitFor(()=>expect(i18n.t().monitorDiff).not.toBe(prior));
    expect(software().selected?.name).toBe(i18n.t().monitorDiff);
    expect(software().scan?.app_name).toBe(i18n.t().monitorDiff);
    await act(async()=>software().onCleanup());
    expect(native.requestConfirmEx.mock.calls.at(-1)?.[0]?.targetContext).toContain(i18n.t().monitorDiff);
    expect(native.fullCleanup).not.toHaveBeenCalled();
    expect(software().scan?.items).toEqual(scan.items);
    await nav("more");
    expect(more().monitorDiff).toBeNull();
    act(() => more().onDismissMonitor());
    expect(more().monitorDiff).toBeNull();
    await act(async () => { await more().onIgnorePublisher(); });
 // Synthetic monitor app has no publisher, so ignore is a no-op.
    expect(native.ignorePublisher).not.toHaveBeenCalled();
  });

  it("preserves monitor changes when an in-flight app scan owns the foreground", async () => {
    await mount();
    await nav("more");
    act(() => more().onToggleMonitor());
    await waitFor(() => expect(more().monitoring).toBe(true));
    act(() => more().onToggleMonitor());
    await waitFor(() => expect(more().monitorDiff).toBeTruthy());
    const diff = more().monitorDiff;
    let finish!: (value: ScanResult) => void;
    native.analyze.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
    await nav("software");
    act(() => software().listAnalyze(demo));
    await waitFor(() => expect(software().scanning).toBe(true));
    await nav("more");
    act(() => more().onMonitorToCleanup());
    expect(more().monitorDiff).toBe(diff);
    await act(async () => finish(scan));
    await nav("software");
    expect(software().selected?.source).toBe(demo.source);
    expect(software().scan).toEqual(scan);
  });

  it("retires the old scan when the uninstaller succeeded but leftover cleanup was cancelled", async () => {
    await mount();
    await analyzeDemo();
    native.requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
    native.fullCleanup.mockResolvedValueOnce({ ...report, aborted: true, deleted: 0,
      uninstall_ok: true, uninstall_review: 42, uninstall_message: "cleanup cancelled" });
    await act(async () => software().onCleanup());
    await waitFor(() => expect(software().scan).toBeNull());
    expect(software().selectedPaths.size).toBe(0);
    expect(software().uninstallReviews.some(review => review.receipt === 42)).toBe(true);
    await act(async () => software().onCleanup());
    expect(native.fullCleanup).toHaveBeenCalledTimes(1);
  });

  it("recovers the previous tracking result without offering cleanup", async () => {
    native.installMonitorStatus.mockResolvedValue("recovered");
    native.endInstallMonitor.mockResolvedValue({ diff: {
      added_files: ["C:\\Apps\\fixture.exe"], added_reg_values: [], recovered_read_only: true,
    }, items: [] });
    await mount();
    await nav("more");
    expect(more().monitorRecovery).toBe("recovered");
    const panel = render(<MonitorPanel diff={null} recovery={more().monitorRecovery} onToggle={more().onToggleMonitor}
      onToCleanup={more().onMonitorToCleanup} onDismiss={() => {}} />);
    fireEvent.click(panel.getByRole("button", { name: i18n.t().monitorReviewRecovery }));
    await waitFor(() => expect(more().monitorDiff?.recovered_read_only).toBe(true));
    expect(native.beginInstallMonitor).not.toHaveBeenCalled();
    panel.rerender(<MonitorPanel diff={more().monitorDiff} onToCleanup={more().onMonitorToCleanup} onDismiss={() => {}} />);
    expect(panel.getByText(i18n.t().monitorRecoveryReadOnly)).toBeTruthy();
    expect(panel.queryByRole("button", { name: i18n.t().monitorToCleanup })).toBeNull();
  });

  it("requires explicit discard before starting when the previous snapshot cannot open", async () => {
    native.installMonitorStatus.mockResolvedValue("unavailable");
    await mount();
    await nav("more");
    expect(more().monitorRecovery).toBe("unavailable");
    await act(async () => more().onToggleMonitor());
    expect(native.beginInstallMonitor).not.toHaveBeenCalled();
    await act(async () => more().onDiscardMonitorRecovery?.());
    expect(native.discardInstallMonitorRecovery).not.toHaveBeenCalled();
    native.requestConfirm.mockResolvedValue(true);
    await act(async () => more().onDiscardMonitorRecovery?.());
    await waitFor(() => expect(more().monitorRecovery).toBeNull());
    expect(native.discardInstallMonitorRecovery).toHaveBeenCalledTimes(1);
    act(() => more().onToggleMonitor());
    await waitFor(() => expect(more().monitoring).toBe(true));
  });

  it.each([false, true])("keeps monitor session state truthful after cancelled capture, active=%s", async active => {
    await mount();
    await nav("more");
    if (active) {
      act(() => more().onToggleMonitor());
      await waitFor(() => expect(more().monitoring).toBe(true));
    }
    const capture = active ? native.endInstallMonitor : native.beginInstallMonitor;
    let finish!: (result: unknown) => void;
    capture.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    act(() => more().onToggleMonitor());
    await waitFor(() => expect(capture).toHaveBeenCalledOnce());
    expect(more().monitorSnapshotBusy).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: i18n.t().cancelScan }));
    await act(async () => { finish(active ? { diff: { added_files: ["late-path"], added_reg_values: [] }, items: scan.items } : undefined); });
    expect(await within(screen.getByRole("main")).findByRole("status"))
      .toHaveProperty("textContent", i18n.t().monitorScanCancelled(active));
    expect(more().monitoring).toBe(active);
    expect(more().monitorDiff).toBeNull();
    expect(more().monitorSnapshotBusy).toBe(false);
    expect(native.fullCleanup).not.toHaveBeenCalled();
  });

  it("routes a backup preview request to More without starting a cleanup", async () => {
    const store = renderHook(useBackupSessionRequest);
    await mount();
    act(() => requestBackupSession("123_sample"));
    try {
      await waitFor(() => expect(screen.getByTestId("more")).toBeTruthy());
      expect(store.result.current?.name).toBe("123_sample");
      expect(native.fullCleanup).not.toHaveBeenCalled();
    } finally {
      act(() => clearBackupSessionRequest(store.result.current!.id));
    }
  });

  it.each(["denied", "no monitor snapshot; start first"])("handles a failed final snapshot without stale cleanup: %s", async message => {
    await mount();
    await nav("more");
    act(() => more().onToggleMonitor());
    await waitFor(() => expect(more().monitoring).toBe(true));
    native.endInstallMonitor.mockRejectedValueOnce(new Error(message));
    act(() => more().onToggleMonitor());
    const active = message === "denied";
    expect(await within(screen.getByRole("main")).findByRole("status"))
      .toHaveProperty("textContent", i18n.t().monitorScanFailed(active));
    expect(more().monitoring).toBe(active);
    expect(more().monitorDiff).toBeNull();
    expect(more().monitorSnapshotBusy).toBe(false);
    expect(native.fullCleanup).not.toHaveBeenCalled();
    act(() => more().onToggleMonitor());
    if (active) await waitFor(() => expect(more().monitorDiff).toBeTruthy());
    else await waitFor(() => expect(more().monitoring).toBe(true));
  });

  it("hands pending analyze and native drag-drop into the App scan flow", async () => {
    native.listApps.mockResolvedValue(inventory(demo));
    native.takePendingAnalyze.mockResolvedValueOnce("C:\\Apps\\Demo\\app.exe");
    await mount();
    await waitFor(() => expect(software().scan).toEqual(scan));
    expect(native.analyze).toHaveBeenCalledWith(demo, 1);
    await waitFor(() => expect(native.drag).toBeTruthy());
    act(() => native.drag!({ payload: { type: "drop", paths: ["C:\\Apps\\Demo"] } }));
    await waitFor(() => expect(native.analyze).toHaveBeenCalledTimes(2));
  });

  it("keeps the immediate ignore hint and a delayed save in the display language",async()=>{
    native.listApps.mockResolvedValue(inventory(demo,other));
    await mount();
    const {getToasts}=await import("../lib/toast");
    act(()=>software().listIgnoreApp({...demo,name:""}));
    expect(native.ignoreAppName).not.toHaveBeenCalled();
    expect(getToasts().some(x=>x.message===i18n.t().selectRowHint)).toBe(true);
    let finish!:()=>void;
    native.ignoreAppName.mockImplementationOnce(()=>new Promise(ok=>{finish=()=>ok({publishers:[],names:[demo.name],paths:[]});}));
    await act(async()=>software().listIgnoreApp(demo));
    fireEvent.click(screen.getByRole("button",{name:i18n.t().langToggle}));
    await act(async()=>finish());
    expect(getToasts().some(x=>x.message===i18n.t().ignoreLoaded)).toBe(true);
    expect(native.ignoreAppName).toHaveBeenCalledExactlyOnceWith(demo.name);
  });

  // performance fix: the grouped setter bags handed to useCleanupHandlers /
  // useAnalyzeFlow / useAppChrome were object literals, so `doIgnoreApp` got a new
  // identity on every App render → `listIgnoreApp` → `softwareProps` → `memo`
  // never held and every visible AppRow re-rendered. Assert the callback
  // identities directly: the page's props object is rebuilt on every App render
  // (it is a spread), so only the individual identities prove the bail-out.
  it("keeps the software page's action identities stable across unrelated chrome state", async () => {
    native.listApps.mockResolvedValue(inventory(demo, other));
    await mount();
    // Let the boot chain settle; its promises can land after `mount()` returns.
    let quiet = 0;
    for (let i = 0; i < 60 && quiet < 4; i++) {
      const settled = software().listIgnoreApp;
      await act(async () => { await new Promise(resolve => setTimeout(resolve, 20)); });
      quiet = software().listIgnoreApp === settled ? quiet + 1 : 0;
    }
    const before = software();
    const keys = ["listIgnoreApp", "listIgnorePublisher", "listAnalyze", "listForceClean",
      "listStartUninstall", "onCleanup", "onDryRun", "toggleMulti"] as const;
    const beforeIds = Object.fromEntries(keys.map(k => [k, before[k]]));
    fireEvent.click(screen.getByRole("button", { name: i18n.t().themeDark }));
    await act(async () => { await new Promise(resolve => setTimeout(resolve, 20)); });
    for (const k of keys) {
      expect(software()[k], `theme switch changed software().${k}`).toBe(beforeIds[k]);
    }
    // Control: the language switch rebuilds every copy object, so the page *must*
    // get new identities. Without this the assertions above could pass vacuously.
    fireEvent.click(screen.getByRole("button", { name: i18n.t().langToggle }));
    await waitFor(() => expect(software().listIgnoreApp).not.toBe(beforeIds.listIgnoreApp));
  });
});

it("keeps the newer inventory when an earlier preview refresh completes late", async () => {
  const partial = { ...inventory(demo, other), completeness: { status: "partial", roots_scanned: 3, failed_roots: ["HKCU"] } };
  native.listApps.mockResolvedValueOnce(partial);
  await mount();
  await analyzeDemo();
  let settle!: (v: InstalledAppsSnapshot) => void;
  native.listApps.mockImplementationOnce(() => new Promise(resolve => { settle = resolve; }));
  act(() => software().onBack());
  await waitFor(() => expect(software().scan).toBeNull());
  expect(software().inventoryIncomplete).toBe(true);
  native.listApps.mockResolvedValueOnce(inventory(other));
  await act(async () => { await software().refreshInventory!(); });
  expect(software().apps).toEqual([other]);
  expect(software().inventoryIncomplete).toBe(false);
  await act(async () => { settle(partial as InstalledAppsSnapshot); });
  expect(software().apps).toEqual([other]);
  expect(software().inventoryIncomplete).toBe(false);
});

it("drains forwarded analyze requests once without refreshing the inventory", async () => {
  const installed = { ...other, install_location: "C:\\Apps\\Other" };
  native.listApps.mockResolvedValue(inventory(demo, installed));
  await mount();
  await waitFor(() => expect(pendingAnalysisEvent.listener).toBeDefined());
  native.takePendingAnalyze
    .mockResolvedValueOnce(demo.install_location)
    .mockResolvedValueOnce(installed.install_location);
  act(() => {
    pendingAnalysisEvent.listener?.();
    pendingAnalysisEvent.listener?.();
  });
  await waitFor(() => expect(native.analyze).toHaveBeenCalledTimes(2));
  expect(native.analyze.mock.calls.map(([app]) => app.name)).toEqual([demo.name, other.name]);
});

it("leaves forwarded requests queued during uninstall confirmation and resumes them in order after cancel", async () => {
  const actualConfirm = await vi.importActual<typeof import("../lib/confirm")>("../lib/confirm");
  const installed = { ...other, install_location: "C:\\Apps\\Other" };
  native.listApps.mockResolvedValue(inventory(demo, installed));
  native.requestConfirmEx.mockImplementationOnce(actualConfirm.requestConfirmEx);
  await mount();
  await waitFor(() => expect(pendingAnalysisEvent.listener).toBeDefined());
  const reads = native.takePendingAnalyze.mock.calls.length;
  act(() => software().listStartUninstall(demo));
  try {
    await waitFor(() => expect(getConfirm()?.message).toContain(demo.name));
    native.takePendingAnalyze
      .mockResolvedValueOnce(installed.install_location)
      .mockResolvedValueOnce(demo.install_location);
    await act(async () => {
      pendingAnalysisEvent.listener?.();
      pendingAnalysisEvent.listener?.();
    });
    expect(native.takePendingAnalyze).toHaveBeenCalledTimes(reads);
    expect(native.analyze).not.toHaveBeenCalled();
  } finally {
    act(() => settleConfirm(false));
  }
  await waitFor(() => expect(native.analyze).toHaveBeenCalledTimes(2));
  expect(native.analyze.mock.calls.map(([app]) => app.name)).toEqual([installed.name, demo.name]);
  expect(native.officialUninstall).not.toHaveBeenCalled();
});

it("holds an already claimed path through confirmation and the accepted uninstall", async () => {
  const actualConfirm = await vi.importActual<typeof import("../lib/confirm")>("../lib/confirm");
  const installed = { ...other, install_location: "C:\\Apps\\Other" };
  native.listApps.mockResolvedValue(inventory(demo, installed));
  native.requestConfirmEx.mockImplementationOnce(actualConfirm.requestConfirmEx);
  let deliverPath!: (path: string) => void;
  let finishUninstall!: (result: OfficialUninstallResult) => void;
  native.officialUninstall.mockImplementationOnce(() => new Promise(resolve => { finishUninstall = resolve; }));
  await mount();
  await waitFor(() => expect(pendingAnalysisEvent.listener).toBeDefined());
  native.takePendingAnalyze.mockImplementationOnce(() => new Promise(resolve => { deliverPath = resolve; }));
  act(() => pendingAnalysisEvent.listener?.());
  await waitFor(() => expect(deliverPath).toBeTypeOf("function"));
  act(() => software().listStartUninstall(demo));
  try {
    await waitFor(() => expect(getConfirm()?.message).toContain(demo.name));
    await act(async () => { deliverPath(installed.install_location); });
    expect(native.analyze).not.toHaveBeenCalled();
  } finally {
    act(() => settleConfirm(true));
  }
  await waitFor(() => expect(native.officialUninstall).toHaveBeenCalledWith(demo, "reviewed"));
  expect(native.analyze).not.toHaveBeenCalled();
  await act(async () => { finishUninstall({ ok: true, had_command: true, message: "finished" }); });
  await waitFor(() => expect(native.analyze).toHaveBeenCalledTimes(1));
  expect(native.analyze.mock.calls[0]?.[0]).toEqual(installed);
});

describe("read-only workspaces in the software page", () => {
  it("opens the read-only window list on the first click while desktop inventory is loading", async () => {
    let finish!: (snapshot: InstalledAppsSnapshot) => void;
    native.listApps.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    render(<App />);
    await screen.findByTestId("software", undefined, { timeout: 3000 });
    expect(software().loading).toBe(true);
    act(() => software().onShowInspector?.());
    try {
      await screen.findByText("DemoHelper.exe", undefined, { timeout: 1500 });
      expect(native.officialUninstall).not.toHaveBeenCalled();
      expect(native.analyze).not.toHaveBeenCalled();
    } finally {
      await act(async () => { finish(inventory(demo, other)); });
    }
    expect(software().loading).toBe(false);
    expect(screen.getByText("DemoHelper.exe")).toBeTruthy();
    fireEvent.click(screen.getByText(i18n.t().winBack, { exact:false }));
    await waitFor(() => expect(screen.queryByText("DemoHelper.exe")).toBeNull());
    expect(software().apps).toEqual([demo, other]);
  });

  async function identify() {
    act(() => software().onShowInspector?.());
    fireEvent.click(await screen.findByText("DemoHelper.exe", undefined, { timeout:3000 }));
    await screen.findByText(i18n.t().wsReview);
  }
  it("retains filter, batch selection and previous detail after both workspaces and a native drop", async () => {
    await mount();
    act(() => {
      software().onQuery("Demo");
      software().toggleMulti(appKey(other));
      software().selectApp(other);
    });
    await identify();
    await act(async () => native.drag?.({payload:{type:"drop",paths:[demo.install_location]}}));
    expect(native.analyze).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText(i18n.t().winBack,{exact:false}));
    await waitFor(()=>expect(screen.queryByText("DemoHelper.exe")).toBeNull());
    act(()=>software().onShowInventory?.());
    await screen.findByText(i18n.t().inventoryFirstHint,undefined,{timeout:3000});
    fireEvent.click(screen.getByText(i18n.t().backSoftware,{exact:false}));
    expect(software().q).toBe("Demo");
    expect(software().multi).toEqual(new Set([appKey(other)]));
    expect(detail().app).toEqual(other);
    expect(native.officialUninstall).not.toHaveBeenCalled();
  });
  it("returns a rechecked identity to normal details without running analysis",async()=>{
    await mount();await identify();
    fireEvent.click(screen.getByText(i18n.t().folderInspectShowApp));
    await screen.findByTestId("detail");
    expect(detail().app).toEqual(demo);
    expect(native.analyze).not.toHaveBeenCalled();
  });
  it("opens the original startup manager only on request",async()=>{
    await mount();await identify();
    fireEvent.click(screen.getByText(i18n.t().wsReview));
    await screen.findByText(i18n.t().wsEmpty);
    fireEvent.click(screen.getByText(i18n.t().wsManaged));
    await screen.findByTestId("startup");
    expect(native.officialUninstall).not.toHaveBeenCalled();
  });
  it.each(["button","escape","reject"])("withdraws a pending window review before a late response (%s)",async mode=>{
    const {api}=await import("../lib/api");
    let finish!:()=>void;
    vi.mocked(api.reviewBeforeUninstall).mockImplementationOnce(()=>new Promise((resolve,reject)=>{
      finish=()=>mode==="reject" ? reject(new Error("stale review")) :
        resolve({id:"late",locations:[],siblings:[],reasons:[]});
    }));
    await mount();
    await identify();
    fireEvent.click(screen.getByText(i18n.t().winReview));
    await waitFor(()=>expect(api.reviewBeforeUninstall).toHaveBeenCalledOnce());
    if(mode==="escape") fireEvent.keyDown(document,{key:"Escape"});
    else fireEvent.click(screen.getByRole("button",{name:i18n.t().cancel}));
    expect(screen.queryByText(i18n.t().winReview)).toBeNull();
    fireEvent.click(screen.getByText("DemoHelper.exe"));
    await screen.findByText(i18n.t().winReview);
    await act(async()=>finish());
    await waitFor(()=>expect(software().uninstallingKey).toBeNull());
    expect(native.requestConfirmEx).not.toHaveBeenCalled();
    expect(native.officialUninstall).not.toHaveBeenCalled();
    expect(native.fullCleanup).not.toHaveBeenCalled();
    expect(document.activeElement?.tagName).toBe("H1");
  });
  it("requires separate uninstall consent after the navigation check",async()=>{
    await mount();await identify();
    fireEvent.click(screen.getByText(i18n.t().winReview));
    await waitFor(()=>expect(native.requestConfirmEx).toHaveBeenCalledWith(expect.objectContaining({
      title:i18n.t().reviewVendorTitle,confirmLabel:expect.stringContaining(demo.version),
    })));
    expect(native.officialUninstall).not.toHaveBeenCalled();
  });
  it("can skip first save and go to a fresh orphan inspection",async()=>{
    await mount();act(()=>software().onShowInventory?.());
    fireEvent.click(await screen.findByText(i18n.t().inventoryOrphans,{exact:false}));
    await screen.findByTestId("orphans");
    expect(native.fullCleanup).not.toHaveBeenCalled();
  });
});
it("routes tool search and the space and activity pages without running cleanup", async () => {
  await mount();
  const L = i18n.t();
  const sidebar = within(screen.getByRole("navigation"));
  fireEvent.click(sidebar.getByRole("button", {name:L.navSpace}));
  await screen.findByTestId("more");
  expect(more().area).toBe("space");
  act(() => more().onShortcut?.("orphans"));
  await screen.findByTestId("orphans");
  expect(sidebar.getByRole("button", {name:L.navSpace}).getAttribute("aria-current")).toBe("page");
  fireEvent.click(sidebar.getByRole("button", {name:L.navRecords}));
  await screen.findByTestId("more");
  expect(more().area).toBe("records");
  fireEvent.keyDown(window, { ctrlKey: true, key: "k" });
  expect(more().area).toBe("more");
  expect(more().focusSearch).toBeGreaterThan(0);
  act(() => more().onSearchFocused?.());
  act(() => more().onShortcut?.("filter"));
  await screen.findByTestId("software");
  expect(software().openFilter).toBe(true);
  expect(native.officialUninstall).not.toHaveBeenCalled();
  expect(native.fullCleanup).not.toHaveBeenCalled();
});

it("retiring a hidden panel never clears an unrelated error with identical text", async () => {
  const { useAppCoreState } = await import("../hooks/useAppCoreState");
  const { useMoreHistory } = await import("../hooks/useMoreHistory");
  const { result } = renderHook(() => {
    const core = useAppCoreState();
    return {core, history: useMoreHistory(core.setError)};
  });
  native.history.mockRejectedValueOnce(new Error("read failure"));
  await act(async () => { await result.current.history.loadHistory(); });
  const message = result.current.core.error;
  expect(message).toBeTruthy();
  act(() => { result.current.core.setError(message); });
  act(() => result.current.history.closeHistory());
  expect(result.current.core.error).toBe(message);
});

describe("optional preferences", () => {
  it.each(["remova_cat", "remova_lang", "all", "object"])("remains interactive without %s", async key => {
    const read = Storage.prototype.getItem;
    const deny = () => { throw new DOMException("Read denied", "SecurityError"); };
    if (key === "object") vi.spyOn(window, "localStorage", "get").mockImplementation(deny);
    else vi.spyOn(Storage.prototype, "getItem").mockImplementation(function (this: Storage, name) {
      return key === "all" || key === name ? deny() : read.call(this, name);
    });
    render(<App />);
    await nav("software");
    await waitFor(() => expect(software().loading).toBe(false));
    expect(software().category).toBe("all");
    expect(software().filtered).toContainEqual(demo);
    expect(document.documentElement.lang).toBe(i18n.currentLang() === "zh" ? "zh-CN" : "en");
    expect(native.fullCleanup).not.toHaveBeenCalled();
  });

  it.each(["remova_cat", "remova_lang", "none"])("applies session choices when writes fail for %s", async key => {
    await mount();
    const write = Storage.prototype.setItem;
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (this: Storage, k, value) {
      if (key === k) throw new DOMException("Full", "QuotaExceededError");
      write.call(this, k, value);
    });
    fireEvent.click(screen.getByRole("button", { name: i18n.t().langToggle }));
    expect(document.documentElement.lang).toBe("en");
    expect(native.setTrayLanguage).toHaveBeenLastCalledWith("en");
    expect(screen.getByRole("button", { name: i18n.t().langToggle })).toBeTruthy();
    act(() => software().onCategory("recent"));
    expect(software().category).toBe("recent");
    fireEvent.click(screen.getByRole("button", { name: i18n.t().navHome }));
    const input = screen.getByRole("searchbox", { name: i18n.t().search });
    fireEvent.change(input, { target: { value: demo.publisher } });
    fireEvent.submit(input.closest("form")!);
    await screen.findByTestId("software");
    expect(software().q).toBe(demo.publisher);
    expect(software().category).toBe("all");
    expect(localStorage.getItem("remova_lang")).toBe(key === "remova_lang" ? "zh" : "en");
    expect(localStorage.getItem("remova_cat")).toBe(key === "remova_cat" ? null : "all");
    expect(native.officialUninstall).not.toHaveBeenCalled();
  });

  it.each(["zh", "en"] as const)("refreshes open details from %s without discarding the cache selection", async lang => {
    native.showRealDetail = true;
    native.scanAppCaches.mockResolvedValue({ scope: "one", profile: "C:\\Demo", rows: [
      { id: "web", kind: "web", path: "C:\\Demo\\Cache", bytes: "20", reason: null },
    ] });
    i18n.setLang(lang);
    await mount();
    await act(async () => software().selectApp(demo));
    const detail = within(document.querySelector<HTMLElement>("aside.software-detail")!);
    const toggle = () => fireEvent.click(screen.getByRole("button", { name: i18n.t().langToggle }));
    const actions = () => {
      expect(detail.getByRole("button", { name: i18n.t().detailInspect })).toBeTruthy();
      expect(detail.getByRole("button", { name: i18n.t().detailUninstall })).toBeTruthy();
    };
    actions();
    toggle();
    expect(i18n.currentLang()).not.toBe(lang);
    actions();
    fireEvent.click(detail.getByRole("button", { name: i18n.t().cacheOnlyAction }));
    const box = (await detail.findAllByRole<HTMLInputElement>("checkbox"))[0]!;
    fireEvent.click(box);
    toggle();
    actions();
    expect(detail.getByText(i18n.t().cacheProof)).toBeTruthy();
    expect(detail.getAllByRole<HTMLInputElement>("checkbox")[0]!.checked).toBe(true);
    expect(native.scanAppCaches).toHaveBeenCalledOnce();
    expect(native.officialUninstall).not.toHaveBeenCalled();
  });
});

it("keeps one visible manual update check while switching pages",async()=>{
  await mount();
  await nav("more");
  const before=native.checkLatestRelease.mock.calls.length;
  let finish!:()=>void;
  native.checkLatestRelease.mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve({ok:false,reason:"offline"});}));
  act(()=>{more().onCheckUpdate();more().onCheckUpdate();});
  expect(native.checkLatestRelease).toHaveBeenCalledTimes(before+1);
  await nav("software");
  expect(screen.getByRole("status",{name:i18n.t().versionCheck})).toBeTruthy();
  await act(async()=>finish());
  expect(screen.queryByRole("status",{name:i18n.t().versionCheck})).toBeNull();
  expect(native.openPath).not.toHaveBeenCalled();
});

it("keeps the missing app as the return target through the real leftovers page", async () => {
  const L = i18n.t();
  const { api } = await import("../lib/api");
  const folder = "C:\\Synthetic\\Old";
  const entry = { registry_key: "HKCU\\Old", aliases: [], name: "Former", source: "HKCU",
    version: "1", publisher: "Example", location: folder };
  const comparison = { id: "one", state: "ready" as const, previous: 1000, captured_at: 2000, path: "inventory.json",
    coverage: { status: "complete" as const, roots_scanned: 4, failed_roots: [] }, items: [],
    changes: [{ kind: "missing" as const, before: entry, after: null, moved: false, version_changed: false }] };
  vi.mocked(api.compareInventory).mockResolvedValueOnce(comparison).mockResolvedValueOnce({ ...comparison, id: "two" });
  vi.mocked(api.matchPrevious).mockResolvedValueOnce({ match: { candidate_id: "inventory-hint" } });
  native.showRealOrphanPage = true;
  native.orphanScan.mockReset().mockResolvedValueOnce({
    items: [{ ...scan.items[0]!, path: folder }], omitted: 0, cleanup_allowed: true, scope_revision: 778,
    location: { state: "located", item_index: 0 }, completeness: comparison.coverage,
  });
  await mount();
  act(() => software().onShowInventory?.());
  fireEvent.click(await screen.findByText(L.inventoryMatch));
  fireEvent.click(await screen.findByText(L.locateLeftover));
  await screen.findByText(L.locatedInventory);
  expect(native.orphanScan).toHaveBeenCalledExactlyOnceWith(expect.any(Number), false, "inventory-hint");
  expect(screen.getByLabelText<HTMLInputElement>(folder).checked).toBe(false);
  fireEvent.click(screen.getByText(L.backInventory, { exact: false }));
  await waitFor(() => expect(screen.getByText(L.inventoryMatch)).toBe(document.activeElement));
  expect(api.closeLeftoverLocator).toHaveBeenCalledWith("inventory-hint");
  expect(native.fullCleanup).not.toHaveBeenCalled();
});

it("returns from a stale restart lookup to the same software reminder", async () => {
  native.showRealOrphanPage = true;
  native.orphanScan.mockReset().mockResolvedValueOnce({ items: [], omitted: 0, cleanup_allowed: false,
    location: { state: "stale" }, completeness: { status: "failed", roots_scanned: 0, failed_roots: [] } });
  await mount();
  act(() => software().reviewNavigation!.onLocate!("review-hint", "exact-row"));
  await screen.findByText(i18n.t().locatorStale);
  fireEvent.click(screen.getByText(i18n.t().backReview, { exact: false }));
  await screen.findByTestId("software");
  expect(software().reviewNavigation?.returnRef).toBe("exact-row");
  act(() => software().reviewNavigation?.onReturned?.());
  expect(software().reviewNavigation?.returnRef).toBeUndefined();
});

it.each(["software", "more", "early", "home", "tools"] as const)("returns a sidebar lookup to its dialog over %s", async scenario => {
  const page = scenario === "tools" || scenario === "more" ? "more" : "software";
  const L = i18n.t();
  const { api } = await import("../lib/api");
  const folder = "C:\\Example\\Former";
  const row = { id: 7, name: "Old", version: "1", review_ref: "from-dialog", has_location: true };
  vi.mocked(api.pendingUninstallReviews).mockResolvedValue([row]);
  vi.mocked(api.checkPendingUninstallReview).mockResolvedValueOnce("removed");
  vi.mocked(api.matchPendingInstall).mockResolvedValueOnce({ match: { candidate_id: "jump" } });
  native.showRealOrphanPage = true;
  native.orphanScan.mockReset().mockResolvedValueOnce({
    items: [{ ...scan.items[0]!, path: folder }], omitted: 0, cleanup_allowed: true, scope_revision: 779,
    location: { state: "located", item_index: 0 },
    completeness: { status: "complete", roots_scanned: 4, failed_roots: [] },
  });
  try {
    await mount();
    if (page !== "software") await nav(page);
    const sidebar = screen.getByRole("button", {name:L.homePending});
    if (scenario === "home") {
      fireEvent.click(screen.getByRole("button", {name:L.navHome}));
      const button = await screen.findByRole("button", {name:L.homeOpenPending});
      button.focus();
      fireEvent.click(button);
    } else if (scenario === "tools") {
      const button = document.createElement("button");
      screen.getByTestId("more").append(button);
      button.focus();
      act(() => more().onShortcut!("pending"));
    } else {
      sidebar.focus();
      fireEvent.click(sidebar);
    }
    const dialog = await screen.findByRole("dialog", { name: L.homePending });
    fireEvent.click(await within(dialog).findByText(L.pendingReviewCheck));
    const find = await within(dialog).findByText(L.pendingLocate);
    find.focus();
    fireEvent.click(find);
    const label = await screen.findByText(L.locatedReview);
    expect.soft(label.closest(".remova-orphan-item")?.contains(document.activeElement)).toBe(true);
    expect.soft(document.activeElement?.getAttribute("aria-label")).toContain(folder);
    let finish!: () => void;
    if (scenario === "early") {
      vi.mocked(api.pendingUninstallReviews).mockImplementation(() => new Promise(resolve => {
        finish = () => resolve([row]);
      }));
    }
    fireEvent.click(screen.getByText(L.backReview, { exact: false }));
    const restored = await screen.findByRole("dialog", { name: L.homePending });
    if (scenario === "early") {
      fireEvent.click(within(restored).getByText(L.pendingClose));
      await act(async () => finish());
      vi.mocked(api.pendingUninstallReviews).mockResolvedValue([row]);
      sidebar.focus();
      fireEvent.click(sidebar);
      const reopened = await screen.findByRole("dialog", { name: L.homePending });
      await within(reopened).findByText(L.pendingReviewCheck);
      expect(document.activeElement).toBe(within(reopened).getByText(L.pendingClose));
    } else {
      const check = await within(restored).findByText(L.pendingReviewCheck);
      await waitFor(() => expect(document.activeElement).toBe(check));
    }
    if (scenario === "software" || scenario === "home") fireEvent.keyDown(document, {key:"Escape"});
    else fireEvent.click(screen.getByText(L.pendingClose));
    expect(screen.queryByRole("dialog", {name:L.homePending})).toBeNull();
    expect(document.activeElement).toBe(sidebar);
    expect(software().reviewNavigation?.returnRef).toBeUndefined();
    expect(native.fullCleanup).not.toHaveBeenCalled();
  } finally {
    vi.mocked(api.pendingUninstallReviews).mockResolvedValue([]);
  }
});
