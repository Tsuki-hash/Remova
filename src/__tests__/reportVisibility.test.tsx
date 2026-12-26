import { buildReportAiRequest } from "../lib/aiNarrative";
// @vitest-environment jsdom
import { afterEach, it, expect, vi } from "vitest";
import { render, cleanup, fireEvent, act, waitFor } from "@testing-library/react";
import { visibleReport, recoveryFor } from "../lib/reportVisibility";
import { appCoreReducer, initialAppCoreState } from "../hooks/reducers/appCore";
import { setLang, t } from "../i18n";
import { appKey } from "../lib/appKey";
import { visibleHistory, historyRecordDetail, historyIndex } from "../lib/historyRecord";
import { observation } from "../lib/batchSession";
import { buildAuditJson, buildAuditMarkdown } from "../lib/exportAuditReport";
import { buildHtmlReport } from "../lib/exportHtmlReport";
import { auditEvidence, reviewStore } from "../lib/resultReview";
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
afterEach(()=>{cleanup();vi.restoreAllMocks();});

it.each(["variable","rule","short","unavailable"])("hides retained batch identities until current path decisions arrive (%s)",async mode=>{
  const {api}=await import("../lib/api");
  const location=mode==="short"?"C:\\APPFOL~1\\Sensitive":mode==="rule"?"C:\\Apps\\Sensitive":"%APPS%\\Sensitive";
  const target={...app,name:"HiddenCaption",install_location:location};
  const rule=mode==="rule"?"%APPS%\\Sensitive":"C:\\Apps\\Sensitive";
  const row={app:target,key:appKey(target),name:target.name,detail:location,status:"unknown" as const,operationId:7,
    previous:{...report,app_name:target.name,app_key:appKey(target)}};
  const rows=[row];
  let settle!:()=>void;
  const check=vi.spyOn(api,"ignoredPathFlags").mockImplementationOnce(()=>new Promise((resolve,reject)=>{
    settle=()=>mode==="unavailable"?reject(new Error("inventory:rules")):resolve([true]);
  })).mockResolvedValue([false]);
  const panel=(paths:string[])=><BatchSummaryPanel results={rows} rules={{publishers:[],names:[],paths}}
    onDismiss={vi.fn()} onRetryFailed={vi.fn()} />;
  const view=render(panel([rule]));
  expect(view.container.textContent).not.toContain(target.name);
  expect(check).toHaveBeenCalledWith([location],[rule]);
  await act(async()=>settle());
  expect(view.container.textContent).not.toContain(target.name);
  expect(view.container.innerHTML).not.toContain(location);
  view.rerender(panel([rule+"Lite"]));
  await waitFor(()=>expect(view.container.textContent).toContain(target.name));
  view.rerender(panel([]));
  expect(view.container.textContent).toContain(location);
});
it.each(["names", "publishers", "paths"] as const)(
  "withdraws hidden identities and preserves recovery for %s",
  (type) => {
    const value = [
      type === "names" ? app.name : type === "publishers" ? app.publisher : app.install_location,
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
      { type:"ignore/set", value:{names:[],publishers:[],paths:[],[type]:value} },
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
    if (type !== "names") expect(visibleReport(other, ...args)).toBe(other);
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
    { type: "ignore/set", value: {paths:["d:/shared"],names:[],publishers:[]} },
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

it.each(["summary","detail","moved"])("checks focus through batch retry (%s)",async mode=>{
  const {api}=await import("../lib/api");
  const L=t();
  const location="%APPS%\\Sensitive";
  const target={...app,name:"HiddenCaption",install_location:mode!=="detail"?location:"D:\\Fixture"};
  const row={app:target,key:appKey(target),name:target.name,detail:"",status:"failed" as const,
    report:{...report,app_name:target.name,app_key:appKey(target),item_details:[{...report.item_details[0]!,path:location}]}};
  let finish!:(flags:boolean[])=>void;
  const check=vi.spyOn(api,"ignoredPathFlags").mockRejectedValueOnce(new Error("inventory:rules"))
    .mockResolvedValueOnce([]).mockImplementationOnce(()=>new Promise(resolve=>{finish=resolve;}));
  const replay=vi.fn();
  const view=render(<BatchSummaryPanel results={[row]} rules={{publishers:[],names:[],paths:["D:\\Other"]}}
    onDismiss={vi.fn()} onRetryFailed={replay} />);
  if(mode==="detail") fireEvent.click(view.getByText(L.rvRecord));
  const sensitive=mode==="detail"?location:target.name;

  for(let i=0;i<2;i++){
    const retry=await view.findByRole("button",{name:L.retry});
    expect(check).toHaveBeenCalledTimes(i+1);
    expect(view.container.textContent).not.toContain(sensitive);
    retry.focus(); expect(document.activeElement).toBe(retry);
    await act(async()=>{fireEvent.click(retry);});
    expect(document.activeElement).toBe(retry);
    if (i===1) {
      expect(retry.getAttribute("aria-disabled")).toBe("true");
      fireEvent.click(retry);
      expect(check).toHaveBeenCalledTimes(3);
    }
  }
  const other=view.getByRole("button",{name:L.batchDismiss});
  if(mode==="moved") other.focus();
  await act(async()=>finish([false]));
  await waitFor(()=>expect(view.container.textContent).toContain(sensitive));
  expect(view.queryByText(L.inventoryRules)).toBeNull();
  expect(check).toHaveBeenCalledTimes(3);
  expect(replay).not.toHaveBeenCalled();
  if(mode==="moved") expect(document.activeElement).toBe(other);
  else {
    expect(document.activeElement).not.toBe(document.body);
    expect(view.container.contains(document.activeElement)).toBe(true);
  }
});

it.each(["summary","detail"])("retries an unavailable batch path decision without replaying cleanup (%s)",async mode=>{
  const {api}=await import("../lib/api");
  const L=t();
  const location="%APPS%\\Sensitive";
  const target={...app,name:"HiddenCaption",install_location:mode==="summary"?location:"D:\\Fixture"};
  const row={app:target,key:appKey(target),name:target.name,detail:"",status:"failed" as const,
    report:{...report,app_name:target.name,app_key:appKey(target),item_details:[{...report.item_details[0]!,path:location}]}};
  const check=vi.spyOn(api,"ignoredPathFlags").mockRejectedValueOnce(new Error("inventory:rules"))
    .mockResolvedValueOnce([]).mockResolvedValue([false]);
  const replay=vi.fn();
  const view=render(<BatchSummaryPanel results={[row]} rules={{publishers:[],names:[],paths:["D:\\Other"]}}
    onDismiss={vi.fn()} onRetryFailed={replay} />);
  if(mode==="detail") fireEvent.click(view.getByText(L.rvRecord));
  const sensitive=mode==="detail"?location:target.name;
  for(let i=0;i<2;i++){
    const retry=await view.findByRole("button",{name:L.retry});
    expect(check).toHaveBeenCalledTimes(i+1);
    expect(view.container.textContent).not.toContain(sensitive);
    await act(async()=>{fireEvent.click(retry);});
  }
  await waitFor(()=>expect(view.container.textContent).toContain(sensitive));
  expect(view.queryByText(L.inventoryRules)).toBeNull();
  expect(check).toHaveBeenCalledTimes(3);
  expect(replay).not.toHaveBeenCalled();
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

it.each([true,false])("keeps restricted rows withheld and remaps verification after filtering, full paths %s", (includeUserPaths) => {
  const source = {
    ...report, deleted:2, errors:["D:\\ignored\\error"], uninstall_message:"ok", restore_point_msg:"",
    item_details:["ok","personal:review","personal data check incomplete","ignored","PATH entry removed"].map((message,i)=>({
      ...report.item_details[0]!, message, path:["D:\\ignored","D:\\personal","D:\\uncertain","D:\\private","D:\\ordinary"][i]!,
      status:i===0 || i===4 ? "deleted" as const : "skipped" as const,
    })),
  };
  const store=reviewStore(source);
  store.value={...store.value,phase:"complete",round:2,results:{0:"present",4:"removed"},beforeExit:true,deepRound:1,deepPhase:"complete"};
  const masked=visibleReport(source,[app],app,[],[],["D:/ignored"],"hidden")!;
  expect(auditEvidence(masked)).toMatchObject({removed:1,present:1,scopes:[{row:3,result:"removed"}],registry:{before_exit:true}});
  const json=buildAuditJson(masked,0,null,{includeUserPaths});
  expect(json.report).toMatchObject({backup_present:true,backup_verified:true,error_count:1});
  const md=buildAuditMarkdown(masked,0,null,{includeUserPaths});
  const html=buildHtmlReport(masked,t());
  for (const text of [JSON.stringify(json),md,html]) {
    expect(text).toContain("ordinary");
    expect(text).not.toMatch(/D:\\+(?:ignored|personal|uncertain|private)|ExampleApp-session/i);
    expect(text).toContain("withheld");
  }
  const all=visibleReport(source,[app],app,[],[app.name],[],"hidden")!;
  expect(auditEvidence(all)).toMatchObject({removed:1,present:1,round:2,scopes:[]});
  expect(visibleReport(source,[app],app,[],[],[],"hidden")).toBe(source);
});

it("masks both attempts and action names for only the ignored installation", () => {
  const results=[app,twin].map((a,i)=>({
    app:a, key:appKey(a), name:a.name, detail:a.install_location, operationId:i+1,
    status:"unknown" as const, report:{...report, app_key:appKey(a)}, previous:report,
  }));
  const panel=(publishers:string[])=><BatchSummaryPanel results={results} rules={{publishers,names:[]}}
    onDismiss={vi.fn()} onRetryFailed={vi.fn()} />;
  const view=render(panel([]));
  expect(view.container.textContent).toContain(app.install_location);
  view.rerender(panel([app.publisher]));
  expect(view.container.innerHTML).not.toContain(app.install_location);
  expect(view.container.textContent).toContain(twin.install_location);
  expect(view.container.querySelectorAll("details")).toHaveLength(1);
  view.rerender(panel([]));
  expect(view.container.textContent).toContain(app.install_location);
});
it("withdraws history names and session suffixes without changing identity or same-second disambiguation", () => {
  const rows=["one", "two"].map(id=>({id,app_name:app.name,created_at:"2026-10-25T01:02:03Z",
    backup_dir:report.backup_dir,deleted:1,failed:0}));
  const visible=rows.map(row=>visibleHistory(row,[app.name.toUpperCase()],"hidden"));
  expect(JSON.stringify(visible)).not.toContain(app.name);
  expect(visible.map(row=>row.id)).toEqual(["one","two"]);
  expect(new Set(visible.map(row=>historyRecordDetail(row,visible,t()))).size).toBe(2);
  expect(visibleHistory(rows[0]!,[],"hidden")).toBe(rows[0]);
});

it.each(["zh","en"] as const)("retains independent warnings for a recovered and masked batch in %s",lang=>{
  setLang(lang);
  try {
    const L=t();
    for (const mode of ["1641","3010","history","all"]) {
      const reboot=mode==="1641" || mode==="all";
      const review=mode==="3010" || mode==="all";
      const history=mode==="history" || mode==="all";
      const current={...report,errors:[],failed:0,uninstall_ok:true,
        uninstall_message:reboot?"official uninstaller initiated reboot; residual cleanup skipped":
          review?"uninstaller finished (reboot required): msiexec.exe":"ok",
        reboot_pending:reboot,reboot_gate_persisted:!reboot, review_record_failed:review,history_save_failed:history};
      const row:BatchItemResult={app,key:appKey(app),name:app.name,detail:"",status:"unknown",operationId:21};
      const found=observation(row,current,null);
      expect(found.readOnly).toBe(true);
      expect(found.status).toBe(reboot||review?"reboot":"ok");
      expect(observation(row,{...current,app_key:"different"},null)).toBe(row);
      for(const hidden of [false,true]){
        const view=render(<BatchSummaryPanel results={[found]} rules={{names:[],paths:[],publishers:hidden?[app.publisher]:[]}}
          onRetryFailed={vi.fn()} onDismiss={vi.fn()} />);
        const text=view.container.textContent;
        expect(text.includes(L.rebootGateNotPersisted)).toBe(reboot);
        expect(text.includes(L.pendingReviewSaveFailed)).toBe(review);
        expect(text.includes(L.cleanupHistorySaveFailed)).toBe(history);
        if(hidden){expect(text).not.toContain(app.name);expect(text).not.toContain(app.install_location);}
        view.unmount();
      }
    }
  } finally {setLang("zh");}
});

it.each([true,false])("exposes partial removal without disclosing the removed item's location, masked %s", hidden=>{
  const source={...report,errors:[],uninstall_message:"",restore_point_msg:"",
    item_details:[{...report.item_details[0]!,message:"partial removal; ownership changed"}]};
  const output=visibleReport(source,[app],app,[],hidden?[app.name]:[],[],"ignored")!;
  for(const summaryOnly of [true,false]){
    const json=buildAuditJson(output,0,null,{summaryOnly,includeUserPaths:true});
    expect(json.report).toMatchObject({partial_removal:true});
    expect(buildAuditMarkdown(output,0,null,{summaryOnly})).toMatch(/partial removal/i);
    expect(JSON.stringify(json)).not.toContain("C:\\\\One");
  }
  expect(buildHtmlReport(output,t())).toContain(t().partialOwnershipChange);
  expect(buildAuditJson({...source,item_details:[]},0,null).report).not.toMatchObject({partial_removal:true});
});

it.each([false,true])("withholds unverifiable rows in every output with full paths %s",includeUserPaths=>{
  const rows=["User: unexpected type for Path User","Machine: unexpected type for Path Machine",
    "uninstall registration could not be verified","unrelated diagnostic","ordinary error",
    "cannot stat path: access is denied","reparse point","cannot stat path: unexpected diagnostic"].map((message,i)=>({
      ...report.item_details[0]!,message,kind:i<2?"path":i===2?"registry":"dir",
      ...(i===3?{disposition:"unverified" as const}:{}),path:i===4?"D:\\ordinary":"D:\\private-marker"+i,
  }));
  const source={...report,item_details:rows,errors:[],uninstall_message:"",restore_point_msg:""};
  for(const paths of [[],["D:\\private-marker0"],[]]){
    const shown=visibleReport(source,[app],app,[],[],paths,"hidden")!;
    for(const text of [JSON.stringify(buildAuditJson(shown,0,null,{includeUserPaths})),
      buildAuditMarkdown(shown,0,null,{includeUserPaths}),buildHtmlReport(shown,t()),JSON.stringify(buildReportAiRequest(shown))]){
      expect(text).not.toContain("private-marker");
      expect(text).toContain("ordinary");
    }
  }
});

it("does not walk collapsed batch details or offer hidden attempts",()=>{
  let reads=0;
  const rows=Array.from({length:64},(_,i)=>({
    app,key:String(i),name:app.name,detail:"",status:i%2?"failed" as const:"not_run" as const,
    report:{...report,item_details:Array.from({length:500},()=>({
      ...report.item_details[0]!,get path(){reads++;return "D:\\private";},
    }))},
  }));
  const renderRows=(names:string[])=> <BatchSummaryPanel results={rows} rules={{names,publishers:[],paths:["D:\\private"]}}
    actions={{ids:[1],current:1,choose:vi.fn(),resume:vi.fn(),check:vi.fn(),single:vi.fn()}}
    onRetryFailed={vi.fn()} onDismiss={vi.fn()} />;
  const view=render(renderRows([]));
  expect(reads).toBe(0);
  expect(view.container.textContent).toContain(t().batchRetryFailed);
  view.rerender(renderRows([app.name]));
  expect(view.container.textContent).not.toContain(t().batchRetryFailed);
  expect(view.container.textContent).not.toContain(t().batchResume);
  view.rerender(renderRows([]));
  expect(view.container.textContent).toContain(t().batchResume);
  expect(reads).toBe(0);
});
