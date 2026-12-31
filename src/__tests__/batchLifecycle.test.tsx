// @vitest-environment jsdom
import "./spaceSession";
// Exercise the hooks and API wrappers together, stopping at the native IPC boundary.
import { act, cleanup, render, renderHook, fireEvent, screen, waitFor } from "@testing-library/react";
import { it, expect, vi, beforeEach, afterEach } from "vitest";
import { useCleanupHandlers } from "../hooks/useCleanupHandlers";
import { useAnalyzeFlow } from "../hooks/useAnalyzeFlow";
import { BatchSummaryPanel } from "../components/BatchPanels";
import { cancelReview, reviewStore } from "../lib/resultReview";
import { confirmAttempt } from "../lib/batchSession";
import { appKey } from "../lib/appKey";
import { t, setLang } from "../i18n";
import { formatError } from "../lib/format";
import { invoke } from "@tauri-apps/api/core";
import { getConfirm, settleConfirm, setConfirmChecked } from "../lib/confirm";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
let failAdmission = false;
let currentId = 50;
let officialMode = "vendor:timeout";
let first = "personal:review";
let waitForNative: Promise<void> | undefined;
let delayedCheck: Promise<void> | undefined;
let holdReview: Promise<void> | undefined;
let cancelAnswer = false;
let calls: string[] = [];
const ledger = new Map<number, unknown>();
const apps = ["C", "D"].map((x) => ({
  name: "Example",
  registry_key: x,
  source: "HKLM64",
  version: "1",
  publisher: "Demo",
  install_location: "C:\\Fixture\\" + x,
  uninstall_string: "fixture.exe",
  quiet_uninstall_string: "",
  display_icon: "",
  estimated_size_kb: 1,
  install_date: "",
}));
const noop = () => {};
const flow = {
  setMulti: noop,
  setUninstallReview: noop,
  updateUninstallRescan: noop,
  setAiRisk: noop,
  setReport: noop,
  setAiReportNote: noop,
  setError: noop,
  setScanning: noop,
  setSelected: noop,
  setScan: noop,
  setSelectedPaths: noop,
  setUninstallingKey: noop,
  setUninstallStage: noop,
  setAiNotes: noop,
  setIgnoreSuggestions: noop,
  setEvidence: noop,
};
beforeEach(() => {
  first = "personal:review";
  waitForNative = undefined;
  delayedCheck = undefined;
  holdReview = undefined;
  cancelAnswer = false;
  currentId = 50;
  failAdmission = false;
  ledger.clear();
  calls = [];
  officialMode = "vendor:timeout";
  vi.mocked(invoke)
    .mockReset()
    .mockImplementation(async (cmd: string, raw) => {
      const args = raw as { app: (typeof apps)[number]; targets: unknown[]; operationId: number };
      switch (cmd) {
        case "prepare_batch":
          return { account: "same", rules: "v1", stamps: args.targets.map(()=>"111"), states: args.targets.map(() => "ready") };
        case "begin_association_scan":
          return 42;
        case "association_scan_progress":
          return null;
        case "cancel_association_scan":
          return true;
        case "analyze_associations":
          return { app_name: args.app.name, items: [] };
        case "begin_cleanup_operation":
          if (failAdmission) throw new Error("too many cleanup requests");
          return ++currentId;
        case "cancel_cleanup":
          calls.push("cancel #" + args.operationId + " accepted=" + cancelAnswer);
          return cancelAnswer;
        case "run_full_cleanup": {
          const message = args.app.registry_key === "C" ? first : "uninstaller finished: verified";
          const ok = message === "uninstaller finished: verified";
          const report = {
            reboot_pending: message.startsWith("official uninstaller initiated reboot"),
            app_key: appKey(args.app),
            app_name: args.app.name,
            backup_dir: "",
            deleted: 0,
            failed: 0,
            skipped: 0,
            delayed: 0,
            dry_run: false,
            aborted: !ok,
            uninstall_ok:
              ok ||
              message.startsWith("official uninstaller initiated reboot") ||
              message.startsWith("uninstaller finished (reboot required)"),
            uninstall_message: message,
            restore_point_ok: false,
            restore_point_msg: "",
            errors: ok ? [] : [message],
            item_details: [],
          };
          ledger.set(args.operationId, report);
          calls.push("full " + args.app.registry_key + " #" + args.operationId + " " + message);
          await waitForNative;
          return report;
        }
        case "review_before_uninstall":
          return { id: "ok", stamp: "111", locations: [], siblings: [], reasons: ["keys"] };
        case "run_official_uninstall":
          ledger.set(args.operationId, null);
          calls.push(
            "single " + args.app.registry_key + " #" + (args.operationId ?? "none") + " " + officialMode,
          );
          return { had_command: true, ok: officialMode === "done", message: officialMode };
        case "verify_cleanup_report": {
          const rows=(raw as {rows:number[]}).rows;
          calls.push("verify "+rows.length);
          await holdReview;
          return rows.map(row=>({row,state:"removed"}));
        }
        case "inspect_cleanup_request":
          calls.push("check " + args.app.registry_key + " #" + args.operationId);
          if (!ledger.has(args.operationId)) throw new Error("batch:expired");
          await delayedCheck;
          return {
            operation_id: args.operationId,
            report: ledger.get(args.operationId),
            late: delayedCheck
              ? { ok: true, had_command: true, message: "uninstaller finished: verified" }
              : null,
          };
        default:
          throw new Error("unexpected command " + cmd);
      }
    });
});
afterEach(() => {
  cleanup();
  settleConfirm(false);
});
function state(visibility?:{ignoreName?:string[];ignorePub?:string[];ignorePaths?:string[]}) {
  const busyRef = { current: false };
  const input = { busyRef, flow, refreshApps: async () => {} };
  const hook = renderHook(() => ({
    ops: useCleanupHandlers({
      ...input,
      L: t(),
      apps,
      selected: null,
      scan: null,
      selectedPaths: new Set(),
      residualFromUninstall: false,
      useOfficial: true,
      aiEnabled: false,
      aiRisk: null,
      multi: new Set(apps.map(appKey)),
      ...visibility,
    }),
    vendor: useAnalyzeFlow({ ...input, goNav: noop }),
  }));
  const props = () => hook.result.current;
  const panel = () => (
    <BatchSummaryPanel
      results={props().ops.batchResults}
      actions={props().ops.batchActions}
      launch={props().vendor.startUninstall}
      onRetryFailed={props().ops.retryFailedBatch}
      onDismiss={noop}
    />
  );
  return { props, panel, redrawRules:hook.rerender };
}
async function approve(ok = true) {
  await waitFor(() => expect(getConfirm()).toBeTruthy());
  await act(async () => {
    settleConfirm(ok);
  });
}
async function setup() {
  const { props, panel } = state();
  let work!: Promise<void>;
  await act(async () => {
    work = props().ops.batchCleanup();
  });
  await approve();
  await act(async () => {
    await work;
  });
  expect(props().ops.batchResults.map((r) => r.status)).toEqual(["review", "not_run"]);
  const v = render(panel());
  return { props, panel, redraw: () => v.rerender(panel()) };
}
it("keeps a cancelled row pending and resumes only the other row after success", async () => {
  const { props, redraw } = await setup();
  fireEvent.click(screen.getAllByText(t().batchSeparate)[0]!);
  await approve(false);
  redraw();
  expect(props().ops.batchResults.map((r) => r.status)).toEqual(["review", "not_run"]);
  officialMode = "done";
  fireEvent.click(screen.getAllByText(t().batchSeparate)[0]!);
  await approve();
  redraw();
  expect(props().ops.batchResults.map((r) => r.status)).toEqual(["ok", "not_run"]);
  fireEvent.click(screen.getByText(t().batchResume));
  await approve();
  redraw();
  expect(props().ops.batchResults.map((r) => r.status)).toEqual(["ok", "ok"]);
  expect(calls).toEqual([
    "full C #51 personal:review",
    "single C #52 done",
    "full D #53 uninstaller finished: verified",
  ]);
});
it("unstarted row D sent for separate review: after timeout it must have read-only refresh", async () => {
  const { props, redraw } = await setup();
  fireEvent.click(screen.getAllByText(t().batchSeparate)[1]!);
  await approve();
  redraw();
  const row = props().ops.batchResults[1]!;
  expect(row.status).toBe("unknown");
  expect(screen.queryByText(t().batchRefresh)).toBeTruthy();
  expect(screen.getByText(t().batchRefresh).getAttribute("aria-label")).toContain(t().batchRefresh+" · ");
  expect(row.operationId).toBe(52);
  expect(screen.getByText(new RegExp(t().batchUnknown + " 1"))).toBeTruthy();
  delayedCheck = Promise.resolve();
  await act(async () => fireEvent.click(screen.getByText(t().batchRefresh)));
  expect(props().ops.batchResults[1]?.status).toBe("ok");
  redraw();
  expect(screen.queryByText(new RegExp(t().batchUnknown + " [0-9]+"))).toBeNull();
  const resolved = props().ops.batchResults.filter(r => r.status === "ok").length;
  expect(screen.getByText(t().batchOk + " " + resolved)).toBeTruthy();
  expect(screen.queryByText(t().batchRefresh)).toBeNull();
  expect(calls.filter((x) => x.startsWith("single"))).toHaveLength(1);
});
it("paused C sent for separate review: prior paused request cannot resolve later timeout", async () => {
  const { props, redraw } = await setup();
  fireEvent.click(screen.getAllByText(t().batchSeparate)[0]!);
  await approve();
  redraw();
  const row = props().ops.batchResults[0]!;
  expect(row.status).toBe("unknown");
  await act(async () => fireEvent.click(screen.getByText(t().batchRefresh)));
  redraw();
  const now = props().ops.batchResults[0]!;
  expect(calls.at(-1)).toBe("check C #52");
  expect(now.operationId).toBe(52);
  expect(now.status).toBe("unknown");
});
it.each([
  [false, "uninstaller exited with Some(1603) [fatal_or_source_missing]", "failed"],
  [false, "uninstaller finished (reboot required): msiexec.exe", "reboot"],
  [false, "official uninstaller initiated reboot; residual cleanup skipped", "reboot"],
  [true, "uninstaller finished (reboot required): msiexec.exe", "reboot"],
  [true, "cleanup cancelled", "skipped"],
] as const)(
  "cancel accepted=%s while native reports %s must retain %s",
  async (accepted, message, expected) => {
    first = message;
    cancelAnswer = accepted;
    let finish!: () => void;
    waitForNative = new Promise<void>((resolve) => {
      finish = resolve;
    });
    const { props } = state();
    let work!: Promise<void>;
    await act(async () => {
      work = props().ops.batchCleanup();
    });
    await approve();
    await waitFor(() => expect(calls.length).toBe(1));
    await act(async () => {
      props().ops.cancelBatch();
    });
    expect(calls[1]).toBe("cancel #51 accepted=" + accepted);
    await act(async () => {
      finish();
      await work;
    });
    const [actual, remaining] = props().ops.batchResults;
    expect(calls.length).toBe(2);
    expect(remaining?.status).toBe("not_run");
    expect(actual?.status).toBe(expected);
  },
);

it("unknown C becomes verified while D is pending confirmation; D must not replace C's new result", async () => {
  first = "vendor:timeout";
  const { props, panel } = state();
  let work!: Promise<void>;
  await act(async () => {
    work = props().ops.batchCleanup();
  });
  await approve();
  await act(async () => {
    await work;
  });
  expect(props().ops.batchResults.map((r) => r.status)).toEqual(["unknown", "not_run"]);
  const v = render(panel());
  let finish!: () => void;
  delayedCheck = new Promise<void>((resolve) => {
    finish = resolve;
  });
  fireEvent.click(screen.getByText(t().batchRefresh));
  fireEvent.click(screen.getByText(t().batchResume));
  await waitFor(() => expect(getConfirm()).toBeTruthy());
  await act(async () => {
    finish();
  });
  v.rerender(panel());
  const before = props().ops.batchResults.map((r) => r.status);
  expect(before).toEqual(["ok", "not_run"]);
  await approve();
  await waitFor(() => expect(props().ops.batchResults[1]!.status).toBe("ok"));
  const after = props().ops.batchResults.map((r) => r.status);
  expect(after).toEqual(["ok", "ok"]);
});

it("keeps the selected backup preference when editing a queue", async () => {
  const { props } = state();
  let work!: Promise<void>;
  await act(async () => {
    work = props().ops.batchCleanup();
  });
  await waitFor(() => expect(getConfirm()?.remove?.length).toBe(2));
  await act(async () => {
    setConfirmChecked(true);
    getConfirm()!.remove![0]!.run();
    settleConfirm(false);
  });
  await waitFor(() => expect(getConfirm()?.checkbox?.defaultChecked).toBe(true));
  await approve(false);
  await work;
  expect(calls).toEqual([]);
});

for (const intent of ["new", "resume", "retry"] as const) {
  it.each([true, false])("keeps backup=%s across multiple removals on " + intent, async (backup) => {
    const targets = [...apps, { ...apps[0]!, registry_key: "E" }].map((app) => ({ app }));
    const session =
      intent === "new" ? undefined : { id: 1, account: "same", rows: [], backup: !backup, stop: true };
    const task = confirmAttempt(
      targets,
      intent,
      session,
      () => true,
      () => true,
    );
    for (const size of [3, 2]) {
      await waitFor(() => expect(getConfirm()?.remove).toHaveLength(size));
      if (size === 3) setConfirmChecked(backup);
      else expect(getConfirm()!.checkbox?.defaultChecked).toBe(backup);
      getConfirm()!.remove![0]!.run();
      settleConfirm(false);
    }
    await waitFor(() => expect(getConfirm()?.remove).toHaveLength(1));
    expect(getConfirm()!.checkbox?.defaultChecked).toBe(backup);
    settleConfirm(true);
    expect(await task).toMatchObject({ backup, queue: [targets[2]!.app] });
  });
}

it.each([true,false])("coalesces pending observation before a single chunked review, cancel %s",async stop=>{
  const {props}=await setup();
  fireEvent.click(screen.getAllByText(t().batchSeparate)[1]!);
  await approve();
  const ops=props().ops;
  const row=ops.batchResults[1]!;
  const report={...ledger.get(51) as object,app_key:row.key,app_name:row.name,report_id:"verified",
    deleted:80,aborted:false,uninstall_ok:true,uninstall_message:"ok",
    item_details:Array.from({length:80},(_,i)=>({kind:"file",path:"D:\\Cache\\"+i,status:"deleted",message:""}))};
  ledger.set(52,report);
  let release!:()=>void;
  if (stop) holdReview=new Promise(resolve=>{release=resolve;});
  let finish!:()=>void;
  delayedCheck=new Promise<void>(resolve=>{finish=resolve;});
  await act(async()=>{
    const a=ops.batchActions.check(row);
    const b=ops.batchActions.check(row);
    finish();
    await Promise.all([a,b]);
  });
  await waitFor(()=>expect(calls).toContain("verify 64"));
  const saved=props().ops.batchResults[1]!.report!;
  if (stop) {
    cancelReview(saved);
    release();
  }
  await waitFor(()=>expect(reviewStore(saved).value.phase).toBe(stop?"cancelled":"complete"));
  expect(calls.filter(x=>x.startsWith("check"))).toHaveLength(1);
  expect(calls.filter(x=>x.startsWith("verify"))).toEqual(stop?["verify 64"]:["verify 64","verify 16"]);
  expect(calls.filter(x=>x.startsWith("single"))).toHaveLength(1);
});


it.each([0,1])("pauses an initial batch before any dispatch to export row %i", async index=>{
  const {api} = await import("../lib/api");
  let round = 0;
  const check = vi.spyOn(api,"prepareBatch").mockImplementation(async()=>{
    ++round;
    return {account:"me",rules:"ok",states:["ready","ready"],stamps:["c","d"],
      handoffs:["c"+round,"d"+round],exportable:[true,true]};
  });
  const preview = vi.spyOn(api,"previewConfigExport").mockResolvedValue({id:"p",name:"shortcuts.xml",bytes:10});
  const close = vi.spyOn(api,"closeConfigExport").mockResolvedValue(undefined);
  try {
    const job=confirmAttempt(apps.map(app=>({app})),"new",undefined,()=>true,()=>true);
    await waitFor(()=>expect(getConfirm()?.actions).toHaveLength(2));
    const action = getConfirm()!.actions![index]!;
    act(()=>action.run());
    await waitFor(()=>expect(getConfirm()?.checkbox?.required).toBe(true));
    expect(preview).toHaveBeenCalledWith(apps[index],{batchStamp:index?"d1":"c1"});
    expect(calls).toEqual([]);
    settleConfirm(false);
    await waitFor(()=>expect(getConfirm()?.actions).toHaveLength(2));
    expect(close).toHaveBeenCalledWith("p");
    expect(calls).toEqual([]);
    settleConfirm(true);
    const result=await job;
    expect(result?.queue).toEqual(apps);
    expect([...result!.handoffs.values()]).toEqual(["c3","d3"]);
    expect([...result!.stamps.values()]).toEqual(["c","d"]);
  } finally {check.mockRestore();preview.mockRestore();close.mockRestore();}
});


it.each([false,true])("waits for the original pending vendor before a new space reading, separate=%s",async separate=>{
  const {space}=await import("../lib/spaceMeter");
  if(!separate)first="vendor:timeout";
  const {props,panel}=state();
  let initial!:Promise<void>;
  await act(async()=>{initial=props().ops.batchCleanup();});
  await approve();
  await act(async()=>initial);
  const view=render(panel());
  if(separate){
    fireEvent.click(screen.getAllByText(t().batchSeparate)[0]!);
    await approve();
    view.rerender(panel());
  }
  const row=props().ops.batchResults[0]!;
  expect(row.status).toBe("unknown");
  const read=vi.fn(async()=>({id:"after",volume:"fixture",bytes:"42",observed:42,visited:1,groups:[],roots:[],gaps:[]}));
  await space.read(read);
  expect(read).not.toHaveBeenCalled();
  await act(async()=>props().ops.batchActions.check(row));
  await space.read(read);
  expect(read).not.toHaveBeenCalled();
  delayedCheck=Promise.resolve();
  await act(async()=>props().ops.batchActions.check(row));
  expect(props().ops.batchResults[0]?.status).toBe("ok");
  await space.read(read);
  expect(read).toHaveBeenCalledOnce();
  expect(calls.filter(x=>x.startsWith("full"))).toHaveLength(1);
  expect(calls.filter(x=>x.startsWith("single"))).toHaveLength(Number(separate));
  space.clear();
});

it.each([0,1])("retains the batch registration on every single-item review of row %i", async index => {
  const {api}=await import("../lib/api");
  const {props}=await setup();
  officialMode = "done";
  const initial = props().ops.batchResults[index]!;
  expect(initial.stamp).toBe("111");
  const review = vi.spyOn(api,"reviewBeforeUninstall");
  const preview = vi.spyOn(api,"previewConfigExport").mockResolvedValue({id:"export",name:"shortcuts.xml",bytes:5});
  const save = vi.spyOn(api,"exportConfig").mockResolvedValue({folder:"isolated",items:[{name:"shortcuts.xml",state:"saved"}]});
  const close = vi.spyOn(api,"closeConfigExport").mockResolvedValue(undefined);
  try {
    for (const phase of ["first", "after export", "abandon", "cancel", "same"]) {
      let live = phase === "first" ? "222" : "111";
      review.mockClear().mockImplementation(async (_app,_id,stamp) => {
        if (stamp && stamp !== live) throw new Error("personal:identity");
        return {id:"review",stamp:live,locations:[],reasons:[],siblings:[],exportable:true};
      });
      let job!:Promise<void>;
      await act(async () => {
        job=props().ops.batchActions.single(initial,props().vendor.startUninstall);
      });
      await waitFor(()=>expect(review).toHaveBeenCalledOnce());
      expect(review.mock.calls[0]![2]).toBe("111");
      if (phase !== "first") {
        await waitFor(()=>expect(getConfirm()?.actions?.[0]).toBeTruthy());
        act(()=>getConfirm()!.actions![0]!.run());
        await waitFor(()=>expect(getConfirm()?.checkbox?.required).toBe(true));
        if (phase === "abandon") {
          live="222";
          await approve(false);
        } else {
          act(()=>setConfirmChecked(true));
          await approve();
          await waitFor(()=>expect(getConfirm()?.message).toBe(t().copyExported));
          if (phase === "after export") live="222";
          await approve();
        }
        await waitFor(()=>expect(review).toHaveBeenCalledTimes(2));
        expect(review.mock.calls[1]![2]).toBe("111");
        if (live==="111") await approve(phase==="same");
      }
      await act(async()=>job);
      expect(getConfirm()).toBeNull();
      expect(calls.filter(c=>c.startsWith("single "))).toHaveLength(phase==="same"?1:0);
      const row=props().ops.batchResults[index]!;
      expect(row.stamp).toBe("111");
      expect(row.status).toBe(phase==="same"?"ok":initial.status);
      expect(props().ops.batchResults[1-index]!.status).toBe(index===0?"not_run":"review");
    }
    expect(preview).toHaveBeenCalledTimes(4);
    expect(close).toHaveBeenCalledTimes(4);
    expect(save).toHaveBeenCalledTimes(3);
  } finally {
    review.mockRestore(); preview.mockRestore(); save.mockRestore(); close.mockRestore();
  }
});

it.each([false,true])("preserves all three batch rows while the middle export pauses the queue (save=%s)",async save=>{
  const {api}=await import("../lib/api");
  const third={...apps[0]!,registry_key:"E",install_location:"C:\\Fixture\\E"};
  const targets=[...apps,third].map(app=>({app}));
  let round=0;
  const check=vi.spyOn(api,"prepareBatch").mockImplementation(async list=>{
    expect(list.map(r=>r.app)).toEqual(targets.map(r=>r.app));
    ++round;
    return {account:"same",rules:"v1",stamps:["c","d","e"],states:["ready","ready","ready"],
      handoffs:["c"+round,"d"+round,"e"+round],exportable:[false,true,false]};
  });
  const preview=vi.spyOn(api,"previewConfigExport").mockResolvedValue({id:"paused",name:"shortcuts.xml",bytes:4});
  const close=vi.spyOn(api,"closeConfigExport").mockResolvedValue(undefined);
  const copy=vi.spyOn(api,"exportConfig").mockResolvedValue({folder:"private",items:[{name:"shortcuts.xml",state:"saved"}]});
  try {
    const job=confirmAttempt(targets,"new",undefined,()=>true,()=>true);
    await waitFor(()=>expect(getConfirm()?.actions).toHaveLength(1));
    act(()=>getConfirm()!.actions![0]!.run());
    await waitFor(()=>expect(getConfirm()?.checkbox?.required).toBe(true));
    expect(preview).toHaveBeenCalledExactlyOnceWith(apps[1],{batchStamp:"d1"});
    if(save){
      setConfirmChecked(true);settleConfirm(true);
      await waitFor(()=>expect(getConfirm()?.message).toBe(t().copyExported));
    }
    expect(calls).toEqual([]);
    settleConfirm(save);
    await waitFor(()=>expect(getConfirm()?.actions).toHaveLength(1));
    expect(copy).toHaveBeenCalledTimes(Number(save));
    expect(close).toHaveBeenCalledExactlyOnceWith("paused");
    expect(calls).toEqual([]);
    settleConfirm(true);
    const result=await job;
    expect(result?.queue).toEqual(targets.map(t=>t.app));
    expect([...result!.handoffs.values()]).toEqual(["c3","d3","e3"]);
  } finally {
    check.mockRestore();preview.mockRestore();close.mockRestore();copy.mockRestore();
  }
});

it.each(["name","publisher","path"] as const)("observes the original operation without exposing a row hidden by %s",async by=>{
  const {space}=await import("../lib/spaceMeter");
  const rules={ignoreName:[] as string[],ignorePub:[] as string[],ignorePaths:[] as string[]};
  first="vendor:timeout";
  const {props,redrawRules}=state(rules);
  let start!:Promise<void>;
  await act(async()=>{start=props().ops.batchCleanup();});
  await approve();await act(async()=>start);
  const row=props().ops.batchResults[0]!;
  expect(row.status).toBe("unknown");
  expect(space.get().writing).toBe(true);
  if(by==="name")rules.ignoreName=[apps[0]!.name];
  if(by==="publisher")rules.ignorePub=[apps[0]!.publisher];
  if(by==="path")rules.ignorePaths=[apps[0]!.install_location];
  delayedCheck=Promise.resolve();
  act(()=>redrawRules());
  await waitFor(()=>expect(space.get().writing).toBe(false));
  expect(calls.filter(x=>x.startsWith("check"))).toEqual(["check C #51"]);
  expect(calls.filter(x=>x.startsWith("full"))).toHaveLength(1);
  expect(calls.filter(x=>x.startsWith("single")||x.startsWith("verify"))).toHaveLength(0);
  expect(props().ops.batchResults[0]!.operationId).toBe(51);
});

it.each(["late","expired","cancelled","unreachable"] as const)("keeps space reads behind a missing vendor reply until %s",async mode=>{
  const {space}=await import("../lib/spaceMeter");
  const {api}=await import("../lib/api");
  const old=vi.mocked(invoke).getMockImplementation()!;
  let release!:()=>void;
  const pending=new Promise<void>(done=>{release=done;});
  const requests:string[]=[];
  vi.mocked(invoke).mockImplementation(async(cmd,raw)=>{
    const id=(raw as {operationId?:number})?.operationId;
    if(cmd==="run_official_uninstall"){requests.push("launch "+id);throw new Error("response lost");}
    if(cmd==="cancel_cleanup"){requests.push("cancel "+id);if(mode==="unreachable")throw new Error("transport");return mode==="cancelled";}
    if(cmd==="inspect_cleanup_request"){
      requests.push("inspect "+id);
      await pending;
      if(mode==="expired"||mode==="cancelled")throw new Error("batch:expired");
      return {operation_id:id,late:{had_command:true,ok:true,message:"done"},report:null};
    }
    return old(cmd,raw);
  });
  const app=apps[0]!;
  await expect(api.officialUninstall(app,"review")).rejects.toThrow("response lost");
  await waitFor(()=>expect(requests).toContain("inspect 51"));
  expect(space.get().writing).toBe(true);
  const read=vi.fn(async()=>({id:"after",volume:"fixture",bytes:"42",observed:42,visited:1,groups:[],roots:[],gaps:[]}));
  await space.read(read);
  expect(read).not.toHaveBeenCalled();
  release();
  await waitFor(()=>expect(space.get().writing).toBe(false));
  await space.read(read);
  expect(read).toHaveBeenCalledOnce();
  expect(requests.filter(x=>x.startsWith("launch"))).toEqual(["launch 51"]);
  expect(requests.filter(x=>x.startsWith("cancel"))).toEqual(["cancel 51"]);
  space.clear();
});

it("joins a late lookup when the visible row becomes hidden, with no report verification",async()=>{
  const {space}=await import("../lib/spaceMeter");
  const rules={ignoreName:[] as string[]};
  first="vendor:timeout";
  const {props,redrawRules}=state(rules);
  let start!:Promise<void>;
  await act(async()=>{start=props().ops.batchCleanup();});
  await approve();await act(async()=>start);
  const row=props().ops.batchResults[0]!;
  let release!:()=>void;
  delayedCheck=new Promise(done=>{release=done;});
  let lookup!:Promise<void>;
  await act(async()=>{lookup=props().ops.batchActions.check(row);});
  rules.ignoreName=[apps[0]!.name];
  act(()=>redrawRules());
  expect(space.get().writing).toBe(true);
  await act(async()=>{release();await lookup;});
  await waitFor(()=>expect(space.get().writing).toBe(false));
  expect(calls.filter(x=>x.startsWith("check"))).toEqual(["check C #51"]);
  expect(calls.filter(x=>x.startsWith("verify")||x.startsWith("single"))).toEqual([]);
  expect(calls.filter(x=>x.startsWith("full"))).toHaveLength(1);
});

it.each(["match","visible","unreadable"] as const)("observes operation visibility under native-only ignore rules (%s)",async mode=>{
  const {space}=await import("../lib/spaceMeter");
  const {api}=await import("../lib/api");
  const flags=vi.spyOn(api,"ignoredPathFlags").mockImplementation(async paths=>{
    if(mode==="unreadable")throw new Error("inventory:rules");
    return paths.map(path=>mode==="match" && path===apps[0]!.install_location);
  });
  const original=apps[0]!.install_location;
  const rules={ignorePaths:[] as string[]};
  try{
    apps[0]!.install_location="C:\\UncreatedVisibilityFixture\\SHARED~1\\Tool";
    first="vendor:timeout";
    const {props,redrawRules}=state(rules);
    let start!:Promise<void>;
    await act(async()=>{start=props().ops.batchCleanup();});
    await approve();await act(async()=>start);
    const row=props().ops.batchResults[0]!;
    expect(row.status).toBe("unknown");
    expect(space.get().writing).toBe(true);
    delayedCheck=Promise.resolve();
    rules.ignorePaths=["C:\\UncreatedVisibilityFixture\\Shared Components"];
    await act(async()=>redrawRules());
    expect(flags).toHaveBeenCalled();
    const checks=()=>calls.filter(x=>x.startsWith("check"));
    if(mode==="visible"){
      expect(checks()).toEqual([]);
      expect(space.get().writing).toBe(true);
      await act(async()=>props().ops.batchActions.check(row));
    }else{
      await waitFor(()=>expect(space.get().writing).toBe(false));
      expect(props().ops.batchResults[0]!.status).toBe("unknown");
      const view=render(<BatchSummaryPanel results={props().ops.batchResults} actions={props().ops.batchActions}
        rules={{names:[],publishers:[],paths:rules.ignorePaths}} launch={props().vendor.startUninstall}
        onRetryFailed={props().ops.retryFailedBatch} onDismiss={noop}/>);
      await screen.findByText(t().backendAppIgnored);
      expect(view.container.textContent).not.toContain("SHARED~1");
    }
    expect(checks()).toEqual(["check C #51"]);
    expect(calls.filter(x=>x.startsWith("full"))).toHaveLength(1);
    expect(space.get().writing).toBe(false);
  }finally{apps[0]!.install_location=original;flags.mockRestore();}
});

for(const lang of ["zh","en"] as const){
  it.each(["saved","unverified","lost"] as const)("keeps the "+lang+" submitted export receipt after the batch is cancelled (%s)",async stateName=>{
    const {api}=await import("../lib/api");
    const {setLang}=await import("../i18n");
    const {toast}=await import("../lib/toast");
    const {ToastHost}=await import("../components/ui/ToastHost");
    setLang(lang);
    toast.clear();
    const prepare=vi.spyOn(api,"prepareBatch").mockResolvedValue({account:"same",rules:"v1",stamps:["a","b"],
      states:["ready","ready"],handoffs:["1","2"],exportable:[true,true]});
    const preview=vi.spyOn(api,"previewConfigExport").mockResolvedValue({id:"x",name:"shortcuts.xml",bytes:6});
    const stop=vi.spyOn(api,"cancelCopy").mockResolvedValue(lang==="en");
    const close=vi.spyOn(api,"closeConfigExport").mockResolvedValue(undefined);
    const open=vi.spyOn(api,"openPath").mockResolvedValue(undefined);
    let finish!:()=>void;
    const copy=vi.spyOn(api,"exportConfig").mockImplementation(()=>new Promise((resolve,reject)=>{
      finish=()=>stateName==="lost"?reject(new Error("transport")):
        resolve({folder:"D:\\Private",items:[{name:"shortcuts.xml",state:stateName}]});
    }));
    try{
      const {props}=state();
      render(<ToastHost/>);
      let task!:Promise<void>;
      await act(async()=>{task=props().ops.batchCleanup();});
      await waitFor(()=>expect(getConfirm()?.actions).toHaveLength(2));
      await act(async()=>getConfirm()!.actions![lang==="en"?1:0]!.run());
      await act(async()=>{setConfirmChecked(true);settleConfirm(true);});
      expect(getConfirm()?.progress).toBe(true);
      await act(async()=>settleConfirm(false));
      act(()=>props().ops.cancelBatch());
      await act(async()=>{finish();await task;});
      expect(getConfirm()).toBeNull();
      expect(screen.getByText(stateName==="saved"?t().copyExported:t().copyUnknown)).toBeTruthy();
      expect(screen.getByText(/shortcuts\.xml/)).toBeTruthy();
      expect(document.body.textContent).not.toContain("D:\\Private");
      if(stateName!=="lost"){
        fireEvent.click(screen.getByRole("button",{name:t().copyOpen}));
        expect(open).toHaveBeenCalledExactlyOnceWith("D:\\Private");
      }else expect(screen.queryByText(t().copyOpen)).toBeNull();
      for(const method of [prepare,preview,stop,close,copy])expect(method).toHaveBeenCalledOnce();
      expect(calls).toEqual([]);
    }finally{
      for(const mock of [prepare,preview,stop,close,open,copy])mock.mockRestore();
      cleanup();toast.clear();setLang("zh");
    }
  });
}

it.each(["retry","hidden"] as const)("shares the native visibility retry with the operation owner (%s)",async mode=>{
  const {api}=await import("../lib/api");
  const {space}=await import("../lib/spaceMeter");
  const original=apps[0]!.install_location;
  const rules={ignoreName:[] as string[],ignorePub:[] as string[],ignorePaths:[] as string[]};
  let recovering=false;
  const flags=vi.spyOn(api,"ignoredPathFlags").mockImplementation(async paths=>{
    if(!recovering)throw new Error("inventory:rules");
    return paths.map(()=>mode==="hidden");
  });
  try{
    apps[0]!.install_location="C:\\VisibilityFixture\\SHARED~1\\Tool";
    first="vendor:timeout";
    const {props,redrawRules}=state(rules);
    let start!:Promise<void>;
    await act(async()=>{start=props().ops.batchCleanup();});
    await approve();await act(async()=>start);
    const row=props().ops.batchResults[0]!;
    expect(row.status).toBe("unknown");
    delayedCheck=Promise.resolve();
    rules.ignorePaths=["C:\\VisibilityFixture\\Shared Components"];
    await act(async()=>redrawRules());
    await waitFor(()=>expect(space.get().writing).toBe(false));
    const panel=()=> <BatchSummaryPanel results={props().ops.batchResults} actions={props().ops.batchActions}
      rules={{names:[],publishers:[],paths:rules.ignorePaths}} launch={props().vendor.startUninstall}
      onRetryFailed={props().ops.retryFailedBatch} onDismiss={noop}/>;
    const view=render(panel());
    const retry=await screen.findByRole("button",{name:t().retry});
    expect(screen.queryByText(t().batchRefresh)).toBeNull();
    recovering=true;
    await act(async()=>fireEvent.click(retry));
    view.rerender(panel());
    if(mode==="retry"){
      fireEvent.click(await screen.findByRole("button",{name:label=>label.startsWith(t().batchRefresh+" · ")}));
      await waitFor(()=>expect(props().ops.batchResults[0]!.status).toBe("ok"));
    }else{
      expect(screen.queryByText(t().batchRefresh)).toBeNull();
      expect(view.container.textContent).not.toContain("SHARED~1");
    }
    expect(calls.filter(call=>call.startsWith("check"))).toHaveLength(mode==="retry"?2:1);
    expect(calls.filter(call=>call.startsWith("full"))).toHaveLength(1);
    expect(flags).toHaveBeenCalledTimes(2);
  }finally{apps[0]!.install_location=original;flags.mockRestore();}
});

it.each(["zh","en"] as const)("formats an admission failure once and updates it from %s",async lang=>{
  failAdmission=true;
  setLang(lang);
  try {
    const {props,panel}=state();
    let work!:Promise<void>;
    await act(async()=>{work=props().ops.batchCleanup();});
    await approve();
    await act(async()=>{await work;});
    const view=render(panel());
    const first=view.container.querySelector(".batch-entries > div")!;
    const expected=formatError("too many cleanup requests","cleanup");
    const old=first.textContent;
    setLang(lang==="zh"?"en":"zh");
    view.rerender(panel());
    expect(calls).toEqual([]);
    expect(props().ops.batchResults[0]?.status).toBe("failed");
    expect(old).toContain(" · "+expected);
    expect(first.textContent).toContain(" · "+formatError("too many cleanup requests","cleanup"));
    expect(first.textContent).not.toContain(expected);
  } finally { setLang("zh"); }
});

it("retires an unavailable observer without claiming an exit or starting the next app",async()=>{
  const {space}=await import("../lib/spaceMeter");
  expect(space.get().unresolved).toBe(false);
  first="vendor:unavailable";
  const {props,panel}=state();
  let work!:Promise<void>;
  await act(async()=>{work=props().ops.batchCleanup();});
  await approve();
  await act(async()=>{await work;});
  render(panel());
  const [attempt,remaining]=props().ops.batchResults;
  expect(attempt).toMatchObject({status:"unknown",officialDone:false,readOnly:true});
  expect(remaining?.status).toBe("not_run");
  expect(attempt?.detail).toMatch(/手动核对|check manually/i);
  await checkManualNotice(attempt!);
  expect(screen.queryByText(t().batchRefresh)).toBeNull();
  expect(space.get().writing).toBe(false);
  expect(space.get().batch).toBeUndefined();
  const read=vi.fn(async()=>({id:"unconfirmed",volume:"C:",observed:1,bytes:"10",visited:1,groups:[],roots:[],gaps:[]}));
  await space.read(read);
  expect(read).not.toHaveBeenCalled();
  await act(async()=>props().ops.batchActions.check(attempt!));
  expect(calls.filter(c=>c.startsWith("check ")||c.startsWith("single "))).toEqual([]);
  expect(calls.filter(c=>c.startsWith("full "))).toHaveLength(1);
});

it.each([false,true])("retires an unavailable batch observer on readback (single %s)",async single=>{
  const {observation,eligible}=await import("../lib/batchSession");
  const {space}=await import("../lib/spaceMeter");
  expect(space.get().unresolved).toBe(false);
  first="vendor:wait";
  const {props}=state();
  let work!:Promise<void>;
  await act(async()=>{work=props().ops.batchCleanup();});
  await approve();
  await act(async()=>{await work;});
  const row=props().ops.batchResults[0]!;
  const failure={ok:false,had_command:true,message:"vendor:unavailable"};
  const report={...row.report!,uninstall_status:"unknown" as const,uninstall_message:failure.message};
  expect(row.operationId).toBeDefined();
  expect(space.get().writing).toBe(true);
  const recovered=single?observation({...row,report:undefined},null,failure):observation(row,report,null);
  expect(recovered).toMatchObject({status:"unknown",officialDone:false,readOnly:true});
  expect(recovered.operationId).toBeUndefined();
  const late=observation(row,null,failure);
  expect(late.report).toMatchObject({uninstall_status:"unknown",uninstall_message:failure.message});
  expect(late.detail).not.toContain(t().batchAfterExit);
  expect(recovered.detail).not.toContain(t().batchAfterExit);
  expect(eligible(recovered,"retry")).toBe(false);
  expect(eligible(recovered,"resume")).toBe(false);
  await checkManualNotice(recovered);
});

it.each(["zh","en"] as const)("translates the pending batch status when switching to %s",async lang=>{
  setLang(lang==="zh"?"en":"zh");
  const {props,redrawRules}=state();
  let ready!:()=>void;
  vi.mocked(invoke).mockImplementationOnce(()=>new Promise(resolve=>{ready=()=>resolve({
    states:["ready","ready"],account:"same",rules:"v1",stamps:["111","111"],
  });}));
  let work!:Promise<void>;
  await act(async()=>{work=props().ops.batchCleanup();});
  const earlier=props().ops.batchCurrent;
  setLang(lang);
  redrawRules();
  const current=props().ops.batchCurrent;
  await act(async()=>{props().ops.cancelBatch();ready();await work;});
  expect(earlier).not.toBe(t().batchChecking);
  expect(current).toBe(t().batchChecking);
  expect(getConfirm()).toBeNull();
  expect(calls.filter(c=>c.startsWith("full "))).toEqual([]);
  setLang("zh");
});

for(const mode of ["batch","single","separate","from batch"] as const){
  it.each([false,true])("a pending "+mode+" review yields to a later window decision (closed %s)",async closed=>{
    const {requestConfirm}=await import("../lib/confirm");
    const {props}=mode==="from batch"?await setup():state();
    const previous=calls.length;
    const original=vi.mocked(invoke).getMockImplementation()!;
    let finish!:()=>void;
    const delay=new Promise<void>(resolve=>{finish=resolve;});
    let started=0;
    vi.mocked(invoke).mockImplementation(async (command,args)=>{
      if(command==="prepare_batch"||command==="review_before_uninstall"){started++;await delay;}
      return original(command,args);
    });
    let work!:Promise<unknown>;
    await act(async()=>{work=mode==="from batch"?props().ops.batchActions.single(props().ops.batchResults[0]!,props().vendor.startUninstall):
      mode==="batch"?props().ops.batchCleanup():
      mode==="single"?props().vendor.startUninstall(apps[0]!):props().vendor.openOfficialOnly(apps[0]!);});
    expect(started).toBe(1);
    const close=requestConfirm({title:t().closeConfirmBusy});
    const id=getConfirm()?.id;
    if(closed)settleConfirm(false);
    await act(async()=>finish());
    const shown=getConfirm()?.id;
    await act(async()=>{settleConfirm(false);await work;await close;});
    expect(shown).toBe(closed?undefined:id);
    expect(calls.slice(previous).filter(c=>/^(full|single) /.test(c))).toEqual([]);
  });
}

async function checkManualNotice(row:Parameters<typeof BatchSummaryPanel>[0]["results"][number]){
  try {
    for(const lang of ["en","zh"] as const){
      setLang(lang);
    for(const paths of [[],["D:\\Other"],["C:\\Fixture\\C"]]){
      const isolated=render(<BatchSummaryPanel results={[row]} onRetryFailed={noop} onDismiss={noop} rules={{names:[],publishers:[],paths}}/>);
      await act(async()=>{});
      expect(isolated.container.textContent?.includes(t().vendorUnavailable)).toBe(!paths[0]?.startsWith("C:"));
      isolated.unmount();
    }
    }
  } finally {setLang("zh");}
}

it.each(["zh", "en"] as const)("routes same-name refresh actions to their own requests in %s", lang => {
  setLang(lang);
  try {
    const results = [27, 29].map((operationId, index) => ({
      key: String(operationId), name: "Editor", operationId, number: index + 4,
      status: "unknown" as const, detail: "",
    }));
    const check = vi.fn(async () => {});
    const actions = { ids: [], check, choose: vi.fn(), resume: vi.fn(), single: vi.fn() };
    render(<BatchSummaryPanel results={results} actions={actions} onRetryFailed={vi.fn()} onDismiss={vi.fn()} />);
    for (const row of results) {
      const name = [t().batchRefresh, row.name, row.number].join(" · ");
      fireEvent.click(screen.getByRole("button", { name }));
    }
    expect(check.mock.calls).toEqual(results.map(row => [row]));
  } finally { setLang("zh"); }
});
