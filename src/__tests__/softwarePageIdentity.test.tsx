// @vitest-environment jsdom
import { cleanupItemKey } from "../lib/cleanupPlan";
import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { api } from "../lib/api";
import type { ComponentProps } from "react";
import type { FullCleanupReport, InstalledApp } from "../types";
import { t } from "../i18n";

// The integration suite mocks SoftwarePage wholesale, so its own identity
// resolution (and the module-level report cache that survives navigating away)
// was never executed. This suite renders the real component.
vi.mock("../lib/api", () => ({
  api: {
    pendingUninstallReviews: vi.fn(async () => []),
    verifyCleanup: vi.fn(async () => []),
    listCleanupHistory: vi.fn(async () => []),
    aiExplain: vi.fn(),
    getAiConfig: vi.fn(),
    backupSessions: vi.fn(async () => []),
  },
}));
vi.mock("../components/DeepRegistryCheck", () => ({
  DeepRegistryCheck: () => null,
}));

import { cacheReportApp, clearReportAppCache } from "../lib/reportAppCache";
import { SoftwarePage } from "../components/SoftwarePage";
import { appKey } from "../lib/appKey";
import { visibleReport } from "../lib/reportVisibility";
import { startReportReview, reviewSessionFor, recordReviewRound, reviewVerdictFor } from "../lib/rescanRounds";
import { auditEvidence } from "../lib/resultReview";

const demo: InstalledApp = {
  name: "Demo",
  version: "1",
  publisher: "Acme",
  install_location: "C:\\Apps\\Demo",
  uninstall_string: "un.exe",
  quiet_uninstall_string: "",
  source: "HKLM64",
  registry_key: "demo",
  estimated_size_kb: 100,
  install_date: "",
  display_icon: "",
};

const report: FullCleanupReport = {
  app_name: "Demo",
  app_key: appKey(demo),
  dry_run: false,
  backup_dir: "",
  uninstall_ok: false,
  uninstall_message: "ok",
  deleted: 1,
  failed: 1,
  skipped: 0,
  aborted: false,
  restore_point_ok: true,
  restore_point_msg: "",
  errors: [],
  item_details: [
    { path: "C:\\Apps\\Demo\\locked.exe", kind: "file", status: "failed", message: "locked" },
  ],
};

function props(over: Partial<ComponentProps<typeof SoftwarePage>> = {}) {
  return {
    apps: [demo],
    filtered: [demo],
    loading: false,
    q: "",
    category: "all" as const,
    sortCol: "name" as const,
    sortDesc: false,
    selected: demo,
    multi: new Set<string>(),
    uninstallingKey: null,
    sizeOf: () => 100,
    sortBy: vi.fn(),
    selectApp: vi.fn(),
    setSelected: vi.fn(),
    toggleMulti: vi.fn(),
    listStartUninstall: vi.fn(),
    listAnalyze: vi.fn(),
    listForceClean: vi.fn(),
    listIgnoreApp: vi.fn(),
    listIgnorePublisher: vi.fn(),
    appKey,
    setMulti: vi.fn(),
    setScan: vi.fn(),
    scanning: false,
    scan: null,
    useOfficial: true,
    setUseOfficial: vi.fn(),
    busy: false,
    onCleanup: vi.fn(),
    onDryRun: vi.fn(),
    dryRunning: false,
    onBack: vi.fn(),
    onAiExplain: vi.fn(),
    aiBusy: false,
    aiEnabled: false,
    aiRisk: null,
    setAiRisk: vi.fn(),
    aiSummaryNote: null,
    aiReportBusy: false,
    aiReportNote: null,
    onRegenerateAiReport: vi.fn(),
    ignoreSuggestions: [],
    onIgnoreApplied: vi.fn(),
    onDismissIgnore: vi.fn(),
    residualFromUninstall: false,
    uninstallReviews: [],
    uninstallStage: "idle" as const,
    report,
    setReport: vi.fn(),
    checkupOpen: false,
    checkup: null,
    checkupOrphanBusy: false,
    checkupScanStatus: null,
    checkupOrphanCount: 0,
    checkupOrphanCompleteness: null,
    checkupOrphanScan: vi.fn(),
    onGoOrphans: vi.fn(),
    setCheckupOpen: vi.fn(),
    error: null,
    setError: vi.fn(),
    selectedPaths: new Set<string>(),
    setSelectedPaths: vi.fn(),
    onOpenSettings: vi.fn(),
    onCopilotApplyFilter: vi.fn(),
    kindFilter: null,
    setKindFilter: vi.fn(),
    riskFilter: null,
    setRiskFilter: vi.fn(),
    detailPanel: null,
    ...over,
  } as unknown as ComponentProps<typeof SoftwarePage>;
}

describe("SoftwarePage report identity", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    // The report cache is module-level; without a reset a case inherits the
    // previous case's identities and the suite becomes order-dependent.
    clearReportAppCache();
  });

  // RTL auto-cleanup is not enabled for this suite, so a previous render would
  // otherwise stay mounted and every query would match twice.
  afterEach(() => {
    cleanup();
  });

  it("offers rescan for a report whose app is still listed", () => {
    render(<SoftwarePage {...props()} />);
    expect(screen.getAllByText("重新扫描该应用").length).toBeGreaterThan(0);
  });

  it("keeps rescan available after the app leaves the list and the page remounts", () => {
    // First mount: the app is still present, so the identity is cached.
    const { unmount } = render(<SoftwarePage {...props()} />);
    expect(screen.getAllByText("重新扫描该应用").length).toBeGreaterThan(0);
    unmount();

    // The uninstall removed the app from the refreshed list, and the reducer
    // cleared `selected`. A page-local cache would be empty after this
    // remount, dropping rescan/lock actions for a report that is still shown.
    const listAnalyze = vi.fn();
    render(
      <SoftwarePage
        {...props({ apps: [], filtered: [], selected: null, listAnalyze })}
      />,
    );
    expect(screen.getAllByText("重新扫描该应用").length).toBeGreaterThan(0);
  });

  it("does not attribute one report's identity to a different app", () => {
    const other: InstalledApp = { ...demo, name: "Other", registry_key: "other" };
    const foreignReport = { ...report, app_name: "Other", app_key: appKey(other) };
    render(
      <SoftwarePage
        {...props({ apps: [], filtered: [], selected: null, report: foreignReport })}
      />,
    );
    // No cached identity exists for this report and the app is gone, so the
    // rescan action must not be offered from another report's cached identity.
    expect(screen.queryByText("重新扫描该应用")).toBeNull();
  });

  it("wires the real cleanup action for a selected scan row", () => {
    const item = {
      path: "C:\\Apps\\Demo\\leftover.bin",
      kind: "file" as const,
      score: 90,
      confidence: "confirmed" as const,
      risk: "low" as const,
      reason: "leftover",
      evidence: [],
      shared: false,
      service_bound: false,
      user_data: false,
      user_library: false,
      size_kb: 1,
      size_capped: false,
      bucket: null,
    };
    const scan = {
      app_name: "Demo",
      app_key: appKey(demo),
      items: [item],
      degraded: [],
    };
    const onCleanup = vi.fn();
    const { container } = render(
      <SoftwarePage
        {...props({
          scan,
          selectedPaths: new Set([cleanupItemKey(item)]),
          onCleanup,
        })}
      />,
    );
    const button = container.querySelector(".scan-actions-cleanup");
    expect(button).toBeTruthy();
    (button as HTMLButtonElement).click();
    expect(onCleanup).toHaveBeenCalledTimes(1);
  });

  it("offers a cancel action while a cleanup is in progress", () => {
    const item = {
      path: "C:\\Apps\\Demo\\leftover.bin",
      kind: "file" as const,
      score: 90,
      confidence: "confirmed" as const,
      risk: "low" as const,
      reason: "leftover",
      evidence: [],
      shared: false,
      service_bound: false,
      user_data: false,
      user_library: false,
      size_kb: 1,
      size_capped: false,
      bucket: null,
    };
    const scan = {
      app_name: "Demo",
      app_key: appKey(demo),
      items: [item],
      degraded: [],
    };
    const onCancelCleanup = vi.fn();
    const { container } = render(
      <SoftwarePage
        {...props({
          scan,
          selectedPaths: new Set([cleanupItemKey(item)]),
          dryRunning: true,
          onCancelCleanup,
        })}
      />,
    );
    const button = container.querySelector(".scan-actions-cancel");
    expect(button).toBeTruthy();
    (button as HTMLButtonElement).click();
    expect(onCancelCleanup).toHaveBeenCalledTimes(1);
  });

  it("dismisses the error banner through its real button", () => {
    const setError = vi.fn();
    render(<SoftwarePage {...props({ error: "locked file", setError })} />);
    screen.getByRole("button", { name: "知道了" }).click();
    expect(setError).toHaveBeenCalledWith(null);
  });

  it("dismisses the AI risk banner through its real button", () => {
    const setAiRisk = vi.fn();
    render(
      <SoftwarePage
        {...props({
          aiRisk: "vendor cache",
          scan: { app_name: "Demo", app_key: appKey(demo), items: [], degraded: [] },
          setAiRisk,
        })}
      />,
    );
    const banner = screen.getByText("vendor cache").closest("div")!;
    (banner.querySelector("button") as HTMLButtonElement).click();
    expect(setAiRisk).toHaveBeenCalledWith(null);
  });

  it("renders the post-uninstall residual notice for scanning, empty and unknown scans", () => {
    const listAnalyze = vi.fn();
    const base = props({ report: null, listAnalyze });
    const { rerender } = render(
      <SoftwarePage {...base} uninstallReviews={[{ app: demo, receipt: 42, rescan: { phase: "scanning" } }]} scanning />,
    );
    expect(screen.getAllByText(/^分析中/).length).toBeGreaterThan(0);
    rerender(
      <SoftwarePage
        {...base}
        uninstallReviews={[{ app: demo, receipt: 42, rescan: { phase: "complete", count: 0 } }]}
        scan={{ app_name: "Demo", app_key: appKey(demo), items: [], degraded: [] }}
      />,
    );
    expect(screen.getByText(/本次复扫未发现关联残留/)).toBeTruthy();
    rerender(<SoftwarePage {...base} selected={null} uninstallReviews={[{ app: demo, receipt: 42, rescan: { phase: "not_started" } }]} />);
    expect(screen.getByText(/剩余关联项尚未核对/)).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain(demo.name);
    fireEvent.click(screen.getByRole("button", { name: t().reportRescanApp + " · Demo" }));
    expect(listAnalyze).toHaveBeenCalledWith(demo, { fromUninstall: true, uninstallReview: 42 });
    rerender(<SoftwarePage {...base} selected={{ ...demo, source: "HKLM32" }}
      uninstallReviews={[{ app: demo, receipt: 42, rescan: { phase: "cancelled" } }]} />);
    expect(screen.getByText(t().uninstallRescanCancelled)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: t().reportRescanApp + " · Demo" }));
    expect(listAnalyze).toHaveBeenLastCalledWith(demo, { fromUninstall: true, uninstallReview: 42 });
  });

  it("keeps the report rescan state and target tied to the report identity", () => {
    const other = { ...demo, source: "HKLM32" as const };
    const listAnalyze = vi.fn();
    const base = props({ apps: [other], selected: other, listAnalyze, report: { ...report, failed: 0, uninstall_ok: true, uninstall_review: 42 } });
    const { rerender } = render(<SoftwarePage {...base} uninstallReviews={[{ app: other, receipt: 72, rescan: { phase: "scanning" } }]} />);
    expect(screen.getByText(t().cleanupRescanUnknown)).toBeTruthy();
    expect(screen.queryByText(t().cleanupRescanRunning)).toBeNull();
    rerender(<SoftwarePage {...base} uninstallReviews={[{ app: demo, receipt: 42, rescan: { phase: "cancelled" } }]} />);
    expect(screen.getByText(t().uninstallRescanCancelled)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: t().reportRescanApp }));
    expect(listAnalyze).toHaveBeenCalledWith(demo, expect.objectContaining({ afterCleanup: true, keepReport: true, uninstallReview: 42 }));
  });

  it("ties a filtered report to the original receipt and keeps its rescan",()=>{
    const current={...report,failed:0,uninstall_ok:true,uninstall_review:42,
      item_details:[{...report.item_details[0]!,path:"D:\\Hidden\\cache"}]};
    startReportReview(current,demo);
    const original=reviewSessionFor(current)!;
    const prior={items:[{path:"D:\\Shown",kind:"dir" as const,score:50,confidence:"suspected" as const,risk:"medium" as const,reason:"cache",evidence:[]}],complete:true};
    recordReviewRound(original,prior);
    recordReviewRound(original,prior);
    const shown=visibleReport(current,[demo],demo,[],[],["D:\\Hidden"],"ignored")!;
    expect(shown.app_key).toBeUndefined();
    const listAnalyze=vi.fn();
    render(<SoftwarePage {...props({apps:[],selected:null,listAnalyze,report:shown,
      uninstallReviews:[{app:demo,receipt:42,rescan:{phase:"complete",count:3}}]})}/>);
    expect(screen.queryByText(t().cleanupRescanUnknown)).toBeNull();
    fireEvent.click(screen.getByRole("button",{name:t().reportRescanApp}));
    expect(listAnalyze).toHaveBeenCalledWith(demo,expect.objectContaining({uninstallReview:42,afterCleanup:true}));
    const passed=listAnalyze.mock.calls[0]![1].reviewSession;
    expect(passed).toBe(original);
    recordReviewRound(passed,{items:[],complete:true});
    expect(auditEvidence(shown as FullCleanupReport).rescan).toMatchObject({rounds:3,candidates:0});
    expect(reviewVerdictFor(original).state).toBe("diverged");
    recordReviewRound(passed,{items:[],complete:false});
    expect(reviewVerdictFor(original).state).toBe("incomplete_round");
  });

  it.each([false,true])("shows restart protection failures independently of identity visibility (%s)",hidden=>{
    const full={...report,aborted:true,reboot_pending:true,reboot_gate_persisted:false,uninstall_message:"restart required"};
    const shown=visibleReport(full,[demo],demo,[],hidden?[demo.name]:[],[],"ignored");
    const view=render(<SoftwarePage {...props({report:shown})}/>);
    expect(screen.getAllByRole("alert").some(a=>a.textContent?.includes(t().rebootGateNotPersisted))).toBe(true);
    view.rerender(<SoftwarePage {...props({report:{...full,reboot_gate_persisted:true}})}/>);
    expect(screen.queryByText(t().rebootGateNotPersisted)).toBeNull();
  });

  it("does not reuse an uninstall report for a replacement with the same registration key", () => {
    const replacement = { ...demo, version: "2", install_location: "C:\\Apps\\Demo2" };
    const listAnalyze = vi.fn();
    render(<SoftwarePage {...props({ apps: [replacement], selected: replacement, listAnalyze,
      report: { ...report, uninstall_ok: true, uninstall_review: 42 },
      uninstallReviews: [{ app: demo, receipt: 42, rescan: { phase: "not_started" } }],
    })} />);
    expect(screen.queryByRole("button", { name: t().reportRescanApp })).toBeNull();
    expect(listAnalyze).not.toHaveBeenCalled();
  });

  it("expires a cached report identity after 24 hours", () => {
    vi.useFakeTimers();
    try {
      const app = { ...demo, name: "TtlApp", registry_key: "ttl-app" };
      const rep = { ...report, app_name: app.name, app_key: appKey(app) };
      vi.setSystemTime(new Date("2026-10-23T00:00:00Z"));
      const first = render(
        <SoftwarePage {...props({ apps: [app], filtered: [app], selected: null, report: rep })} />,
      );
      first.unmount();
      vi.setSystemTime(new Date("2026-10-24T01:00:00Z"));
      render(<SoftwarePage {...props({ apps: [], filtered: [], selected: null, report: rep })} />);
      expect(screen.queryByText("重新扫描该应用")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("evicts the oldest cached report identity after 64 reports", () => {
    const first = { ...demo, name: "CacheFirst", registry_key: "cache-first" };
    const firstReport = { ...report, app_name: first.name, app_key: appKey(first) };
    const mounted = render(
      <SoftwarePage {...props({ apps: [first], filtered: [first], selected: null, report: firstReport })} />,
    );
    mounted.unmount();
    for (let i = 0; i < 65; i++) {
      const app = { ...demo, name: `Cache${i}`, registry_key: `cache-${i}` };
      cacheReportApp(`${app.name}\u0000${appKey(app)}`, app);
    }
    render(<SoftwarePage {...props({ apps: [], filtered: [], selected: null, report: firstReport })} />);
    expect(screen.queryByText("重新扫描该应用")).toBeNull();
  });
});

it.each(["escape","button"])("returns focus to the software hint after dismissing it with %s",mode=>{
  render(<SoftwarePage {...props({report:null,selected:null})}/>);
  const opener=screen.getByRole("button",{name:t().guided});
  fireEvent.click(opener);
  const close=screen.getByRole("button",{name:t().closeGuide});
  close.focus();
  if(mode==="escape")fireEvent.keyDown(close,{key:"Escape"});
  else fireEvent.click(close);
  expect(document.activeElement).toBe(opener);
});

it("returns focus to the visible trigger before a menu action opens a dialog", () => {
  const open = vi.fn();
  render(<SoftwarePage {...props({ onShowInventory:open })}/>);
  const summary = screen.getByLabelText(t().moreBrowseTools);
  fireEvent.click(summary);
  const item = screen.getByRole("button", { name:t().inventoryTitle });
  item.focus();
  fireEvent.click(item);
  expect(open).toHaveBeenCalledTimes(1);
  expect(document.activeElement === summary).toBe(true);
  fireEvent.click(summary);
  expect(screen.getByRole("button", {name:t().aiSettings})).toBeTruthy();
});

it("indexes inventory once across a long review session and disambiguates equal names", () => {
  const apps = Array.from({length:1000}, (_, i) => ({...demo, registry_key:String(i)}));
  let reads = 0;
  const uninstallReviews = Array.from({length:100}, (_, i) => ({
    app: {...demo, registry_key:"gone"+i, version:String(i), get name() { reads++; return i < 2 ? "Both" : "Unique"+i; }},
    receipt:i+1, rescan:{phase:"not_started" as const}
  }));
  const key = vi.fn(appKey);
  render(<SoftwarePage {...props({apps, filtered:[], appKey:key, uninstallReviews})}/>);
  expect(screen.getByText(/Both · 1 ·/)).toBeTruthy();
  expect(screen.getByText(/Unique99$/)).toBeTruthy();
  expect(key.mock.calls.length).toBeLessThan(3000);
  expect(reads).toBeLessThan(1500);
});

afterEach(cleanup);

function sizeInventory() {
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(560);
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(1100);
}
afterEach(() => vi.restoreAllMocks());

it("shows batch checkboxes only on request and never starts a job just by changing mode", () => {
  sizeInventory();
  const page = props({ selected: null, report: null, batchCleanup: vi.fn() });
  render(<SoftwarePage {...page} />);
  expect(screen.queryByRole("checkbox", { name: demo.name })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: t().batchMode }));
  expect(screen.getByRole("checkbox", { name: demo.name })).toHaveProperty("checked", false);
  fireEvent.click(screen.getByRole("button", { name: t().batchExit }));
  expect(screen.queryByRole("checkbox", { name: demo.name })).toBeNull();
  expect(page.batchCleanup).not.toHaveBeenCalled();
});

it("opens details for apps without an uninstaller", () => {
  sizeInventory();
  const app = { ...demo, uninstall_string: "" };
  const page = props({ selected: null, report: null, apps: [app], filtered: [app] });
  render(<SoftwarePage {...page} />);
  fireEvent.click(screen.getByRole("button", { name: t().inspectApp }));
  expect(page.selectApp).toHaveBeenCalledWith(app);
  expect(page.listStartUninstall).not.toHaveBeenCalled();
  expect(page.listForceClean).not.toHaveBeenCalled();
});

it("checks the saved model before offering a query and opens its settings", async () => {
  const settings = vi.fn();
  const cfg = {enabled:true, provider:"openai", base_url:"https://example.org/v1",model:"demo",
    allow_cloud_paths:false,has_api_key:false,ready:false};
  vi.mocked(api.getAiConfig).mockResolvedValueOnce(cfg).mockResolvedValueOnce({...cfg,has_api_key:true,ready:true});
  render(<SoftwarePage {...props({report:null,aiEnabled:true,onOpenAi:settings})}/>);
  fireEvent.click(screen.getByRole("button",{name:t().smartFilter}));
  await waitFor(()=>expect(api.getAiConfig).toHaveBeenCalledOnce());
  expect(screen.queryByRole("textbox",{name:t().smartFilter})).toBeNull();
  const setup = await screen.findByText(t().filterSetup);
  fireEvent.click(within(setup.closest<HTMLElement>(".filter-setup")!).getByRole("button",{name:t().aiSettings}));
  expect(settings).toHaveBeenCalledOnce();
  fireEvent.click(screen.getByRole("button",{name:t().smartFilter}));
  expect(await screen.findByRole("textbox",{name:t().smartFilter})).toBe(document.activeElement);
  expect(api.getAiConfig).toHaveBeenCalledTimes(2);
  expect(screen.getByText(/example\.org/).textContent).toMatch(/40/);
  fireEvent.click(screen.getByRole("button", {name:t().filterLocal}));
  expect(screen.getByText(t().localFilterTitle)).toBeTruthy();
  expect(screen.queryByText(/example\.org/)).toBeNull();
});

it("keeps offline filters opt-in and never sends a query on a config error",async()=>{
  vi.mocked(api.getAiConfig).mockRejectedValueOnce(new Error("private marker"));
  render(<SoftwarePage {...props({report:null,onOpenAi:vi.fn()})}/>);
  fireEvent.click(screen.getByRole("button",{name:t().smartFilter}));
  fireEvent.click(await screen.findByRole("button",{name:/仅用本地筛选|Use local filters/}));
  expect(screen.getByRole("textbox",{name:t().smartFilter})).toBeTruthy();
  expect(screen.queryByText("private marker")).toBeNull();
  expect(api.aiExplain).not.toHaveBeenCalled();
});

it.each(["retry","resume"] as const)("returns focus to the current %s action after preflight closes",intent=>{
  const action=intent==="retry"?t().batchRetryFailed:t().batchResume;
  const base=props({report:null,showBatchSummary:true,batching:false,batchTotal:1,
    batchResults:[{app:demo,key:appKey(demo),name:demo.name,status:intent==="retry"?"failed":"not_run",detail:""}],
    retryFailedBatch:vi.fn(),batchActions:{ids:[1],current:1,choose:vi.fn(),resume:vi.fn(),single:vi.fn(),check:vi.fn()}});
  const view=render(<SoftwarePage {...base}/>);
  const trigger=screen.getByRole("button",{name:action});
  trigger.focus();
  fireEvent.click(trigger);
  view.rerender(<SoftwarePage {...base} batching batchCurrent={t().batchChecking}/>);
  view.rerender(<SoftwarePage {...base}/>);
  expect(document.activeElement).toBe(screen.getByRole("button",{name:action}));
});

it("does not steal focus from a filter when a batch finishes",()=>{
  const base=props({report:null,showBatchSummary:true,batching:false,batchTotal:1,
    batchResults:[{app:demo,key:appKey(demo),name:demo.name,status:"failed",detail:""}],
    retryFailedBatch:vi.fn(),batchActions:{ids:[1],current:1,choose:vi.fn(),resume:vi.fn(),single:vi.fn(),check:vi.fn()}});
  const view=render(<SoftwarePage {...base}/>);
  fireEvent.click(screen.getByRole("button",{name:t().batchRetryFailed}));
  view.rerender(<SoftwarePage {...base} batching batchCurrent={demo.name}/>);
  const search=view.container.querySelector<HTMLInputElement>('input[placeholder]')!;
  search.focus();
  expect(document.activeElement).toBe(search);
  view.rerender(<SoftwarePage {...base} batchResults={[{...base.batchResults[0]!,status:"ok"}]}/>);
  expect(document.activeElement).toBe(search);
});
