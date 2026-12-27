import { describe, expect, it, vi } from "vitest";
import type { BatchItemResult } from "../components/BatchPanels";
import type { InstalledApp, FullCleanupReport } from "../types";
import { appKey } from "../lib/appKey";
import { applyExclusions, candidates, checkedList, confirmAttempt, mergeAttempt, observation } from "../lib/batchSession";
import { api } from "../lib/api";
import * as confirm from "../lib/confirm";

const apps = ["A","B","C","D"].map(key => ({
  name: ["C","D"].includes(key) ? "Same" : key, version:"1", source:"HKLM64",
  registry_key:key, install_location:"C:\\Apps\\" + key, uninstall_string:key+".exe",
} as InstalledApp));
function row(app:InstalledApp,status:"not_run" | "ok" | "review" | "failed" | "unknown"):BatchItemResult {
  return { app, key:appKey(app),name:app.name,status,detail:"",dispatched:status!=="not_run" };
}
const initial = apps.map((app,i) => row(app, (["ok","failed","not_run","not_run"] as const)[i]!));
const state = { account:"same", rules:"v1", stamps:["1","2"], states:["ready","changed"] as ("ready"|"changed")[] };
const ids = (list: {app:InstalledApp}[]) => list.map(x=>x.app.registry_key);
describe("session batches", () => {
  it("preserves a deferred continuation but enforces actual preflight results", () => {
    const [a,b,c] = apps as [InstalledApp,InstalledApp,InstalledApp];
    const rows = [row(a,"not_run"),row(b,"not_run"),row(c,"not_run")];
    const held = applyExclusions(rows,[
      {app:a,reason:"excluded"}, {app:b,reason:"ignored"}, {app:c,reason:"changed"},
    ],2,"resume");
    expect(ids(candidates(held,"resume"))).toEqual(["A"]);
    expect(held[0]).toEqual(rows[0]);
    expect(held.slice(1).map(x=>x.readOnly)).toEqual([true,true]);
    expect(candidates(held,"retry")).toEqual([]);
  });
  it.each([
    ["cleanup cancelled",true,0,"skipped","cancelled"],
    ["backup failed for 1 item(s); aborted",true,0,"failed",undefined],
    ["failed",false,1,"failed",undefined],
    ["ok",false,0,"ok",undefined],
  ] as const)("preserves the final outcome for recovered %s", (message,aborted,failed,status,reason)=>{
    const unknown={...row(apps[0]!,"unknown"),operationId:42};
    const report={app_key:unknown.key,uninstall_ok:!aborted,uninstall_message:message,aborted,failed,errors:[],
      item_details:[],deleted:1,skipped:0,delayed:0,backup_dir:""} as unknown as FullCleanupReport;
    const observed=observation(unknown,report,null);
    expect(observed.status).toBe(status);
    expect(observed.status === "skipped" ? observed.skipReason : undefined).toBe(reason);
    expect(observed.readOnly).toBe(true);
    expect(candidates([observed],"retry")).toEqual([]);
    expect(candidates([observed],"resume")).toEqual([]);
  });
  it.each([true,false])("preserves the other group and never repeats success, retry first %s", retryFirst => {
    let rows = initial;
    const done = new Set(["A"]);
    const order: ("retry"|"resume")[] = retryFirst ? ["retry","resume"] : ["resume","retry"];
    for (const intent of order) {
      const targets = candidates(rows,intent);
      expect(ids(targets)).toEqual(intent==="retry" ? ["B"] : ["C","D"]);
      const attempt=targets.map(x=>x.app);
      for (const target of attempt) {
        expect(done.has(target.registry_key)).toBe(false);
        done.add(target.registry_key);
      }
      rows=mergeAttempt(rows,attempt,attempt.map(app=>row(app,"ok")),2);
    }
    expect(rows.map(x=>x.status)).toEqual(["ok","ok","ok","ok"]);
    expect(mergeAttempt(rows,[apps[1]!],[row(apps[1]!,"failed")],1)).toEqual(rows);
  });
  it("does not transfer receipts, a manual review or an unknown result into the resume group", () => {
    let rows=mergeAttempt(initial,apps.slice(2),[row(apps[2]!,"review"),initial[3]!],1);
    expect(ids(candidates(rows,"resume"))).toEqual(["D"]);
    expect(ids(candidates(rows,"retry"))).toEqual(["B"]);
    rows=mergeAttempt(rows,[apps[3]!],[],2);
    expect(rows[3]!.status).toBe("unknown");
    expect(candidates(rows,"resume")).toEqual([]);
    const receipt={...initial[3]!,uninstallReview:42};
    expect(candidates([receipt],"resume")).toEqual([]);
    expect(candidates([{...initial[1]!,officialDone:true}],"retry")).toEqual([]);
    expect(ids(candidates([...initial,initial[3]!],"resume"))).toEqual(["C","D"]);
    const fresh=checkedList(candidates(initial,"resume"),state);
    expect(ids(fresh.accepted)).toEqual(["C"]);
    expect(ids(fresh.excluded)).toEqual(["D"]);
    expect(()=>checkedList([],state,"changed")).toThrow();
    expect(()=>checkedList(candidates(initial,"resume"),state,"other")).toThrow();
  });
  it.each(["new", "resume", "retry"] as const)("rejects a replacement during %s even with identical fields",async intent=>{
    const target = {app:apps[0]!,stamp:intent === "new" ? undefined : "133900000000000001"};
    const check=vi.spyOn(api,"prepareBatch")
      .mockResolvedValueOnce({...state,stamps:["133900000000000001"],states:["ready"]})
      .mockResolvedValue({...state,stamps:["133900000000000002"],states:["ready"]});
    const ask=vi.spyOn(confirm,"requestConfirmEx").mockResolvedValue({ok:true,checked:false});
    try {
      expect(await confirmAttempt([target],intent,undefined,()=>true,()=>true)).toBeUndefined();
      expect(ask).toHaveBeenCalledOnce();
      expect(checkedList([{...target,stamp:"1"}],{...state,states:["ready"],stamps:["2"]}).accepted).toHaveLength(0);
    } finally { check.mockRestore();ask.mockRestore(); }
  });
  it("makes a new confirmation after a change and keeps cancellation read-only", async () => {
    const check=vi.spyOn(api,"prepareBatch").mockResolvedValueOnce({...state,states:["ready","ready"]}).mockResolvedValue(state);
    const ask=vi.spyOn(confirm,"requestConfirmEx").mockResolvedValueOnce({ok:true,checked:false}).mockResolvedValue({ok:false,checked:false});
    const action=vi.spyOn(api,"fullCleanup");
    try {
      const result=await confirmAttempt(candidates(initial,"resume"),"resume",undefined,()=>true,()=>true);
      expect(result).toBeUndefined();
      expect(ask).toHaveBeenCalledTimes(2);
      const message=ask.mock.calls[1]![0].message!;
      expect(message).toContain("C:\\Apps\\C");
      expect(message).toContain("C:\\Apps\\D");
      expect(action).not.toHaveBeenCalled();
    } finally { check.mockRestore(); ask.mockRestore(); action.mockRestore(); }
  });
  it("keeps the last executed report across repeated pre-write aborts", () => {
    const app=apps[1]!;
    const original={report_id:"executed",deleted:1,failed:1,aborted:false} as FullCleanupReport;
    const aborted={report_id:"stopped",deleted:0,aborted:true} as FullCleanupReport;
    let rows:BatchItemResult[]=[{...row(app,"failed"), number:4, operationId:33, report:original}];
    for (const attempt of [2,3]) {
      rows=mergeAttempt(rows,[app],[{...row(app,"failed"),operationId:32+attempt,report:aborted}],attempt);
      expect(rows[0]?.previous).toBe(original);
      expect(rows[0]).toMatchObject({report:aborted, number:4,operationId:32+attempt});
    }
    rows=mergeAttempt(rows,[app],[row(app,"failed")],4);
    expect(rows[0]?.previous).toBe(original);
  });
  it("late exit is read-only and can only update an unknown row", () => {
    const later={ok:true,had_command:true,message:"uninstaller finished: verified"};
    const updated=observation(row(apps[1]!,"unknown"),null,later);
    expect(updated.readOnly).toBe(true);
    const prior={...row(apps[1]!,"unknown"),report:{uninstall_status:"observing"} as FullCleanupReport};
    expect(observation(prior,null,later).report?.uninstall_status).toBe("ok");
    expect(prior.report.uninstall_status).toBe("observing");
    expect(observation(initial[0]!,null,later)).toBe(initial[0]!);
    expect(candidates([updated],"retry")).toEqual([]);
  });
});

it.each([true, false])("checks recovered batches while collapsed, late exit %s", async (late) => {
  const item = {...row(apps[1]!, "unknown"), operationId: 51};
  const recovered = {
    app_key: item.key, report_id: "receipt", uninstall_message: "ok", deleted: 80,
    item_details: Array.from({length:80}, (_,i)=>({path:String(i), status:"deleted"})),
  } as FullCleanupReport;
  const launch = late ? {ok:true, had_command:true, message:"ok"} : null;
  vi.spyOn(api,"beginAssociationScan").mockResolvedValue(1);
  vi.spyOn(api,"cancelAssociationScan").mockResolvedValue(true);
  const verify = vi.spyOn(api,"verifyCleanupReport").mockImplementation(async (_id, rows)=>
    rows.map(row=>({row,state:"removed" as const})));
  try {
    expect(observation(item, {...recovered, app_key:"other"}, launch)).toBe(item);
    const different = {...item,report:{...recovered,report_id:"different"}};
    expect(observation(different, recovered, launch)).toBe(different);
    expect(verify).not.toHaveBeenCalled();
    const next=observation(item,recovered,launch);
    const {beginReview,auditEvidence}=await import("../lib/resultReview");
    await vi.waitFor(()=>expect(auditEvidence(next.report!).removed).toBe(80));
    beginReview(next.report!);
    expect(verify.mock.calls.map(args=>args[1].length)).toEqual([64,16]);
  } finally {vi.restoreAllMocks();}
});

it("uses the language at each batch confirmation after preflight", async () => {
  const { setLang, t } = await import("../i18n");
  vi.stubGlobal("localStorage", {setItem: vi.fn()});
  const check = vi.spyOn(api,"prepareBatch").mockImplementationOnce(async () => {
    setLang("en");
    return { ...state, states:["ready","ready"] };
  }).mockImplementationOnce(async () => { setLang("zh"); return state; });
  const ask = vi.spyOn(confirm, "requestConfirmEx").mockResolvedValueOnce({ok:true,checked:false})
    .mockResolvedValueOnce({ ok:false, checked:false });
  try {
    setLang("zh");
    expect(await confirmAttempt(candidates(initial,"resume"),"resume",undefined,()=>true,()=>true)).toBeUndefined();
    expect(ask).toHaveBeenCalledTimes(2);
    expect(ask.mock.calls[1]![0].title).toBe(t().batchResume);
    setLang("en");
    expect(ask.mock.calls[0]![0]).toMatchObject({title:t().batchResume, confirmLabel:t().batchResume,
      checkbox:{label:t().confirmBackupBeforeCleanup}, toggle:{label:t().batchStopped}});
  } finally {
    check.mockRestore(); ask.mockRestore(); setLang("zh"); vi.unstubAllGlobals();
  }
});
