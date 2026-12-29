// @vitest-environment jsdom
// M4 (SOP §9.3): lock diagnosis is read-only; "end and retry" is only offered
// for images inside the app's install directory and always asks first.
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { CleanupResultDetails } from "../components/CleanupResultDetails";
import { setLang, t } from "../i18n";
import type { LockingProcess } from "../types";

const openPath = vi.fn();
const diagnoseLockedPath = vi.fn();
const endLockingProcess = vi.fn();
const requestConfirmEx = vi.fn();
vi.mock("../lib/api", () => ({
  api: {
    openPath: (...a: unknown[]) => openPath(...a),
    diagnoseLockedPath: (...a: unknown[]) => diagnoseLockedPath(...a),
    endLockingProcess: (...a: unknown[]) => endLockingProcess(...a),
  },
}));
vi.mock("../lib/confirm", () => ({
  requestConfirmEx: (...a: unknown[]) => requestConfirmEx(...a),
}));

const root = "C:\\Apps\\Demo";
const item = {
  path: "C:\\Apps\\Demo\\cache",
  kind: "dir",
  status: "failed",
  message: "os error 32",
};
const procs: LockingProcess[] = [
  { pid: 123, name: "Demo", confirmation: "original", path: "C:\\Apps\\Demo\\demo.exe" },
  { pid: 456, name: "Other", path: "C:\\Other\\other.exe" },
];

beforeEach(() => {
  vi.clearAllMocks();
  setLang("zh");
  diagnoseLockedPath.mockResolvedValue(procs);
  requestConfirmEx.mockResolvedValue({ ok: true, checked: false });
  endLockingProcess.mockResolvedValue(undefined);
});
afterEach(cleanup);

it.each(["diagnose","end","retry","rescan","open"] as const)(
  "retranslates a retained lock failure after %s without repeating the request",async step=>{
    const reason=new Error("inventory:rules");
    const followUp=vi.fn().mockRejectedValue(reason);
    if(step==="diagnose")diagnoseLockedPath.mockRejectedValueOnce(reason);
    if(step==="end")endLockingProcess.mockRejectedValueOnce(reason);
    if(step==="open")openPath.mockRejectedValueOnce(reason);
    const page=()=><CleanupResultDetails items={[item]} lockRoot={root}
      {...(step==="rescan"?{onRescan:followUp}:{onRetry:followUp})}/>;
    const view=render(page());
    fireEvent.click(screen.getByRole("button",{name:step==="open"?t().openLocation+": "+item.path:t().lockDiagnose}));
    if(step!=="diagnose"&&step!=="open"){
      fireEvent.click(await screen.findByRole("button",{name:step==="rescan"?t().lockEndRescan:t().lockEndRetry}));
    }
    const expected=()=>{
      const L=t(),reason=L.inventoryRules;
      return step==="open"?item.path+": "+reason:step==="diagnose"?L.lockDiagnoseFailed(reason):
        step==="end"?L.lockEndFailed(reason):step==="retry"?L.lockRetryFailed(reason):L.lockRescanFailed(reason);
    };
    await waitFor(()=>expect(view.container.textContent).toContain(expected()));
    const old=expected();
    setLang("en");
    view.rerender(page());
    expect.soft(view.container.textContent).toContain(expected());
    expect.soft(view.container.textContent).not.toContain(old);
    expect(diagnoseLockedPath).toHaveBeenCalledTimes(Number(step!=="open"));
    expect(openPath).toHaveBeenCalledTimes(Number(step==="open"));
    expect(endLockingProcess).toHaveBeenCalledTimes(Number(step!=="diagnose"&&step!=="open"));
    expect(followUp).toHaveBeenCalledTimes(Number(step==="retry"||step==="rescan"));
  },
);

it.each(["zh","en"] as const)("identifies the file and process on each lock action in %s",async lang=>{
  setLang(lang);
  const first={...item,path:root+"\\File A"};
  const second={...item,path:root+"\\File  A"};
  const targets=[first,second];
  const workers=[procs[0]!,{...procs[0]!,pid:789}];
  diagnoseLockedPath.mockResolvedValue(workers);
  requestConfirmEx.mockResolvedValue({ok:false,checked:false});
  const retry=vi.fn();
  render(<CleanupResultDetails items={targets} lockRoot={root} onRetry={retry}/>);
  const names=(label:string)=>{
    const captured:string[]=[];
    const buttons=screen.getAllByRole("button",{name:name=>{
      if(!name.startsWith(label))return false;
      captured.push(name);
      return true;
    }});
    expect.soft(new Set(captured).size).toBe(buttons.length);
    return {buttons,captured};
  };
  const location=names(t().openLocation);
  expect(location.buttons).toHaveLength(2);
  const read=names(t().lockDiagnose);
  expect(read.buttons).toHaveLength(2);
  for(const name of read.captured)expect.soft(name).toContain(first.path);
  for(const b of read.buttons)fireEvent.click(b);
  await waitFor(()=>expect(screen.getAllByText(workers[0]!.path!)).toHaveLength(4));
  const stop=names(t().lockEndRetry);
  expect(stop.buttons).toHaveLength(4);
  for(const [index,label] of stop.captured.entries()){
    expect.soft(label).toContain(first.path);
    expect.soft(label).toContain(workers[index%2]!.name);
    expect.soft(label).toContain(String(workers[index%2]!.pid));
  }
  fireEvent.click(stop.buttons[3]!);
  await waitFor(()=>expect(requestConfirmEx).toHaveBeenCalledOnce());
  expect(requestConfirmEx.mock.calls[0]![0].message).toContain("789");
  expect(diagnoseLockedPath).toHaveBeenNthCalledWith(1,first.path);
  expect(diagnoseLockedPath).toHaveBeenNthCalledWith(2,second.path);
  expect(endLockingProcess).not.toHaveBeenCalled();
  expect(retry).not.toHaveBeenCalled();
});

it.each(["before","after"] as const)("retires path diagnostics when the report changes %s failure",async mode=>{
  const old={...item,path:root+"\\File  A"};
  const view=render(<CleanupResultDetails items={[old]}/>);
  let fail!:()=>void;
  openPath.mockImplementationOnce(()=>new Promise((_,reject)=>{fail=()=>reject(new Error("open_path:not_found"));}));
  fireEvent.click(screen.getByRole("button",{name:t().openLocation+": "+root+"\\File A"}));
  if(mode==="after"){
    await act(async()=>fail());
    const alert=screen.getByRole("alert");
    expect.soft(getComputedStyle(alert).whiteSpace).toMatch(/pre-wrap|break-spaces/);
    expect(alert.textContent).toContain(old.path);
  }
  view.rerender(<CleanupResultDetails items={[item]}/>);
  if(mode==="before")await act(async()=>fail());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(openPath).toHaveBeenCalledExactlyOnceWith(old.path);
});

it.each(["zh","en"] as const)("identifies both process scope refusals without claiming an install directory in %s",async lang=>{
  setLang(lang);
  const {formatError}=await import("../lib/format");
  for(const message of ["process image is outside the install directory","process image is not a program under the install directory"]){
    const rendered=formatError(new Error(message));
    expect.soft(rendered).toBe(t().lockOutsideRoot);
    expect.soft(rendered).not.toMatch(/install directory|安装目录/);
  }
});

it("serializes diagnostics for a file through a confirmed stop and discards an obsolete follow-up",async()=>{
  let finish!:()=>void;
  const onRetry=vi.fn();
  const view=render(<CleanupResultDetails items={[item]} lockRoot={root} onRetry={onRetry}/>);
  let release!:()=>void;
  diagnoseLockedPath.mockImplementationOnce(()=>new Promise(resolve=>{release=()=>resolve(procs);}));
  const read=screen.getByRole("button",{name:t().lockDiagnose});
  fireEvent.click(read);
  fireEvent.click(read);
  expect.soft(diagnoseLockedPath).toHaveBeenCalledOnce();
  await act(async()=>release());
  endLockingProcess.mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve(undefined);}));
  fireEvent.click(await screen.findByRole("button",{name:t().lockEndRetry}));
  await waitFor(()=>expect(endLockingProcess).toHaveBeenCalledOnce());
  fireEvent.click(read);
  await act(async()=>{});
  expect.soft(diagnoseLockedPath).toHaveBeenCalledOnce();
  expect.soft(screen.getByRole("button",{name:t().lockEndRetry})).toHaveProperty("disabled",true);
  const updated={...item,path:root+"\\New"};
  view.rerender(<CleanupResultDetails items={[updated]} lockRoot={root} onRetry={onRetry}/>);
  await act(async()=>finish());
  expect(onRetry).not.toHaveBeenCalled();
  expect(endLockingProcess).toHaveBeenCalledExactlyOnceWith(123,procs[0]!.path,item.path,"original");
});

it("expires a pending process confirmation with the report that created it",async()=>{
  let approve!:()=>void;
  requestConfirmEx.mockImplementationOnce(()=>new Promise(resolve=>{approve=()=>resolve({ok:true,checked:false});}));
  const onRescan=vi.fn();
  const view=render(<CleanupResultDetails items={[item]} lockRoot={root} onRescan={onRescan}/>);
  fireEvent.click(screen.getByRole("button",{name:t().lockDiagnose}));
  fireEvent.click(await screen.findByRole("button",{name:t().lockEndRescan}));
  await waitFor(()=>expect(approve).toBeTypeOf("function"));
  view.unmount();
  await act(async()=>approve());
  expect(endLockingProcess).not.toHaveBeenCalled();
  expect(onRescan).not.toHaveBeenCalled();
});

it("offers end-and-retry only for images under the install root", async () => {
  const onRetry = vi.fn();
  const view = render(
    <CleanupResultDetails items={[item]} lockRoot={root} onRetry={onRetry} />,
  );
  fireEvent.click(screen.getByRole("button", { name: t().lockDiagnose }));
  await screen.findByText("C:\\Apps\\Demo\\demo.exe");
  expect(view.container.textContent).toContain("Demo (123)");
  expect(view.container.textContent).toContain("Other (456)");
  const buttons = screen.getAllByRole("button", { name: t().lockEndRetry });
  expect(buttons).toHaveLength(1);

  fireEvent.click(buttons[0]!);
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledTimes(1));
  await waitFor(() =>
    expect(endLockingProcess).toHaveBeenCalledWith(
      123,
      "C:\\Apps\\Demo\\demo.exe",
      item.path, "original",
    ),
  );
  await waitFor(() => expect(onRetry).toHaveBeenCalledWith([item.path]));
});


for (const lang of ["zh", "en"] as const) {
  it.each(["retry", "rescan"])("describes the actual %s action before ending a process in " + lang, async action => {
    setLang(lang);
    const retry = vi.fn(), scan = vi.fn();
    requestConfirmEx.mockResolvedValueOnce({ ok:false, checked:false });
    render(<CleanupResultDetails items={[item]} lockRoot={root}
      onRetry={action === "retry" ? retry : undefined} onRescan={scan}/>);
    fireEvent.click(screen.getByRole("button", {name:t().lockDiagnose}));
    fireEvent.click(await screen.findByRole("button", {name:action === "retry" ? t().lockEndRetry : t().lockEndRescan}));
    await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledOnce());
    const message = requestConfirmEx.mock.calls[0]![0].message;
    expect(message).toMatch(/Demo.*123/);
    expect(message).toMatch(/未保存|unsaved/i);
    expect(message).toMatch(action === "rescan" ? /重新扫描|rescan/i : /重试清理|retry cleanup/i);
    if (action === "rescan") expect(message).not.toMatch(/重试|retry/i);
    expect(endLockingProcess).not.toHaveBeenCalled();
    expect(scan).not.toHaveBeenCalled();
    expect(retry).not.toHaveBeenCalled();
  });
}

it("falls back to a rescan when no direct retry handler is available", async () => {
  const onRescan = vi.fn();
  render(
    <CleanupResultDetails items={[item]} lockRoot={root} onRescan={onRescan} />,
  );
  fireEvent.click(screen.getByRole("button", { name: t().lockDiagnose }));
  await screen.findByText("C:\\Apps\\Demo\\demo.exe");
  fireEvent.click(screen.getByRole("button", { name: t().lockEndRescan }));
  await waitFor(() =>
    expect(endLockingProcess).toHaveBeenCalledWith(123, "C:\\Apps\\Demo\\demo.exe", item.path, "original"),
  );
  await waitFor(() => expect(onRescan).toHaveBeenCalledTimes(1));
});

it("authorizes the reported directory when no install root is passed", async () => {
  const dirItem = { ...item, path: "C:\\Apps\\Demo" };
  const onRetry = vi.fn();
  render(<CleanupResultDetails items={[dirItem]} onRetry={onRetry} />);
  fireEvent.click(screen.getByRole("button", { name: t().lockDiagnose }));
  await screen.findByText("C:\\Apps\\Demo\\demo.exe");
  // The failed item is a dir and the cleanup was app-less, so the backend
  // authorized that dir itself. The button must actually reach the IPC.
  const buttons = screen.getAllByRole("button", { name: t().lockEndRetry });
  expect(buttons).toHaveLength(1);
  fireEvent.click(buttons[0]!);
  await waitFor(() =>
    expect(endLockingProcess).toHaveBeenCalledWith(123, "C:\\Apps\\Demo\\demo.exe", dirItem.path, "original"),
  );
  await waitFor(() => expect(onRetry).toHaveBeenCalledWith([dirItem.path]));
});

it("uses the failed file's parent directory for app-less cleanups", async () => {
  const fileItem = {
    path: "C:\\Orphans\\Demo\\locked.dll",
    kind: "file",
    status: "failed",
    message: "os error 32",
  };
  diagnoseLockedPath.mockResolvedValueOnce([
    { pid: 789, name: "Demo", confirmation: "orphan", path: "C:\\Orphans\\Demo\\demo.exe" },
  ]);
  const onRetry = vi.fn();
  render(<CleanupResultDetails items={[fileItem]} onRetry={onRetry} />);
  fireEvent.click(screen.getByRole("button", { name: t().lockDiagnose }));
  await screen.findByText("C:\\Orphans\\Demo\\demo.exe");
  fireEvent.click(screen.getByRole("button", { name: t().lockEndRetry }));
  await waitFor(() =>
    expect(endLockingProcess).toHaveBeenCalledWith(
      789,
      "C:\\Orphans\\Demo\\demo.exe",
      fileItem.path, "orphan",
    ),
  );
  await waitFor(() => expect(onRetry).toHaveBeenCalledWith([fileItem.path]));
});

it("surfaces a server refusal without retrying", async () => {
  endLockingProcess.mockRejectedValueOnce(new Error("process image changed"));
  const onRetry = vi.fn();
  const view = render(
    <CleanupResultDetails items={[item]} lockRoot={root} onRetry={onRetry} />,
  );
  fireEvent.click(screen.getByRole("button", { name: t().lockDiagnose }));
  await screen.findByText("C:\\Apps\\Demo\\demo.exe");
  fireEvent.click(screen.getByRole("button", { name: t().lockEndRetry }));
  await waitFor(() => expect(view.container.textContent).toContain(t().lockImageChanged));
  expect(onRetry).not.toHaveBeenCalled();
});

it.each(["zh", "en"] as const)("distinguishes a read-only file and access failure from a proven lock in %s", lang => {
  setLang(lang);
  const L = t();
  render(<CleanupResultDetails allowElevatedRestart={false} items={[
    { ...item, kind:"file", message:"access denied with read-only attribute" },
    { ...item, kind:"file", message:"Access is denied. (os error 5)" },
  ]}/>);
  expect(screen.getByText(L.reportReadOnly)).toBeTruthy();
  expect(screen.getByText(L.reportPermissionDenied)).toBeTruthy();
  expect(screen.queryByText(L.lockDiagnose)).toBeNull();
  expect(endLockingProcess).not.toHaveBeenCalled();
});

it("never stops a repeated helper, browser or shared service without a confirmed lock and explicit consent", async () => {
  diagnoseLockedPath.mockResolvedValue([
    ...procs, {pid: 500, name:"Browser",path:"C:\\Browser\\browser.exe"},
    {pid: 501, name:"Host",path:"C:\\Windows\\System32\\svchost.exe"},
  ]);
  const retry = vi.fn();
  const view = render(<CleanupResultDetails items={[{...item, message:"unknown"}]} lockRoot={root} onRetry={retry}/>);
  fireEvent.click(screen.getByRole("button", { name: t().lockDiagnose }));
  await screen.findByText("C:\\Apps\\Demo\\demo.exe");
  expect(screen.queryByText(t().lockEndRetry)).toBeNull();
  view.rerender(<CleanupResultDetails items={[item]} lockRoot={root} onRetry={retry}/>);
  fireEvent.click(screen.getByRole("button", { name: t().lockDiagnose }));
  await screen.findByText("C:\\Browser\\browser.exe");
  requestConfirmEx.mockResolvedValueOnce({ok:false});
  fireEvent.click(screen.getByRole("button", {name:t().lockEndRetry}));
  await waitFor(()=>expect(requestConfirmEx).toHaveBeenCalledTimes(1));
  expect(endLockingProcess).not.toHaveBeenCalled();
  expect(retry).not.toHaveBeenCalled();
});

it("keeps an unverified holder visible without offering to end it",async()=>{
  const onRetry=vi.fn();
  diagnoseLockedPath.mockResolvedValueOnce([{pid:123,name:"Demo",path:procs[0]!.path}]);
  render(<CleanupResultDetails items={[item]} lockRoot={root} onRetry={onRetry}/>);
  fireEvent.click(screen.getByRole("button",{name:t().lockDiagnose}));
  await screen.findByText(procs[0]!.path!);
  expect(screen.queryByRole("button",{name:t().lockEndRetry})).toBeNull();
  expect(endLockingProcess).not.toHaveBeenCalled();
});
