// @vitest-environment jsdom
// M1 (SOP §9.7): broken MSI records are detected read-only and the first
// action is re-running the vendor uninstaller, followed by a rescan.
import { observeVendor, uninstallFeedback } from "../lib/uninstallFeedback";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { BrokenInstallsPanel } from "../components/BrokenInstallsPanel";
import { setLang, t } from "../i18n";
import type { BrokenInstall } from "../types";

const complete = (items: BrokenInstall[]) => ({
  items,
  completeness: { status: "complete", roots_scanned: 4, failed_roots: [] },
});
const row: BrokenInstall = {
  retry_stamp: "original-generation",
  guid: "{11111111-1111-1111-1111-111111111111}",
  reason: "broken_install_missing_dir",
  cleanup: [{path:"HKLM64\\Products\\ProductA",stamp:"70000000000000001"},{path:"broken-app",stamp:"2"}],
  app: {
    name: "Broken App",
    version: "1.2.3",
    publisher: "Vendor",
    install_location: "C:\\Program Files\\Broken App",
    uninstall_string: 'MsiExec.exe /X{11111111-1111-1111-1111-111111111111}',
    quiet_uninstall_string: "",
    source: "HKLM64",
    registry_key: "broken-app",
    estimated_size_kb: 1024,
    install_date: "2024-01-01",
    display_icon: "",
  },
};

const brokenInstalls = vi.fn();
const officialUninstall = vi.fn();
const inspectCleanupRequest = vi.fn();
const listApps = vi.fn();
const cleanupBrokenInstall = vi.fn();
const elevateRestart = vi.fn();
const requestConfirmEx = vi.hoisted(() =>
  vi.fn(async (_options: { title: string; message?: string }) => ({ ok: true, checked: false })),
);
vi.mock("../lib/vendorReview", () => ({ confirmVendor: async () => "reviewed" }));
vi.mock("../lib/api", () => ({
  api: {
    appIconData: vi.fn(async () => null),
    listApps: () => listApps(),
    inspectCleanupRequest: (...args:unknown[])=>inspectCleanupRequest(...args),
    brokenInstalls: (...a: unknown[]) => brokenInstalls(...a),
    officialUninstall: (...a: unknown[]) => officialUninstall(...a),
    cleanupBrokenInstall: (...a: unknown[]) => cleanupBrokenInstall(...a),
    elevateRestart: (...a: unknown[]) => elevateRestart(...a),
  },
}));
vi.mock("../lib/confirm", async load => ({ ...await load<typeof import("../lib/confirm")>(), requestConfirmEx }));
vi.mock("../lib/toast", () => ({
  toast: { success: vi.fn(), error: vi.fn(), info: vi.fn() },
}));
afterEach(cleanup);
beforeEach(() => {
  vi.clearAllMocks();
  listApps.mockResolvedValue({apps:[row.app,twin.app],completeness:complete([]).completeness});
  setLang("zh");
});

it.each(["success","mismatch","expired"] as const)("only a matching terminal observation can update a single result (%s)",async mode=>{
  vi.useFakeTimers();
  const done=vi.fn();
  const late={had_command:true,ok:true,message:"done",uninstall_review:7};
  inspectCleanupRequest.mockReset().mockResolvedValueOnce({operation_id:56,late:null});
  if(mode==="expired") inspectCleanupRequest.mockRejectedValueOnce("batch:expired");
  else inspectCleanupRequest.mockResolvedValueOnce({operation_id:mode==="success"?56:77,late});
  try {
    observeVendor(row.app,56,done);
    await vi.advanceTimersByTimeAsync(20000);
    expect(inspectCleanupRequest).toHaveBeenCalledTimes(2);
    expect(inspectCleanupRequest.mock.calls.every(([id,app])=>id===56&&app.registry_key===row.app.registry_key)).toBe(true);
    expect(done).toHaveBeenCalledTimes(mode==="success"?1:0);
    expect(officialUninstall).not.toHaveBeenCalled();
    expect(cleanupBrokenInstall).not.toHaveBeenCalled();
  } finally {vi.useRealTimers();}
});

function observeExit() {
  let finish!:(ok:boolean,reboot?:boolean)=>void;
  officialUninstall.mockResolvedValueOnce({ok:false,had_command:true,message:"vendor:timeout",operation_id:59});
  inspectCleanupRequest.mockImplementationOnce(()=>new Promise(done=>{
    finish=(ok,reboot=false)=>done({operation_id:59,report:null,late:{ok,had_command:true,reboot_initiated:reboot,message:"finished"}});
  }));
  return (ok:boolean,reboot?:boolean)=>finish(ok,reboot);
}

it.each(["success","failed","reboot"])("refreshes the reopened panel on late exit (%s)",async mode=>{
  const finish=observeExit();
  brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValueOnce(complete([row]))
    .mockResolvedValue(complete([{...row,observing:true}]));
  const first=panel();
  await screen.findByText(row.app.name);
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(()=>expect(brokenInstalls).toHaveBeenCalledTimes(3));
  first.unmount();
  panel();
  await screen.findByText(row.app.name);
  expect(action(t().brokenInstallsRerun)).toHaveProperty("disabled",true);
  brokenInstalls.mockResolvedValue(complete(mode==="success"?[]:[row]));
  await act(async()=>finish(mode!=="failed",mode==="reboot"));
  expect(brokenInstalls).toHaveBeenCalledTimes(5);
  if(mode==="success") expect(screen.queryByText(row.app.name)).toBeNull();
  else expect(action(t().brokenInstallsRerun)).toHaveProperty("disabled",false);
  expect(officialUninstall).toHaveBeenCalledOnce();
  expect(cleanupBrokenInstall).not.toHaveBeenCalled();
});

it.each([true,false])("releases the panel when the newest scan returns first (success=%s)",async ok=>{
  const finish=observeExit();
  let stale!:()=>void;
  brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValueOnce(complete([row]))
    .mockImplementationOnce(()=>new Promise(resolve=>{stale=()=>resolve(complete([{...row,observing:true}]));}))
    .mockResolvedValue(complete(ok?[]:[row]));
  panel();
  await screen.findByText(row.app.name);
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(()=>expect(brokenInstalls).toHaveBeenCalledTimes(3));
  await act(async()=>finish(ok));
  expect(brokenInstalls).toHaveBeenCalledTimes(4);
  const ready=()=>expect(screen.getByRole("button",{name:t().manageReload})).toHaveProperty("disabled",false);
  ready();
  if(!ok)expect(action(t().brokenInstallsRerun)).toHaveProperty("disabled",false);
  await act(async()=>stale());
  ready();
  expect(screen.queryByText(t().batchMonitor)).toBeNull();
  expect(officialUninstall).toHaveBeenCalledOnce();
});

it.each([true,false])("frees the completed registration write regardless of scan order (old first=%s)",async oldFirst=>{
  let old!:()=>void, latest!:()=>void;
  brokenInstalls.mockResolvedValueOnce(complete([row]))
    .mockImplementationOnce(()=>new Promise(resolve=>{old=()=>resolve(complete([row]));}))
    .mockImplementationOnce(()=>new Promise(resolve=>{latest=()=>resolve(complete([]));}));
  cleanupBrokenInstall.mockResolvedValueOnce({removed:["key"],failed:[],backup_dir:"C:/vault/session"});
  panel();
  await screen.findByText(row.app.name);
  fireEvent.click(action(t().brokenInstallsRemove));
  await waitFor(()=>expect(brokenInstalls).toHaveBeenCalledTimes(2));
  const {vendorChanged}=await import("../lib/pendingSources");
  act(()=>vendorChanged());
  expect(brokenInstalls).toHaveBeenCalledTimes(3);
  await act(async()=>oldFirst?old():latest());
  const reload=()=>screen.getByRole("button",{name:t().manageReload});
  expect(reload()).toHaveProperty("disabled",oldFirst);
  await act(async()=>oldFirst?latest():old());
  expect(reload()).toHaveProperty("disabled",false);
  expect(screen.getByText(t().brokenInstallsEmpty)).toBeTruthy();
  expect(cleanupBrokenInstall).toHaveBeenCalledOnce();
  expect(officialUninstall).not.toHaveBeenCalled();
});

it("refreshes an open tool when a different entry receives the vendor exit",async()=>{
  brokenInstalls.mockResolvedValueOnce(complete([{...row,observing:true}])).mockResolvedValue(complete([]));
  panel();
  await screen.findByText(row.app.name);
  expect(action(t().brokenInstallsRerun)).toHaveProperty("disabled",true);
  inspectCleanupRequest.mockResolvedValueOnce({operation_id:75,late:{ok:true,had_command:true,message:"done"}});
  await act(async()=>observeVendor(row.app,75,vi.fn()));
  expect(brokenInstalls).toHaveBeenCalledTimes(2);
  expect(screen.queryByText(row.app.name)).toBeNull();
  expect(officialUninstall).not.toHaveBeenCalled();
});

it("keeps the new scan busy when the earlier post-action scan finishes first",async()=>{
  const finish=observeExit();
  let stale!:()=>void, latest!:()=>void;
  brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValueOnce(complete([row]))
    .mockImplementationOnce(()=>new Promise(done=>{stale=()=>done(complete([row]));}))
    .mockImplementationOnce(()=>new Promise(done=>{latest=()=>done(complete([]));}));
  panel();
  await screen.findByText(row.app.name);
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(()=>expect(brokenInstalls).toHaveBeenCalledTimes(3));
  await act(async()=>finish(true));
  expect(brokenInstalls).toHaveBeenCalledTimes(4);
  await act(async()=>stale());
  const reload=()=>screen.getByRole("button",{name:t().manageReload});
  expect(reload()).toHaveProperty("disabled",true);
  expect(action(t().brokenInstallsRerun)).toHaveProperty("disabled",true);
  await act(async()=>latest());
  expect(reload()).toHaveProperty("disabled",false);
  expect(screen.queryByText(row.app.name)).toBeNull();
  expect(officialUninstall).toHaveBeenCalledOnce();
});

it("a newly saved ignore rule invalidates even an outstanding tool read", async()=>{
  const {watchPendingWrite}=await import("../lib/pendingSources");
  let release!:()=>void;
  brokenInstalls.mockImplementationOnce(()=>new Promise(resolve=>{release=()=>resolve(complete([row]));}))
    .mockResolvedValue(complete([]));
  const earlier=panel();
  earlier.unmount();
  await act(async()=>{await watchPendingWrite("ignore_app_name",Promise.resolve());});
  panel();
  await act(async()=>release());
  expect(screen.queryByText(row.app.name)).toBeNull();
  expect(brokenInstalls).toHaveBeenCalledTimes(2);
});

it.each(["partial","failed","failed-root","complete"] as const)(
  "reads the independent inventory only after a conclusive registration scan (%s)",async mode=>{
    const {toast}=await import("../lib/toast");
    const status=mode==="failed-root"?"complete":mode;
    const next={items:[row],completeness:{status,roots_scanned:3,
      failed_roots:mode==="failed-root"?["HKCU"]:[]}};
    brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValueOnce(next)
      .mockResolvedValue(complete([]));
    officialUninstall.mockResolvedValue({ok:true,had_command:true,message:"done"});
    panel();
    await screen.findByText(row.app.name);
    fireEvent.click(action(t().brokenInstallsRerun));
    if(mode==="complete"){
      await waitFor(()=>expect(officialUninstall).toHaveBeenCalledExactlyOnceWith(row.app,"reviewed"));
      expect(listApps).toHaveBeenCalledOnce();
    }else{
      await waitFor(()=>expect(toast.info).toHaveBeenCalledWith(t().brokenInstallsRerunStale));
      expect(listApps).not.toHaveBeenCalled();
      expect(officialUninstall).not.toHaveBeenCalled();
    }
    expect(cleanupBrokenInstall).not.toHaveBeenCalled();
  },
);

it("refreshes the main inventory and never reruns a filtered or changed product", async()=>{
  const {toast}=await import("../lib/toast");
  brokenInstalls.mockResolvedValue(complete([row]));
  listApps.mockResolvedValueOnce({apps:[],completeness:complete([]).completeness})
    .mockResolvedValueOnce({apps:[{...row.app,version:"changed"}],completeness:complete([]).completeness});
  officialUninstall.mockResolvedValue({ok:true,had_command:true,message:"done"});
  panel();
  await screen.findByText(row.app.name);
  for(const n of [1,2]){
    fireEvent.click(action(t().brokenInstallsRerun));
    await waitFor(()=>expect(listApps).toHaveBeenCalledTimes(n));
    expect(toast.info).toHaveBeenCalledWith(t().brokenInstallsRerunStale);
    expect(officialUninstall).not.toHaveBeenCalled();
  }
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(()=>expect(officialUninstall).toHaveBeenCalledOnce());
});

it("shares outstanding initial inventory reads and suppresses errors after closing",async()=>{
  let fail!:(e:Error)=>void;
  brokenInstalls.mockImplementation(()=>new Promise((_,reject)=>{fail=reject;}));
  const closed=vi.fn(),current=vi.fn();
  for(let i=0;i<3;i++)render(<BrokenInstallsPanel onError={closed} onClose={vi.fn()}/>).unmount();
  render(<BrokenInstallsPanel onError={current} onClose={vi.fn()}/>);
  await act(async()=>fail(Error("fixture only")));
  expect(closed).not.toHaveBeenCalled();
  expect(current).toHaveBeenCalledOnce();
  expect(brokenInstalls).toHaveBeenCalledOnce();
  brokenInstalls.mockResolvedValue(complete([row]));
  fireEvent.click(screen.getAllByRole("button",{name:t().manageReload})[0]!);
  await screen.findByText(row.app.name);
  expect(brokenInstalls).toHaveBeenCalledTimes(2);
});

it("closing an earlier receipt cannot suppress the next delivery",async()=>{
  brokenInstalls.mockResolvedValue(complete([row]));
  let finish!:()=>void;
  officialUninstall.mockResolvedValueOnce({ok:true,had_command:true,message:"done"})
    .mockImplementationOnce(()=>new Promise(ok=>{finish=()=>ok({ok:true,had_command:true,message:"done",
      reboot_initiated:true,reboot_gate_persisted:false});}));
  panel();
  await screen.findByText(row.app.name);
  fireEvent.click(action(t().brokenInstallsRerun));
  await screen.findByText(t().actionDismiss);
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(()=>expect(officialUninstall).toHaveBeenCalledTimes(2));
  fireEvent.click(screen.getByText(t().actionDismiss));
  await act(async()=>finish());
  expect(screen.getByLabelText(t().actionResult).textContent).toContain(t().backendRebootGateNotPersisted);
});

for(const lang of ["zh","en"] as const){
  it("receives a late restart after observing without a second launch "+lang,async()=>{
    setLang(lang);
    brokenInstalls.mockResolvedValue(complete([row]));
    officialUninstall.mockResolvedValue({ok:false,had_command:true,message:"vendor:timeout",operation_id:42});
    inspectCleanupRequest.mockResolvedValue({operation_id:42,report:null,late:{
      ok:true,had_command:true,reboot_initiated:true,reboot_gate_persisted:false,review_record_failed:true,message:"done"}});
    panel();
    await screen.findByText(row.app.name);
    fireEvent.click(action(t().brokenInstallsRerun));
    await waitFor(()=>expect(inspectCleanupRequest).toHaveBeenCalledWith(42,row.app));
    await waitFor(()=>expect(screen.getByLabelText(t().actionResult).textContent).toContain(t().backendRebootGateNotPersisted));
    expect(screen.getByLabelText(t().actionResult).textContent).toContain(t().pendingReviewSaveFailed);
    expect(officialUninstall).toHaveBeenCalledOnce();
  });
  it("does not offer retry while awaiting a restart "+lang,async()=>{
    setLang(lang);
    brokenInstalls.mockResolvedValue(complete([row]));
    officialUninstall.mockResolvedValue({ok:true,had_command:true,review_record_failed:true,
      message:"uninstaller finished (reboot required): msiexec.exe"});
    panel();
    await screen.findByText(row.app.name);
    fireEvent.click(action(t().brokenInstallsRerun));
    const receipt=await screen.findByLabelText(t().actionResult);
    expect(receipt.textContent).toContain(t().pendingReviewSaveFailed);
    expect(receipt.textContent).not.toContain(t().actionRecheck);
  });
}

it.each(["missing","partial","observing"] as const)("refuses an unavailable removal scope (%s)", async reason => {
  const status = complete([{...row, cleanup:reason==="missing"?null:row.cleanup, observing:reason==="observing"}]);
  if(reason==="partial") status.completeness.status="partial";
  brokenInstalls.mockResolvedValue(status);
  panel();
  await screen.findByText(row.app.name);
  expect((action(t().brokenInstallsRemove) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(action(t().brokenInstallsRemove));
  expect(requestConfirmEx).not.toHaveBeenCalled();
  expect(cleanupBrokenInstall).not.toHaveBeenCalled();
  if(reason==="observing") expect((action(t().brokenInstallsRerun) as HTMLButtonElement).disabled).toBe(true);
});

for(const lang of ["zh","en"] as const){
  it.each(["vendor:timeout","vendor:wait"])("distinguishes observation "+lang+" %s",async message=>{
    setLang(lang);
    brokenInstalls.mockResolvedValue(complete([row]));
    officialUninstall.mockResolvedValue({ok:false,had_command:true,message});
    panel();
    await screen.findByText(row.app.name);
    fireEvent.click(action(t().brokenInstallsRerun));
    await waitFor(()=>expect(brokenInstalls).toHaveBeenCalledTimes(3));
    const outcome=screen.getByLabelText(t().actionResult);
    expect(outcome.getAttribute("role")).toBe("status");
    expect(outcome.textContent).toContain(message==="vendor:timeout"?t().batchMonitor:t().batchUnclear);
    expect(outcome.textContent).not.toContain(t().brokenInstallsStillBroken);
    expect(outcome.textContent).not.toContain(t().actionRecheck);
    expect(officialUninstall).toHaveBeenCalledOnce();
  });

  it("a late scan never replaces a later restart warning or revives a dismissed receipt "+lang,async()=>{
    setLang(lang);
    let release!:(response:ReturnType<typeof complete>)=>void;
    const next={...twin,app:{...twin.app,name:"Beta"}};
    brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValueOnce(complete([row]))
      .mockImplementationOnce(()=>new Promise(resolve=>{release=resolve;})).mockResolvedValue(complete([next]));
    officialUninstall.mockResolvedValueOnce({ok:false,had_command:true,message:"1603"})
      .mockResolvedValueOnce({ok:true,had_command:true,message:"done",reboot_initiated:true,reboot_gate_persisted:false});
    listApps.mockResolvedValue({apps:[row.app,next.app],completeness:complete([]).completeness});
    const first=panel();
    await screen.findByText(row.app.name);
    fireEvent.click(action(t().brokenInstallsRerun));
    await waitFor(()=>expect(brokenInstalls).toHaveBeenCalledTimes(3));
    first.unmount();
    panel();
    await screen.findByText(next.app.name);
    fireEvent.click(action(t().brokenInstallsRerun,next));
    await waitFor(()=>expect(screen.getByLabelText(t().actionResult).textContent).toContain(t().backendRebootGateNotPersisted));
    await act(async()=>{release(complete([row]));});
    expect(screen.getByLabelText(t().actionResult).textContent).toContain(t().backendRebootGateNotPersisted);
    expect(officialUninstall).toHaveBeenCalledTimes(2);
  });
}


it.each([
  "uninstaller exited with Some(1602) [vendor_failure]",
  "uninstaller exited with Some(11602) [unknown_failure]",
  "uninstaller timed out (5m): C:/1602/tool.exe",
])("never infers cancellation from digits in a vendor error or path: %s", message => {
  const result = uninstallFeedback({ ok:false, had_command:true, message });
  expect(result.kind).toBe("error");
  expect(result.detail).toBeTruthy();
});

for (const lang of ["zh","en"] as const) {
  it.each([
    ["complete",true,"done","brokenInstallsRerunOk"],
    ["3010",true,"uninstaller finished (reboot required): msiexec.exe","backendRebootRequired"],
    ["3010-unverified",false,"uninstall requires reboot before verification","backendUninstallRebootBeforeVerify"],
    ["1641",true,"official uninstaller initiated reboot; residual cleanup skipped","backendRebootInitiated"],
    ["1641-save",true,"official uninstaller initiated reboot; residual cleanup skipped","backendRebootGateNotPersisted"],
    ["unverified",false,"uninstall registration could not be verified","backendUninstallUnverified"],
    ["cancel",false,"uninstaller exited with Some(1602) [user_cancelled]","uninstallCancelled"],
  ] as const)("reports "+lang+" rerun %s after refresh and language changes",async(mode,ok,message,key)=>{
    setLang(lang);
    brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValueOnce(complete([row])).mockResolvedValue(complete([]));
    officialUninstall.mockResolvedValue({ok,message,had_command:true,reboot_initiated:mode.startsWith("1641"),
      reboot_gate_persisted:mode!=="1641-save",review_record_failed:mode==="1641-save"});
    const draw=()=><BrokenInstallsPanel onClose={vi.fn()} onError={vi.fn()}/>;
    const view=render(draw());
    await screen.findByText(row.app.name);
    fireEvent.click(action(t().brokenInstallsRerun));
    await screen.findByText(t().brokenInstallsEmpty);
    const check=()=>{
      const receipt=screen.getByLabelText(t().actionResult);
      expect(receipt.textContent).toContain(t()[key]);
      expect(receipt.textContent).not.toMatch(/正在重新扫描|rescanning|卸载器失败|Uninstaller failed/i);
      if(mode==="1641-save"){
        expect(receipt.getAttribute("role")).toBe("alert");
        expect(receipt.textContent).toContain(t().pendingReviewSaveFailed);
      }
    };
    check();
    setLang(lang==="en"?"zh":"en");
    view.rerender(draw());
    check();
    expect(officialUninstall).toHaveBeenCalledOnce();
  });
}


it.each([true,false])("keeps the exact registration outcome after refresh, partial=%s",async partial=>{
  const L = t();
  brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValue(complete([]));
  cleanupBrokenInstall.mockResolvedValue({removed:partial?["key-a"]:[],failed:["key-b"],backup_dir:"C:/vault/session"});
  panel();
  await screen.findByText(row.app.name);
  fireEvent.click(action(L.brokenInstallsRemove));
  await screen.findByText(L.brokenInstallsEmpty);
  vi.useFakeTimers();
  try { vi.advanceTimersByTime(8000); } finally { vi.useRealTimers(); }
  const receipt=screen.getByRole("alert",{name:L.actionResult});
  expect(receipt.textContent).toContain(row.app.name);
  expect(receipt.textContent).toContain("C:/vault/session");
  expect(receipt.textContent).toContain("key-b");
  expect(receipt.textContent?.includes("key-a")).toBe(partial);
  expect(cleanupBrokenInstall).toHaveBeenCalledTimes(1);
});

const panel = () =>
  render(<BrokenInstallsPanel onClose={vi.fn()} onError={vi.fn()} />);

/** An action button names its record: two records can share a display name. */
const action = (label: string, target: BrokenInstall = row) =>
  screen.getByRole("button", {
    name: t().brokenInstallsActionFor(label, target.app.name, target.app.install_location, target.guid),
  });
const anyAction = (label: string) => (name: string) => name.startsWith(label);

it("lists a broken MSI record with its missing path and GUID", async () => {
  brokenInstalls.mockResolvedValue(complete([row]));
  panel();
  await screen.findByText("Broken App");
  const L = t();
  expect(screen.getByText(row.app.install_location, { exact: false })).toBeTruthy();
  expect(screen.getByText(row.guid, { exact: false })).toBeTruthy();
  expect(screen.getByText(L.brokenInstallsMissingDir, { exact: false })).toBeTruthy();
});

it("says so when there is nothing to repair", async () => {
  brokenInstalls.mockResolvedValue(complete([]));
  panel();
  await screen.findByText(t().brokenInstallsEmpty);
});

it("re-runs the vendor uninstaller and rescans afterwards", async () => {
  // initial listing, the pre-launch re-check, then the post-uninstall rescan
  brokenInstalls
    .mockResolvedValueOnce(complete([row]))
    .mockResolvedValueOnce(complete([row]))
    .mockResolvedValueOnce(complete([]));
  officialUninstall.mockResolvedValue({ ok: true, message: "done", had_command: true });
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(() => expect(officialUninstall).toHaveBeenCalledWith(row.app, "reviewed"));
  await waitFor(() => expect(brokenInstalls).toHaveBeenCalledTimes(3));
  await screen.findByText(t().brokenInstallsEmpty);
});

it("names the app and the silent start before re-running the uninstaller", async () => {
  // Keep the confirmation open: nothing may reach the backend while the user
  // is still reading it.
  let settle: (result: { ok: boolean; checked: boolean }) => void = () => {};
  requestConfirmEx.mockImplementationOnce(
    () => new Promise(resolve => { settle = resolve; }),
  );
  brokenInstalls.mockResolvedValue(complete([row]));
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledTimes(1));
  const options = requestConfirmEx.mock.calls[0]?.[0] as { title: string; message: string };
  expect(options.title).toBe(t().brokenInstallsRerun);
  expect(options.message).toBe(
    t().brokenInstallsRerunConfirm(row.app.name, t().brokenInstallsTarget(row.app.install_location, row.guid)),
  );
  expect(options.message).toContain(row.app.name);
  expect(options.message).toContain("静默");
  // While the dialog is open, no scan and no uninstall may have started.
  expect(brokenInstalls).toHaveBeenCalledTimes(1);
  expect(officialUninstall).not.toHaveBeenCalled();
  settle({ ok: false, checked: false });
  await waitFor(() => expect(officialUninstall).not.toHaveBeenCalled());
});

it("starts nothing when the re-run confirmation is declined", async () => {
  requestConfirmEx.mockResolvedValueOnce({ ok: false, checked: false });
  brokenInstalls.mockResolvedValue(complete([row]));
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledTimes(1));
  expect(officialUninstall).not.toHaveBeenCalled();
});

it("does not launch when the re-check no longer lists the record", async () => {
  const { toast } = await import("../lib/toast");
  // The directory may have been restored: the fresh scan no longer reports it.
  brokenInstalls
    .mockResolvedValueOnce(complete([row]))
    .mockResolvedValueOnce(complete([]));
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(() => expect(brokenInstalls).toHaveBeenCalledTimes(2));
  expect(officialUninstall).not.toHaveBeenCalled();
  expect(toast.info).toHaveBeenCalledWith(t().brokenInstallsRerunStale);
  await screen.findByText(t().brokenInstallsEmpty);
});

it.each(["broken", "inventory"] as const)("retired verification never publishes %s errors on a reopened page", async stage => {
  let rejectRead!: (error: Error) => void;
  const stale = () => new Promise((_resolve,reject) => { rejectRead = reject; });
  brokenInstalls.mockResolvedValue(complete([row]));
  if (stage === "broken") brokenInstalls.mockResolvedValueOnce(complete([row])).mockImplementationOnce(stale);
  else listApps.mockImplementationOnce(stale);
  const first = panel();
  await screen.findByText(row.app.name);
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(() => expect(rejectRead).toBeTypeOf("function"));
  first.unmount();
  panel();
  await screen.findByText(row.app.name);
  await act(async () => rejectRead(new Error("abandoned-verification")));
  expect(officialUninstall).not.toHaveBeenCalled();
  expect(cleanupBrokenInstall).not.toHaveBeenCalled();
  expect(document.body.textContent).not.toContain("abandoned-verification");
  expect(action(t().brokenInstallsRerun)).toHaveProperty("disabled", false);
});

it("keeps a dispatched uninstaller error visible after the panel reopens", async () => {
  let fail!: (error: Error) => void;
  brokenInstalls.mockResolvedValue(complete([row]));
  officialUninstall.mockImplementationOnce(() => new Promise((_resolve, reject) => { fail = reject; }));
  const first = panel();
  await screen.findByText(row.app.name);
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(() => expect(officialUninstall).toHaveBeenCalledOnce());
  first.unmount();
  panel();
  await screen.findByText(row.app.name);
  await act(async () => fail(new Error("dispatched-failure")));
  expect(screen.getByLabelText(t().actionResult).textContent).toContain("dispatched-failure");
  expect(officialUninstall).toHaveBeenCalledOnce();
});

it.each(["remove","check","vendor"] as const)("identifies the actual pending operation on a broken record (%s)", async phase => {
  let finish!: () => void;
  brokenInstalls.mockResolvedValue(complete([row]));
  if(phase==="check") brokenInstalls.mockResolvedValueOnce(complete([row])).mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve(complete([]));
  }));
  if(phase==="remove") cleanupBrokenInstall.mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve({removed:["broken"],failed:[],backup_dir:"backup"});
  }));
  if(phase==="vendor") officialUninstall.mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve({ok:true,had_command:true,message:"done"});
  }));
  panel();
  await screen.findByText(row.app.name);
  const launch=action(t().brokenInstallsRerun);
  const remove=action(t().brokenInstallsRemove);
  fireEvent.click(phase==="remove"?remove:launch);
  await waitFor(()=>expect(finish).toBeTypeOf("function"));
  try {
    expect(launch).toHaveProperty("disabled",true);
    expect(remove).toHaveProperty("disabled",true);
    expect(officialUninstall).toHaveBeenCalledTimes(Number(phase==="vendor"));
    expect(cleanupBrokenInstall).toHaveBeenCalledTimes(Number(phase==="remove"));
    expect(launch.textContent).toBe(phase==="vendor"?t().brokenInstallsRunning:t().brokenInstallsRerun);
    const progress=()=>phase==="vendor"?t().brokenInstallsRunning:
      phase==="remove"?t().brokenInstallsRemoving:t().brokenInstallsVerifying;
    expect(screen.getByText(row.app.name+" · "+progress())).toBeTruthy();
  } finally { await act(async()=>finish()); }
});

it.each(["vendor","remove"] as const)("keeps the dispatched broken record progress after reopening (%s)",async phase=>{
  let finish!:()=>void;
  brokenInstalls.mockResolvedValue(complete([row]));
  if(phase==="remove") cleanupBrokenInstall.mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve({removed:["broken"],failed:[],backup_dir:"resume-copy"});
  }));
  else officialUninstall.mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve({ok:true,had_command:true,message:"done"});
  }));
  const first=panel();
  await screen.findByText(row.app.name);
  fireEvent.click(action(phase==="vendor"?t().brokenInstallsRerun:t().brokenInstallsRemove));
  await waitFor(()=>expect(finish).toBeTypeOf("function"));
  first.unmount();
  const view=panel();
  const progress=()=>row.app.name+" · "+(phase==="vendor"?t().brokenInstallsRunning:t().brokenInstallsRemoving);
  try {
    await screen.findByText(row.app.name);
    expect.soft(screen.queryByText(progress())).toBeTruthy();
    setLang("en");
    view.rerender(<BrokenInstallsPanel onClose={vi.fn()} onError={vi.fn()}/>);
    expect.soft(screen.queryByText(progress())).toBeTruthy();
    expect(action(t().brokenInstallsRemove)).toHaveProperty("disabled",true);
    expect(action(t().brokenInstallsRerun)).toHaveProperty("disabled",true);
    fireEvent.click(action(t().brokenInstallsRemove));
  } finally { await act(async()=>finish()); }
  await waitFor(()=>expect(screen.queryByText(progress())).toBeNull());
  expect(officialUninstall).toHaveBeenCalledTimes(Number(phase==="vendor"));
  expect(cleanupBrokenInstall).toHaveBeenCalledTimes(Number(phase==="remove"));
  if(phase==="remove")expect(screen.getByText("resume-copy")).toBeTruthy();
});


it.each(["version","install_location","publisher","install_date"] as const)(
  "keeps dispatched progress on the confirmed record when %s changes",async field=>{
    let finish!:()=>void;
    brokenInstalls.mockResolvedValue(complete([row]));
    officialUninstall.mockImplementationOnce(()=>new Promise(resolve=>{
      finish=()=>resolve({ok:true,had_command:true,message:"done"});
    }));
    const first=panel();
    await screen.findByText(row.app.name);
    fireEvent.click(action(t().brokenInstallsRerun));
    await waitFor(()=>expect(officialUninstall).toHaveBeenCalledOnce());
    first.unmount();
    const newer=sameCode({[field]:field==="install_location"?"D:\\Other":"changed"});
    brokenInstalls.mockResolvedValue(complete([newer]));
    const next=panel();
    try {
      await screen.findByText(newer.app.name);
      const button=action(t().brokenInstallsRerun,newer);
      expect.soft(button.textContent).toBe(t().brokenInstallsRerun);
      expect(button).toHaveProperty("disabled",true);
      fireEvent.click(button);
      const active=next.container.querySelector('[role="status"]');
      expect.soft(active?.textContent).toContain(row.app.install_location);
      expect.soft(active?.textContent).toContain(row.app.version);
      expect.soft(active?.textContent).toContain(row.guid);
    } finally {await act(async()=>finish());}
    expect(officialUninstall).toHaveBeenCalledOnce();
    expect(cleanupBrokenInstall).not.toHaveBeenCalled();
  },
);


it.each(["vendor","remove"] as const)("identifies the original broken record through %s completion",async mode=>{
  let finish!:()=>void;
  const original=sameCode({install_location:"C:\\Apps\\Broken  App",publisher:"Publisher  A"});
  brokenInstalls.mockResolvedValue(complete([original]));
  listApps.mockResolvedValue({apps:[original.app],completeness:complete([]).completeness});
  if(mode==="vendor")officialUninstall.mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve({ok:false,had_command:true,message:"1603"});
  }));
  else cleanupBrokenInstall.mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve({removed:["record"],failed:[],backup_dir:"backup"});
  }));
  const first=panel();
  await screen.findByText(original.app.name);
  const button=screen.getByRole("button",{name:anyAction(mode==="vendor"?t().brokenInstallsRerun:t().brokenInstallsRemove)});
  fireEvent.click(button);
  await waitFor(()=>expect(finish).toBeTypeOf("function"));
  first.unmount();
  expect(requestConfirmEx).toHaveBeenCalledWith(expect.objectContaining(mode==="vendor"
    ? {targets: [expect.stringContaining(original.app.version)]}
    : {targetContext:expect.stringContaining(original.app.version)}));
  const updated=sameCode({version:"updated",install_location:"C:\\Apps\\Broken App",publisher:"Publisher A"});
  brokenInstalls.mockResolvedValue(complete([updated]));
  const opened=panel();
  try {
    await screen.findByText(updated.app.name);
    const oldPath=opened.container.querySelector('[role="status"] > div')!;
    const newPath=screen.getByText(updated.app.install_location,{selector:".tool-record-text span"});
    expect.soft(getComputedStyle(oldPath).whiteSpace).toMatch(/pre-wrap|break-spaces/);
    expect.soft(getComputedStyle(newPath).whiteSpace).toMatch(/pre-wrap|break-spaces/);
    expect.soft(oldPath.textContent).toContain(original.app.install_location);
  }finally{await act(async()=>finish());}
  for(const lang of ["zh","en"] as const){
    setLang(lang);
    opened.rerender(<BrokenInstallsPanel onClose={vi.fn()} onError={vi.fn()}/>);
    const result=await screen.findByLabelText(t().actionResult);
    const detail=result.querySelector("details")!;
    for(const value of [original.app.version,original.app.install_location,original.app.source,original.app.registry_key,
      original.app.publisher,original.app.install_date,original.guid]){
      expect.soft(detail.textContent).toContain(value);
    }
    expect(detail.textContent).not.toContain(updated.app.version);
  }
  expect(officialUninstall).toHaveBeenCalledTimes(Number(mode==="vendor"));
  expect(cleanupBrokenInstall).toHaveBeenCalledTimes(Number(mode==="remove"));
});


it.each(["zh","en"] as const)("distinguishes duplicate record controls without inferring a timeout in %s",async lang=>{
  setLang(lang);
  const sibling={...sameCode({source:"HKCU",registry_key:"other-registration"}),cleanup:undefined};
  brokenInstalls.mockResolvedValue(complete([{...row,cleanup:undefined},sibling]));
  const view=panel();
  const buttons=await screen.findAllByRole("button",{name:anyAction(t().brokenInstallsRerun)});
  expect(buttons).toHaveLength(2);
  expect.soft(new Set(buttons.map(item=>item.getAttribute("aria-label"))).size).toBe(2);
  expect.soft(buttons[0]?.getAttribute("aria-label")).toContain(row.app.source);
  expect.soft(buttons[1]?.getAttribute("aria-label")).toContain(sibling.app.registry_key);
  view.unmount();
  brokenInstalls.mockResolvedValueOnce(complete([{...row,observing:true}]));
  panel();
  await screen.findByText(row.app.name);
  expect.soft(screen.queryByText(t().batchMonitor)).toBeNull();
  expect(screen.getByRole("status").textContent).toBeTruthy();
  expect(action(t().brokenInstallsRerun)).toHaveProperty("disabled",true);
  expect(officialUninstall).not.toHaveBeenCalled();
});


it.each(["zh","en"] as const)("names every matching registration after accessible whitespace normalization in %s", async lang=>{
  setLang(lang);
  const first={...sameCode({registry_key:"Broken App"}),cleanup:undefined};
  const next={...sameCode({registry_key:"Broken  App"}),cleanup:undefined};
  brokenInstalls.mockResolvedValue(complete([first,next]));
  panel();
  await screen.findAllByRole("button",{name:anyAction(t().brokenInstallsRerun)});
  for(const label of [t().brokenInstallsRerun,t().brokenInstallsRemove]){
    const names=new Set<string>();
    const buttons=screen.getAllByRole("button",{name:(name)=>{
      if(!name.startsWith(label))return false;
      names.add(name);
      return true;
    }});
    expect(buttons).toHaveLength(2);
    expect.soft(names.size).toBe(2);
    for(const name of names)expect.soft(name).toContain(row.app.source);
  }
  requestConfirmEx.mockResolvedValueOnce({ok:false,checked:false});
  const secondButton=screen.getAllByRole("button",{name:anyAction(t().brokenInstallsRerun)})[1]!;
  fireEvent.click(secondButton);
  await waitFor(()=>expect(requestConfirmEx).toHaveBeenCalledOnce());
  expect.soft(requestConfirmEx).toHaveBeenCalledWith(expect.objectContaining({
    targets:[expect.stringContaining(lang==="zh"?"第 2 条登记":"Record 2")],
  }));
  expect(officialUninstall).not.toHaveBeenCalled();
  expect(cleanupBrokenInstall).not.toHaveBeenCalled();
});

it.each(["zh","en"] as const)("follows the exact registration across a reordered list in %s",async lang=>{
  setLang(lang);
  const first={...sameCode({registry_key:"Registry Slot"}),cleanup:undefined};
  const other={...sameCode({registry_key:"Registry  Slot"}),cleanup:undefined};
  const before={...twin,app:{...twin.app,name:"Earlier"}};
  const updated=complete([first,other]);
  brokenInstalls.mockResolvedValueOnce(complete([before,first,other])).mockResolvedValue(updated);
  let inventory!:()=>void;
  listApps.mockImplementationOnce(()=>new Promise(resolve=>{
    inventory=()=>resolve({apps:[first.app],completeness:updated.completeness});
  }));
  let finish!:()=>void;
  officialUninstall.mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve({ok:true,had_command:true,message:"done"});
  }));
  const view=panel();
  const buttons=await screen.findAllByRole("button",{name:anyAction(t().brokenInstallsRerun)});
  fireEvent.click(buttons[1]!);
  await waitFor(()=>expect(inventory).toBeTypeOf("function"));
  const check=(index:number)=>{
    const current=screen.getAllByRole("button",{name:anyAction(t().brokenInstallsRerun)});
    const progress=screen.getByRole("status").textContent;
    expect.soft(current[index-1]!.getAttribute("aria-label")).toContain(t().brokenRecordPosition(index));
    expect.soft(progress).toContain(t().brokenRecordPosition(index));
    expect.soft(progress).not.toContain(t().brokenRecordPosition(2));
    const details=screen.getByRole("status").querySelector("div")!.textContent;
    expect.soft(details.split("\n")[1]?.split(" · ").at(-1)).toBe(first.app.registry_key);
    expect.soft(details).not.toContain(other.app.registry_key);
  };
  check(1);
  expect(officialUninstall).not.toHaveBeenCalled();
  await act(async()=>inventory());
  await waitFor(()=>expect(finish).toBeTypeOf("function"));
  try {
    check(1);
    view.unmount();
    brokenInstalls.mockResolvedValueOnce(complete([before,other,first]));
    panel();
    await screen.findByText("Earlier");
    check(3);
  }finally{await act(async()=>finish());}
  const detail=(await screen.findByLabelText(t().actionResult)).querySelector("details")!.textContent;
  expect.soft(detail).toContain(lang==="zh"?"选中时为第 2 条登记":"Record 2 when selected");
  expect.soft(detail).toContain(first.app.registry_key);
  expect.soft(detail).not.toContain(other.app.registry_key);
  expect(officialUninstall).toHaveBeenCalledExactlyOnceWith(first.app,"reviewed");
  expect(cleanupBrokenInstall).not.toHaveBeenCalled();
});

it.each(["retry","leave","supersede","dispatched"] as const)(
  "keeps the record failure in the current language and retires only its own read (%s)",async mode=>{
    const {useAppCoreState}=await import("../hooks/useAppCoreState");
    const vendor=await import("../lib/vendorReview");
    const review=vi.spyOn(vendor,"confirmVendor");
    const sent=mode==="dispatched";
    if(sent)officialUninstall.mockRejectedValueOnce(new Error("personal:identity"));
    else review.mockRejectedValueOnce(new Error("personal:identity"));
    brokenInstalls.mockResolvedValue(complete([row]));
    function Page({open=true}:{open?:boolean}){
      const core=useAppCoreState();
      return <>
        <output data-testid="banner">{core.error}</output>
        <button onClick={()=>core.setError("later")}>replace</button>
        {open&&<BrokenInstallsPanel onClose={vi.fn()} onError={core.setError}/>}
      </>;
    }
    const view=render(<Page/>);
    try {
      await screen.findByText(row.app.name);
      fireEvent.click(action(t().brokenInstallsRerun));
      const banner=screen.getByTestId("banner");
      await waitFor(()=>expect(banner.textContent).toBe(t().reviewIdentity));
      const old=t().reviewIdentity;
      setLang("en");
      view.rerender(<Page/>);
      expect.soft(banner.textContent).toBe(t().reviewIdentity);
      const alerts=screen.getAllByRole("alert");
      expect(alerts).toHaveLength(2);
      for(const alert of alerts){
        expect.soft(alert.textContent).toContain(t().reviewIdentity);
        expect.soft(alert.textContent).not.toContain(old);
      }
      expect(brokenInstalls).toHaveBeenCalledTimes(2);
      if(mode==="supersede")fireEvent.click(screen.getByText("replace"));
      if(mode==="leave")view.rerender(<Page open={false}/>);
      else{
        fireEvent.click(screen.getAllByRole("button",{name:t().manageReload})[0]!);
        await screen.findByRole("button",{name:anyAction(t().brokenInstallsRerun)});
      }
      expect.soft(banner.textContent).toBe(sent?t().reviewIdentity:mode==="supersede"?"later":"");
      expect(officialUninstall).toHaveBeenCalledTimes(Number(sent));
      expect(cleanupBrokenInstall).not.toHaveBeenCalled();
    } finally {review.mockRestore();setLang("zh");}
  },
);

it.each(["empty", "failed"] as const)("never revives a stale review after a newer %s scan",async mode=>{
  const vendor = await import("../lib/vendorReview");
  const confirm = vi.spyOn(vendor,"confirmVendor").mockResolvedValueOnce("reviewed").mockResolvedValueOnce("would-confirm");
  const finish=observeExit();
  officialUninstall.mockResolvedValue({ok:true,had_command:true,message:"done"});
  brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValueOnce(complete([row]))
    .mockResolvedValueOnce(complete([{...row,observing:true}])).mockResolvedValue(complete([row]));
  panel();
  try {
    await screen.findByText(row.app.name);
    fireEvent.click(action(t().brokenInstallsRerun));
    await waitFor(()=>expect(brokenInstalls).toHaveBeenCalledTimes(3));
    expect(screen.getByLabelText(t().actionResult).textContent).toContain(t().batchMonitor);
    const reload=screen.getByRole("button",{name:t().manageReload});
    await waitFor(()=>expect(reload).toHaveProperty("disabled",false));
    fireEvent.click(reload);
    await waitFor(()=>expect(action(t().brokenInstallsRerun)).toHaveProperty("disabled",false));
    let resume!:()=>void;
    brokenInstalls.mockImplementationOnce(()=>new Promise(resolve=>{ resume=()=>resolve(complete([row])); }));
    fireEvent.click(action(t().brokenInstallsRerun));
    await waitFor(()=>expect(resume).toBeTypeOf("function"));
    if (mode==="empty") brokenInstalls.mockResolvedValue(complete([]));
    else brokenInstalls.mockRejectedValue(new Error("fresh scan unavailable"));
    await act(async()=>finish(true));
    await waitFor(()=>expect(screen.queryByText(row.app.name)).toBeNull());
    await act(async()=>resume());
    expect.soft(confirm).toHaveBeenCalledOnce();
    expect.soft(screen.queryByText(row.app.name)===null).toBe(true);
    expect.soft(officialUninstall).toHaveBeenCalledOnce();
    expect(screen.getByLabelText(t().actionResult).textContent).toContain(t().brokenInstallsRerunOk);
  } finally { confirm.mockRestore(); }
});

it("releases a superseded record check without waiting for its old response",async()=>{
  const vendor = await import("../lib/vendorReview");
  const confirm = vi.spyOn(vendor,"confirmVendor").mockResolvedValueOnce("reviewed").mockResolvedValueOnce("would-confirm");
  const finish=observeExit();
  officialUninstall.mockResolvedValue({ok:true,had_command:true,message:"done"});
  brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValueOnce(complete([row]))
    .mockResolvedValueOnce(complete([{...row,observing:true}])).mockResolvedValue(complete([row]));
  panel();
  try {
    await screen.findByText(row.app.name);
    fireEvent.click(action(t().brokenInstallsRerun));
    await waitFor(()=>expect(brokenInstalls).toHaveBeenCalledTimes(3));
    expect(screen.getByLabelText(t().actionResult).textContent).toContain(t().batchMonitor);
    const reload=screen.getByRole("button",{name:t().manageReload});
    await waitFor(()=>expect(reload).toHaveProperty("disabled",false));
    fireEvent.click(reload);
    await waitFor(()=>expect(action(t().brokenInstallsRerun)).toHaveProperty("disabled",false));
    let resume!:()=>void;
    brokenInstalls.mockImplementationOnce(()=>new Promise(resolve=>{ resume=()=>resolve(complete([row])); }));
    fireEvent.click(action(t().brokenInstallsRerun));
    await waitFor(()=>expect(resume).toBeTypeOf("function"));
    brokenInstalls.mockResolvedValue(complete([twin]));
    await act(async()=>finish(true));
    const next = await screen.findByRole("button",{name:t().brokenInstallsActionFor(t().brokenInstallsRerun,twin.app.name,twin.app.install_location,twin.guid)});
    expect.soft(next).toHaveProperty("disabled",false);
    await act(async()=>resume());
    expect.soft(confirm).toHaveBeenCalledOnce();

    expect.soft(officialUninstall).toHaveBeenCalledOnce();
    expect(screen.getByLabelText(t().actionResult).textContent).toContain(t().brokenInstallsRerunOk);
  } finally { confirm.mockRestore(); }
});

it("keeps a previous terminal result through an abandoned preflight", async () => {
  const vendor = await import("../lib/vendorReview");
  let resume!:()=>void;
  const confirm = vi.spyOn(vendor,"confirmVendor").mockResolvedValueOnce("reviewed")
    .mockImplementationOnce(()=>new Promise(resolve=>{resume=()=>resolve(undefined);}));
  const finish=observeExit();
  brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValueOnce(complete([row]))
    .mockResolvedValueOnce(complete([{...row,observing:true}])).mockResolvedValue(complete([row]));
  panel();
  try {
    await screen.findByText(row.app.name);
    fireEvent.click(action(t().brokenInstallsRerun));
    await waitFor(()=>expect(brokenInstalls).toHaveBeenCalledTimes(3));
    expect(screen.getByLabelText(t().actionResult).textContent).toContain(t().batchMonitor);
    const reload=screen.getByRole("button",{name:t().manageReload});
    await waitFor(()=>expect(reload).toHaveProperty("disabled",false));
    fireEvent.click(reload);
    await waitFor(()=>expect(action(t().brokenInstallsRerun)).toHaveProperty("disabled",false));
    fireEvent.click(action(t().brokenInstallsRerun));
    await waitFor(()=>expect(resume).toBeTypeOf("function"));
    expect(confirm.mock.calls[1]?.[5]?.aborted).toBe(false);
    await act(async()=>finish(true));
    expect(confirm.mock.calls[1]?.[5]?.aborted).toBe(true);
    await act(async()=>resume());
    expect(confirm).toHaveBeenCalledTimes(2);
    expect(officialUninstall).toHaveBeenCalledOnce();
    expect(screen.getByLabelText(t().actionResult).textContent).toContain(t().brokenInstallsRerunOk);
  } finally { confirm.mockRestore(); }
});

it("drops the rows when the re-check cannot be read", async () => {
  brokenInstalls
    .mockResolvedValueOnce(complete([row]))
    .mockRejectedValueOnce("scan failed");
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(() => expect(brokenInstalls).toHaveBeenCalledTimes(2));
  expect(officialUninstall).not.toHaveBeenCalled();
  // No stale row may keep offering either action.
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: anyAction(t().brokenInstallsRerun) })).toBeNull(),
  );
  expect(screen.queryByRole("button", { name: anyAction(t().brokenInstallsRemove) })).toBeNull();
});

it("keeps the row usable when the uninstaller fails but the record is still listed", async () => {
  const { toast } = await import("../lib/toast");
  brokenInstalls.mockResolvedValue(complete([row]));
  officialUninstall.mockResolvedValue({ ok: false, message: "1603", had_command: true });
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(() => expect(officialUninstall).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(toast.info).toHaveBeenCalledWith(t().brokenInstallsStillBroken));
  expect(action(t().brokenInstallsRerun)).toBeTruthy();
});

it("removes a broken record only after confirmation and reports the backup", async () => {
  const { toast } = await import("../lib/toast");
  brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValueOnce(complete([]));
  cleanupBrokenInstall.mockResolvedValue({
    removed: [row.app.registry_key],
    failed: [],
    backup_dir: "C:\\ProgramData\\Remova\\Backup\\sess",
  });
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(action(t().brokenInstallsRemove));
  await waitFor(() =>
    expect(cleanupBrokenInstall).toHaveBeenCalledWith(row),
  );
  expect(requestConfirmEx).toHaveBeenCalledWith(expect.objectContaining({targets:row.cleanup!.map(key=>key.path)}));
  await waitFor(() => expect(toast.success).toHaveBeenCalled());
  await waitFor(() => expect(brokenInstalls).toHaveBeenCalledTimes(2));
});

it("offers an elevated restart when removal is refused for admin rights", async () => {
  const { toast } = await import("../lib/toast");
  brokenInstalls.mockResolvedValue(complete([row]));
  cleanupBrokenInstall.mockRejectedValue(
    "administrator privileges are required for machine-wide records",
  );
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(action(t().brokenInstallsRemove));
  await waitFor(() => expect(cleanupBrokenInstall).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledTimes(2));
  expect(requestConfirmEx).toHaveBeenLastCalledWith(
    expect.objectContaining({ message: t().brokenInstallsNeedAdmin }),
  );
  await waitFor(() => expect(elevateRestart).toHaveBeenCalledTimes(1));
  expect(toast.error).not.toHaveBeenCalled();
});

it("keeps standard privileges when the elevation prompt is declined", async () => {
  requestConfirmEx
    .mockResolvedValueOnce({ ok: true, checked: false })
    .mockResolvedValueOnce({ ok: false, checked: false });
  brokenInstalls.mockResolvedValue(complete([row]));
  cleanupBrokenInstall.mockRejectedValue(
    "administrator privileges are required for machine-wide records",
  );
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(action(t().brokenInstallsRemove));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledTimes(2));
  expect(elevateRestart).not.toHaveBeenCalled();
});

it("reports other removal failures without the elevation prompt", async () => {
  const { toast } = await import("../lib/toast");
  brokenInstalls.mockResolvedValue(complete([row]));
  cleanupBrokenInstall.mockRejectedValue("boom");
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(action(t().brokenInstallsRemove));
  await waitFor(() => expect(toast.error).toHaveBeenCalled());
  expect(toast.error).toHaveBeenCalledWith(
    t().brokenInstallsRemoveFailed("操作失败：boom"),
  );
  expect(elevateRestart).not.toHaveBeenCalled();
});

// Two products can share a display name. The list showed both paths, but the
// action buttons and both confirmations named only that shared name.
const twin: BrokenInstall = {
  ...row,
  cleanup: [{path:"broken-app-twin",stamp:"3"}],
  guid: "{22222222-2222-2222-2222-222222222222}",
  app: {
    ...row.app,
    version: "9.9.9",
    install_location: "D:\\Games\\Broken App",
    uninstall_string: "MsiExec.exe /X{22222222-2222-2222-2222-222222222222}",
    registry_key: "broken-app-twin",
  },
};

it.each([["zh"], ["en"]] as const)("tells two same-named records apart in every action and confirmation (%s)", async language => {
  setLang(language);
  const L = t();
  brokenInstalls.mockResolvedValue(complete([row, twin]));
  panel();
  await screen.findByText(twin.app.install_location);
  // Four actions, four names: each one says which record it is for.
  const named = screen.getAllByRole("button").map(button => button.getAttribute("aria-label") ?? "");
  expect(new Set(named.filter(name => name.includes(row.app.name))).size).toBe(4);
  expect(named).toContain(L.brokenInstallsActionFor(L.brokenInstallsRerun, row.app.name, row.app.install_location, row.guid));
  expect(named).toContain(L.brokenInstallsActionFor(L.brokenInstallsRemove, twin.app.name, twin.app.install_location, twin.guid));

  // Re-run the second record: its confirmation names that record alone.
  // Both confirmations are declined, so nothing reaches the backend. Queued
  // per call: a standing implementation would outlive this test.
  requestConfirmEx.mockResolvedValueOnce({ ok: false, checked: false });
  requestConfirmEx.mockResolvedValueOnce({ ok: false, checked: false });
  fireEvent.click(action(L.brokenInstallsRerun, twin));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledTimes(1));
  expect(requestConfirmEx).toHaveBeenLastCalledWith(expect.objectContaining({
    message: L.brokenInstallsRerunConfirm(twin.app.name, L.brokenInstallsTarget(twin.app.install_location, twin.guid)),
  }));
  expect(officialUninstall).not.toHaveBeenCalled();
  // Remove the second record: same rule, and cancelling starts nothing.
  fireEvent.click(action(L.brokenInstallsRemove, twin));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledTimes(2));
  expect(requestConfirmEx).toHaveBeenLastCalledWith(expect.objectContaining({
    message: L.brokenInstallsRemoveConfirm(twin.app.name, L.brokenInstallsTarget(twin.app.install_location, twin.guid)),
  }));
  expect(cleanupBrokenInstall).not.toHaveBeenCalled();
});

it("submits only the record whose action was chosen", async () => {
  brokenInstalls.mockResolvedValue(complete([row, twin]));
  cleanupBrokenInstall.mockResolvedValue({ removed: [], failed: [], backup_dir: "" });
  panel();
  await screen.findByText(twin.app.install_location);
  fireEvent.click(action(t().brokenInstallsRemove, twin));
  await waitFor(() => expect(cleanupBrokenInstall).toHaveBeenCalledTimes(1));
  expect(cleanupBrokenInstall).toHaveBeenCalledWith(twin);
});

// The product code alone is not the record: another registration can carry
// it. Only the very record the user confirmed may receive the action.
const sameCode = (app: Partial<typeof row.app>): BrokenInstall => ({ ...row, app: { ...row.app, ...app } });

it.each([
  ["a new generation under the same key", { ...row, retry_stamp: "replaced" }],
  ["a record whose generation can no longer be read", { ...row, retry_stamp: null }],
  ["a registration from another source", sameCode({ source: "HKCU", registry_key: "broken-app-user" })],
  ["a registration under another key", sameCode({ registry_key: "broken-app-elsewhere" })],
  ["a replacement version", sameCode({ version:"12" })],
  ["a different missing location", sameCode({ install_location:"C:/Other" })],
  ["a different publisher", sameCode({ publisher:"Other" })],
  ["a newer installation", sameCode({ install_date:"2026-12-20" })],
  ["the same registration twice", "duplicate"],
] as const)("does not hand a confirmed re-run to %s that shares the product code", async (_case, other) => {
  const { toast } = await import("../lib/toast");
  const listing: BrokenInstall[] = other === "duplicate" ? [row, { ...row }] : [other];
  brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValueOnce(complete(listing));
  panel();
  await screen.findByText(row.app.install_location);
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(() => expect(brokenInstalls).toHaveBeenCalledTimes(2));
  expect(officialUninstall).not.toHaveBeenCalled();
  expect(toast.info).toHaveBeenCalledWith(t().brokenInstallsRerunStale);
});

it("re-runs the confirmed record while another registration shares its product code", async () => {
  brokenInstalls
    .mockResolvedValueOnce(complete([row]))
    .mockResolvedValueOnce(complete([row, sameCode({ source: "HKCU", registry_key: "broken-app-user" })]))
    .mockResolvedValueOnce(complete([]));
  officialUninstall.mockResolvedValue({ ok: true, message: "done", had_command: true });
  panel();
  await screen.findByText(row.app.install_location);
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(() => expect(officialUninstall).toHaveBeenCalledTimes(1));
  expect(officialUninstall).toHaveBeenCalledWith(row.app, "reviewed");
});

it("hands the re-run the record as the fresh scan read it", async () => {
  const fresh: BrokenInstall = {
    ...row,
    app: { ...row.app, uninstall_string: `${row.app.uninstall_string} /qn` },
  };
  listApps.mockResolvedValue({apps:[fresh.app],completeness:complete([]).completeness});
  brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValue(complete([fresh]));
  officialUninstall.mockResolvedValue({ ok: false, message: "1603", had_command: true });
  panel();
  await screen.findByText(row.app.install_location);
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(() => expect(officialUninstall).toHaveBeenCalledWith(fresh.app, "reviewed"));
});

it.each(["zh","en"] as const)("uses the current language for the admin offer after a delayed refusal in %s", async lang => {
  setLang(lang);
  brokenInstalls.mockResolvedValue(complete([row]));
  let refuse!: () => void;
  cleanupBrokenInstall.mockImplementationOnce(()=>new Promise((_,reject)=>{
    refuse=()=>reject(new Error("administrator privileges are required for machine-wide records"));
  }));
  requestConfirmEx.mockResolvedValueOnce({ok:true,checked:false}).mockResolvedValueOnce({ok:false,checked:false});
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(action(t().brokenInstallsRemove));
  await waitFor(()=>expect(cleanupBrokenInstall).toHaveBeenCalledOnce());
  setLang(lang==="zh"?"en":"zh");
  await act(async()=>{refuse();});
  expect(elevateRestart).not.toHaveBeenCalled();
  expect(requestConfirmEx).toHaveBeenCalledTimes(2);
  expect(requestConfirmEx.mock.calls[1]![0].message).toBe(t().brokenInstallsNeedAdmin);
});

it.each(["success","partial","error","detached"] as const)("publishes a %s registration result in the current language",async kind=>{
  const {toast} = await import("../lib/toast");
  brokenInstalls.mockResolvedValue(complete([row]));
  let finish!:()=>void;
  cleanupBrokenInstall.mockImplementationOnce(()=>new Promise((resolve,reject)=>{
    finish=()=> {
      if(kind==="detached") reject(new Error("administrator privileges are required for machine-wide records"));
      else if(kind==="error") reject(new Error("failed"));
      else resolve({removed:["one"],failed:kind==="partial"?["blocked"]:[],backup_dir:"saved"});
    };
  }));
  const view=panel();
  await screen.findByText("Broken App");
  fireEvent.click(action(t().brokenInstallsRemove));
  await waitFor(()=>expect(cleanupBrokenInstall).toHaveBeenCalledOnce());
  if(kind==="detached") view.unmount();
  setLang("en");
  await act(async()=>{finish();});
  expect(elevateRestart).not.toHaveBeenCalled();
  expect(requestConfirmEx).toHaveBeenCalledTimes(1);
  if(kind==="success") expect(toast.success).toHaveBeenCalledWith(t().brokenInstallsRemoveOk,{detail:"saved"});
  if(kind==="partial") expect(toast.error).toHaveBeenCalledWith(t().brokenInstallsRemovePartial(1),{detail:"saved"});
  if(kind==="detached") expect(toast.error).toHaveBeenCalledWith(t().brokenInstallsNeedAdmin);
  if(kind==="error") expect(toast.error).toHaveBeenCalledWith(expect.stringContaining(t().brokenInstallsRemoveFailed("").trim()));
});

it.each(["zh","en"] as const)("states the privilege requirement without promising a restart in %s",async lang=>{
  setLang(lang);
  brokenInstalls.mockResolvedValue(complete([row]));
  cleanupBrokenInstall.mockRejectedValueOnce("administrator privileges are required for machine-wide records");
  requestConfirmEx.mockResolvedValueOnce({ok:true,checked:false}).mockResolvedValueOnce({ok:false,checked:false});
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(action(t().brokenInstallsRemove));
  await waitFor(()=>expect(requestConfirmEx).toHaveBeenCalledTimes(2));
  expect(elevateRestart).not.toHaveBeenCalled();
  const result=screen.getByRole("alert",{name:t().actionResult});
  expect(result.textContent).toContain(t().brokenInstallsNeedAdmin);
  expect(result.textContent).not.toMatch(/将以管理员身份重启|will restart elevated/i);
});

it.each(["zh","en"] as const)("asks for a manual check when observation is unavailable in %s",async lang=>{
  setLang(lang);
  brokenInstalls.mockResolvedValue(complete([row]));
  officialUninstall.mockResolvedValue({ok:false,had_command:true,message:"vendor:unavailable"});
  panel();
  await screen.findByText(row.app.name);
  fireEvent.click(action(t().brokenInstallsRerun));
  await waitFor(()=>expect(officialUninstall).toHaveBeenCalledOnce());
  const outcome=await screen.findByLabelText(t().actionResult);
  expect(outcome.textContent).toMatch(lang==="zh"?/手动核对/:/check manually/i);
  expect(outcome.textContent).not.toContain(t().batchMonitor);
  expect(outcome.textContent).not.toContain(t().uninstallOk);
  expect(cleanupBrokenInstall).not.toHaveBeenCalled();
});
