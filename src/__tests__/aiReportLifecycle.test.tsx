// @vitest-environment jsdom
import { appKey } from "../lib/appKey";
import { startReportReview } from "../lib/rescanRounds";
import type { InstalledApp } from "../types";
import { useEffect } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useAiScanNarrative } from "../hooks/useAiScanNarrative";
import { useAiPanelState } from "../hooks/useAiPanelState";
import { ReportPanel } from "../components/ReportPanel";
import { api } from "../lib/api";
import { currentLang, setLang, t } from "../i18n";
import { toast } from "../lib/toast";
import type { CleanupReport, FullCleanupReport, ReportBriefRequest, ScanResult } from "../types";

vi.mock("../lib/api", () => ({ api: { aiSummarizeReport: vi.fn(), aiExplain: vi.fn(async () => []) } }));

function deferred() {
  let resolve!: (value: string | null) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<string | null>((ok, fail) => { resolve = ok; reject = fail; });
  return { promise, resolve, reject };
}
const pending: (ReturnType<typeof deferred> & { language: string; input: ReportBriefRequest })[] = [];
const recipient = { provider:"ollama", model:"demo", base_url:"http://localhost:11434/v1", allow_cloud_paths:false };
const apps = ["Fixture", "Other", "Editor"].map(name => ({ name, registry_key:name, source:"HKLM64", publisher:"" } as InstalledApp));
const report: FullCleanupReport = { app_name: "Fixture", app_key:appKey(apps[0]!), dry_run: false, backup_dir: "", uninstall_ok: false,
  uninstall_message: "", deleted: 1, failed: 0, skipped: 0, delayed: 0, aborted: false,
  restore_point_ok: false, restore_point_msg: "", errors: [], item_details: [] };
type Props = { report: FullCleanupReport | CleanupReport | null; enabled: boolean; revision: number; model?:number; scan?: ScanResult | null };
const chrome = { clearAiSummary: vi.fn(), clearRiskFilter: vi.fn() };
const setAiSummaryNote = vi.fn();
let latest: ReturnType<typeof useAiScanNarrative> & ReturnType<typeof useAiPanelState>;

function Harness(props: Props) {
  const state = useAiPanelState();
  const narrative = useAiScanNarrative({ scan: props.scan ?? null, apps,
    selected: apps.find(app => app.name === props.scan?.app_name) ?? null, report: props.report, aiRecipient: recipient,
    aiEnabled: props.enabled, aiConfigVersion:props.model, aiBusy: state.aiBusy, aiReportBusy: state.aiReportBusy,
    langVer: props.revision, L: t(), setAiBusy: state.setAiBusy, setAiNotes: state.setAiNotes,
    setAiSummaryNote, setAiReportBusy: state.setAiReportBusy, setAiReportNote: state.setAiReportNote,
    scanUi: chrome, aiActions: state.actions });
  useEffect(() => { latest = { ...state, ...narrative }; });
  return props.report && <ReportPanel report={props.report} aiEnabled={props.enabled}
    aiReportBusy={state.aiReportBusy} aiReportNote={state.aiReportNote}
    aiReportError={narrative.aiReportError} aiReportAvailable={narrative.aiReportAvailable} aiRecipient={recipient}
    onDismiss={() => {}} onRegenerate={() => { void narrative.runAiReport(); }} />;
}

beforeEach(() => {
  pending.length = 0;
  vi.clearAllMocks();
  setLang("zh");
  vi.mocked(api.aiSummarizeReport).mockImplementation(input => {
    const request = { ...deferred(), language: currentLang(), input };
    pending.push(request);
    return request.promise;
  });
});
afterEach(() => { cleanup(); toast.clear(); setLang("zh"); });

const switches = (["zh", "en"] as const).flatMap(from =>
  (["resolve", "reject"] as const).flatMap(outcome =>
    (["before", "after"] as const).map(order => ({ from, to: from === "zh" ? "en" as const : "zh" as const, outcome, order }))));

it.each(switches)("keeps report ownership on $from to $to when the old request $outcome settles $order the new one", async ({ from, to, outcome, order }) => {
  setLang(from);
  const view = render(<Harness report={report} enabled revision={0} />);
  expect(pending).toHaveLength(0);
  act(() => { void latest.runAiReport(); });
  expect(pending).toHaveLength(1);
  expect(latest.aiReportBusy).toBe(true);
  setLang(to);
  view.rerender(<Harness report={report} enabled revision={1} />);
  expect(pending).toHaveLength(1);
  act(() => { void latest.runAiReport(); });
  expect(pending.map(request => request.language)).toEqual([from, to]);
  expect(screen.getByRole<HTMLButtonElement>("button", { name: t().aiReportBusy }).disabled).toBe(true);
  await act(async () => { await latest.runAiReport(); });
  expect(pending).toHaveLength(2);
  const settleOld = async () => { await act(async () => {
    if (outcome === "resolve") pending[0]!.resolve("old-language result");
    else pending[0]!.reject(new Error("old-language failure"));
  }); };
  if (order === "before") {
    await settleOld();
    expect(latest.aiReportBusy).toBe(true);
    expect(latest.aiReportNote).toBeNull();
  }
  await act(async () => { pending[1]!.resolve("current-language result"); });
  if (order === "after") await settleOld();
  expect(latest.aiReportBusy).toBe(false);
  expect(latest.aiReportNote).toBe("current-language result");
  expect(screen.getByText("current-language result")).toBeTruthy();
  expect(screen.queryByText("old-language result")).toBeNull();
  expect(screen.getByRole<HTMLButtonElement>("button", { name: t().aiReportSummary }).disabled).toBe(false);
  expect(pending).toHaveLength(2);
});


it.each(["unregistered","missing receipt","hidden"] as const)("keeps %s evidence local",async kind=>{
  const { visibleReport } = await import("../lib/reportVisibility");
  const target = kind === "hidden" ? apps[0]! : {
    ...apps[0]!, source:kind === "missing receipt" ? "Monitor" : "Independent", registry_key:"",
  };
  const item = {...report, app_key:appKey(target)};
  startReportReview(item, target);
  const projected = kind === "hidden" ? visibleReport(item,apps,null,[],[target.name],[],"hidden") : item;
  render(<Harness report={projected} enabled revision={0}/>);
  expect(screen.queryByRole("button",{name:t().aiReportSummary})).toBeNull();
  await act(async()=>latest.runAiReport());
  expect(api.aiSummarizeReport).not.toHaveBeenCalled();
});


it("keeps summaries for verified monitoring sessions and refuses anonymous targets", async () => {
  const monitor = { name:"Install changes", registry_key:"", publisher:"", source:"Monitor" } as InstalledApp;
  const tracked = {...report, app_name:monitor.name, app_key:appKey(monitor), report_id:"verified"};
  startReportReview(tracked, monitor);
  const view = render(<Harness report={tracked} enabled revision={0}/>);
  expect(api.aiSummarizeReport).not.toHaveBeenCalled();
  act(() => { void latest.runAiReport(); });
  expect(api.aiSummarizeReport).toHaveBeenCalledWith(expect.anything(),monitor,recipient,"verified");
  await act(async () => pending[0]!.resolve("ready"));
  const unbound = {...report, app_key:undefined};
  view.rerender(<Harness report={unbound} enabled revision={0}/>);
  expect(screen.getByText(t().aiReportLocalOnly)).toBeTruthy();
  expect(screen.queryByRole("button",{name:t().aiReportSummary})).toBeNull();
  await act(async () => latest.runAiReport());
  expect(api.aiSummarizeReport).toHaveBeenCalledOnce();
});


it.each(["zh", "en"] as const)("shows the current destination and data choices before generating in %s", async lang => {
  setLang(lang);
  const { ScanActionsBar } = await import("../components/ScanActionsBar");
  const L = t();
  const scan: ScanResult = { app_name:"Editor", items:[{path:"Cache",kind:"dir",score:90,confidence:"confirmed",risk:"low",reason:"",evidence:[]}] };
  const risk = vi.fn(), explain = vi.fn();
  const renderBar = (allow:boolean, enabled = true) => <ScanActionsBar scan={scan} selectedPaths={new Set()}
    scanning={false} dryRunning={false} residualFromUninstall={false} busy={false} useOfficial={false}
    aiRecipient={enabled ? {provider:"openai",model:"demo",base_url:"https://service.example/v1",allow_cloud_paths:allow} : null}
    aiEnabled={enabled} aiExplainCount={1} aiBusy={false} onBack={vi.fn()} onUseOfficial={vi.fn()} onDryRun={vi.fn()}
    onCleanup={vi.fn()} onAiRisk={risk} onAiExplain={explain}/>;
  const view = render(renderBar(false));
  expect(screen.getByText(/service.example/)).toBeTruthy();
  expect(screen.getByText(L.aiScopeNoPaths)).toBeTruthy();
  expect(screen.getByText(L.aiScopeRisk(0))).toBeTruthy();
  expect(screen.getByText(L.aiScopeExplain(1))).toBeTruthy();
  view.rerender(renderBar(true));
  expect(screen.getByText(L.aiScopeMasked)).toBeTruthy();
  expect(screen.queryByText(L.aiScopeNoPaths)).toBeNull();
  view.rerender(renderBar(false, false));
  expect(screen.queryByText(/service.example/)).toBeNull();
  expect(risk).not.toHaveBeenCalled();
  expect(explain).not.toHaveBeenCalled();
});

it("keeps only the newest report across repeated language switches and same-turn manual retries", async () => {
  const view = render(<Harness report={report} enabled revision={0} />);
  expect(pending).toHaveLength(0);
  act(() => { void latest.runAiReport(); });
  for (const [revision, lang] of [[1, "en"], [2, "zh"], [3, "en"]] as const) {
    setLang(lang);
    view.rerender(<Harness report={report} enabled revision={revision} />);
    act(() => { void latest.runAiReport(); });
    expect(pending).toHaveLength(revision + 1);
  }
  await act(async () => { pending[3]!.resolve("newest"); });
  await act(async () => { pending[2]!.reject(new Error("superseded")); pending[1]!.resolve("old en"); pending[0]!.resolve("old zh"); });
  expect(latest.aiReportNote).toBe("newest");
  expect(latest.aiReportBusy).toBe(false);
  act(() => { void latest.runAiReport(); void latest.runAiReport(); });
  expect(pending).toHaveLength(5);
  expect(latest.aiReportBusy).toBe(true);
  await act(async () => { pending[4]!.resolve("manual"); });
  expect(latest.aiReportNote).toBe("manual");
  expect(latest.aiReportBusy).toBe(false);
});

it.each(["resolve", "reject"] as const)("retires a report on disable and waits for a manual retry on enable after old %s", async outcome => {
  const view = render(<Harness report={report} enabled revision={0} />);
  expect(pending).toHaveLength(0);
  act(() => { void latest.runAiReport(); });
  view.rerender(<Harness report={report} enabled={false} revision={0} />);
  expect(latest.aiReportBusy).toBe(false);
  expect(latest.aiReportNote).toBeNull();
  setLang("en");
  view.rerender(<Harness report={report} enabled={false} revision={1} />);
  await act(async () => { await latest.runAiReport(); });
  expect(pending).toHaveLength(1);
  view.rerender(<Harness report={report} enabled revision={1} />);
  expect(pending).toHaveLength(1);
  act(() => { void latest.runAiReport(); });
  expect(pending.map(request => request.language)).toEqual(["zh", "en"]);
  await act(async () => {
    if (outcome === "resolve") pending[0]!.resolve("disabled old result");
    else pending[0]!.reject(new Error("disabled old failure"));
  });
  expect(latest.aiReportBusy).toBe(true);
  expect(latest.aiReportNote).toBeNull();
  await act(async () => { pending[1]!.resolve("enabled"); });
  expect(latest.aiReportNote).toBe("enabled");
  expect(latest.aiReportBusy).toBe(false);
});

it("ties a request to the current report and ignores completion after dismissal", async () => {
  const view = render(<Harness report={report} enabled revision={0} />);
  expect(pending).toHaveLength(0);
  act(() => { void latest.runAiReport(); });
  const other = { ...report, app_name: "Other", app_key: appKey(apps[1]!), deleted: 2 };
  view.rerender(<Harness report={other} enabled revision={0} />);
  expect(pending).toHaveLength(1);
  act(() => { void latest.runAiReport(); });
  expect(pending.map(request => [request.input.appName, request.input.deleted])).toEqual([["Fixture", 1], ["Other", 2]]);
  await act(async () => { pending[0]!.resolve("wrong report"); });
  expect(latest.aiReportBusy).toBe(true);
  expect(latest.aiReportNote).toBeNull();
  view.rerender(<Harness report={null} enabled revision={0} />);
  await act(async () => { pending[1]!.resolve("dismissed report"); await latest.runAiReport(); });
  expect(latest.aiReportBusy).toBe(false);
  expect(latest.aiReportNote).toBeNull();
  expect(pending).toHaveLength(2);
});

it.each(["resolve", "reject"] as const)("finishes the same-language request on %s and allows one manual regeneration", async outcome => {
  render(<Harness report={report} enabled revision={0} />);
  act(() => {void latest.runAiReport();});
  await act(async () => {
    if (outcome === "resolve") pending[0]!.resolve("initial");
    else pending[0]!.reject(new Error("provider failed"));
  });
  expect(latest.aiReportBusy).toBe(false);
  const button = screen.getByRole<HTMLButtonElement>("button", { name: t().aiReportSummary });
  expect(button.disabled).toBe(false);
  fireEvent.click(button);
  fireEvent.click(button);
  expect(pending).toHaveLength(2);
  await act(async () => { pending[1]!.resolve("retry"); });
  expect(latest.aiReportBusy).toBe(false);
  expect(screen.getByText("retry")).toBeTruthy();
});

it("does not retire an unchanged report when the residual scan changes", async () => {
  const view = render(<Harness report={report} enabled revision={0} />);
  expect(pending).toHaveLength(0);
  act(() => { void latest.runAiReport(); });
  const scan: ScanResult = { app_name: "Fixture", items: [{ path: "C:\\Apps\\Fresh", kind: "dir",
    score: 90, confidence: "confirmed", risk: "low", reason: "", evidence: [] }] };
  view.rerender(<Harness report={report} enabled revision={0} scan={scan} />);
  await act(async () => { pending[0]!.resolve("same report"); });
  expect(pending).toHaveLength(1);
  expect(api.aiExplain).not.toHaveBeenCalled();
  await act(async () => { await Promise.all([latest.runAiExplain(), latest.runAiExplain()]); });
  expect(api.aiExplain).toHaveBeenCalledOnce();
  expect(latest.aiReportBusy).toBe(false);
  expect(latest.aiReportNote).toBe("same report");
});

it("does not request an AI summary for a preview", async () => {
  const preview: CleanupReport = { app_name: "Fixture", dry_run: true, uninstall_command: [],
    uninstall_message: "", deleted_planned: 1, skipped: 0, errors: [], item_details: [] };
  render(<Harness report={preview} enabled revision={0} />);
  await act(async () => { await latest.runAiReport(); });
  expect(pending).toHaveLength(0);
  expect(latest.aiReportBusy).toBe(false);
});

it("releases a failed current-language request and lets the report button retry", async () => {
  const view = render(<Harness report={report} enabled revision={0} />);
  expect(pending).toHaveLength(0);
  act(() => { void latest.runAiReport(); });
  setLang("en");
  view.rerender(<Harness report={report} enabled revision={1} />);
  expect(pending).toHaveLength(1);
  act(() => { void latest.runAiReport(); });
  await act(async () => { pending[1]!.reject(new Error("current provider failed")); });
  expect(latest.aiReportBusy).toBe(false);
  expect(latest.aiReportNote).toBeNull();
  expect(screen.getByText(t().aiReportFailed)).toBeTruthy();
  const retry = screen.getByRole<HTMLButtonElement>("button", { name: t().aiReportSummary });
  expect(retry.disabled).toBe(false);
  fireEvent.click(retry);
  expect(pending).toHaveLength(3);
  await act(async () => { pending[0]!.resolve("obsolete"); });
  expect(latest.aiReportBusy).toBe(true);
  expect(latest.aiReportNote).toBeNull();
  await act(async () => { pending[2]!.resolve("retried in English"); });
  expect(latest.aiReportBusy).toBe(false);
  expect(screen.getByText("retried in English")).toBeTruthy();
  expect(screen.queryByText(t().aiReportFailed)).toBeNull();
});

it.each([true,false])("invalidates only outstanding work on model changes and re-enable (reject=%s)", async fail => {
  const scan: ScanResult = { app_name:"Editor", items:[{path:"Cache",kind:"dir",score:90,confidence:"confirmed",risk:"low",reason:"",evidence:[]}] };
  const view = render(<Harness report={report} enabled scan={scan} revision={0} />);
  const job = deferred();
  vi.mocked(api.aiExplain).mockImplementationOnce(async () => {
    await job.promise;
    return [{path:"Cache",summary:"old model",suggest_check:false}];
  });
  expect(api.aiExplain).not.toHaveBeenCalled();
  act(() => {void latest.runAiExplain();void latest.runAiExplain();});
  view.rerender(<Harness report={report} enabled model={1} scan={scan} revision={0} />);
  view.rerender(<Harness report={report} enabled={false} model={1} scan={scan} revision={1} />);
  view.rerender(<Harness report={report} enabled model={1} scan={scan} revision={1} />);
  await act(async () => {if(fail)job.reject(new Error("old model"));else job.resolve("old model");});
  expect(api.aiExplain).toHaveBeenCalledOnce();
  expect(pending).toHaveLength(0);
  expect(latest.aiNotes).toEqual({});
  expect(latest.aiBusy).toBe(false);
});
