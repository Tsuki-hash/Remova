// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { WindowInspector } from "../components/WindowInspector";
import { api } from "../lib/api";
import { appKey } from "../lib/appKey";
import { t } from "../i18n";
import type { WindowTarget } from "../types";

vi.mock("../lib/api",()=>({api:{
  beginAssociationScan:vi.fn(async()=>1),cancelAssociationScan:vi.fn(async()=>true),
  associationScanProgress:vi.fn(async()=>null),beginWindowInspection:vi.fn(),closeWindowInspection:vi.fn(async()=>{}),
  openPath:vi.fn(async()=>{}), listWindows:vi.fn(),inspectWindow:vi.fn(),windowIcon:vi.fn(async()=>null),windowReferences:vi.fn(),pickWindow:vi.fn(),
}}));
const app={source:"HKCU",name:"Editor",registry_key:"Editor-1",version:"4.2",publisher:"Test",
  install_location:"C:\\Editor",uninstall_string:"private-command",quiet_uninstall_string:"",
  display_icon:"",estimated_size_kb:0,install_date:""};
const row={id:"a",label:"editor.exe",denied:false,title:null};
const selected:WindowTarget={
  candidate_id:row.id,image_path:"C:\\Editor\\editor.exe",app_key:appKey(app),state:"matched",unresolved:false,hidden_conflict:false,
  coverage:{status:"complete",roots_scanned:4,failed_roots:[]},
  installs:[{source:"HKCU",name:app.name,registration:app.registry_key,location:app.install_location,version:"4.2",publisher:"Test",relation:"matches"}],
};
const back=vi.fn();
const select=vi.fn();
const open=()=>render(<WindowInspector onManage={vi.fn()} apps={[app]} onBack={back} onSelect={select}/>);
beforeEach(()=>{
  vi.clearAllMocks();
  vi.mocked(api.beginWindowInspection).mockResolvedValue("session");
  vi.mocked(api.listWindows).mockResolvedValue({items:[row,{...row,id:"b",label:"chrome.exe"}],omitted:0});
  vi.mocked(api.inspectWindow).mockResolvedValue(selected);
});
afterEach(cleanup);
it("arrows only browse, selection focuses the heading and rechecks before opening details",async()=>{
  open();
  const first=await screen.findByRole("button",{name:row.label});
  first.focus();
  fireEvent.keyDown(first,{key:"ArrowDown"});
  expect(document.activeElement?.textContent).toContain("chrome.exe");
  expect(api.inspectWindow).not.toHaveBeenCalled();
  fireEvent.click(first);
  await screen.findByText("✓ " + t().winMatched);
  expect(document.activeElement?.tagName).toBe("H1");
  fireEvent.keyDown(document,{key:"Tab"});
  expect(document.activeElement?.closest("article")).toBeTruthy();
  expect(document.body.textContent).not.toContain(app.uninstall_string);
  fireEvent.click(screen.getByText(t().folderInspectShowApp));
  await waitFor(()=>expect(select).toHaveBeenCalledWith(app,false));
  expect(api.inspectWindow).toHaveBeenLastCalledWith("session","a",1,true);
});
it("rejects switched targets and never shows raw failures",async()=>{
  open();fireEvent.click(await screen.findByText(row.label));
  const btn=await screen.findByText(t().winReview);
  vi.mocked(api.inspectWindow).mockRejectedValueOnce("private-path");
  fireEvent.click(btn);
  await screen.findByText(t().winError);
  expect(select).not.toHaveBeenCalled();
  expect(screen.queryByText(t().winReview)).toBeNull();
  expect(document.body.textContent).not.toContain("private-path");
});
it("does not resurrect a slow first selection after identifying a host",async()=>{
  let finish!:(r:WindowTarget)=>void;
  vi.mocked(api.inspectWindow).mockReturnValueOnce(new Promise(r=>{finish=r;}))
    .mockResolvedValueOnce({...selected,state:"host_only",app_key:null,candidate_id:"b",image_path:"C:\\chrome.exe"});
  open();fireEvent.click(await screen.findByText(row.label));
  await waitFor(()=>expect(api.inspectWindow).toHaveBeenCalled());
  fireEvent.click(screen.getByRole("button",{name:"chrome.exe"}));
  await screen.findByRole("heading",{name:t().winHost});
  await act(async()=>finish(selected));
  expect(screen.queryByText(t().winReview)).toBeNull();
  expect(screen.queryByText(t().winBrowser)).toBeTruthy();
  fireEvent.keyDown(document,{key:"Escape"});
  expect(back).not.toHaveBeenCalled();
  fireEvent.keyDown(document,{key:"Escape"});
  expect(back).toHaveBeenCalledOnce();
});
it("unregistered targets expose only read-only references",async()=>{
  vi.mocked(api.inspectWindow).mockResolvedValueOnce({...selected,state:"unregistered",app_key:null,installs:[]});
  vi.mocked(api.windowReferences).mockResolvedValue({references:[],incomplete:["shortcut"],omitted:0});
  open();fireEvent.click(await screen.findByText(row.label));
  fireEvent.click(await screen.findByText(t().winCheckRef));
  await screen.findByText(t().winRefIncomplete,{exact:false});
  expect(screen.queryByText(t().folderInspectShowApp)).toBeNull();
});
it("revokes even an opening request that has not returned yet",async()=>{
  let finish!:(r:string)=>void;
  vi.mocked(api.beginWindowInspection).mockReturnValueOnce(new Promise(r=>{finish=r;}));
  open().unmount();
  expect(api.closeWindowInspection).toHaveBeenCalledWith(expect.any(String),null);
  await act(async()=>finish("late"));
  expect(api.closeWindowInspection).toHaveBeenLastCalledWith(expect.any(String),"late");
  expect(api.listWindows).not.toHaveBeenCalled();
});

it("opens only an edited feedback draft and sends no window evidence by default",async()=>{
  open();
  fireEvent.click(await screen.findByText(row.label));
  fireEvent.click(await screen.findByText(t().wfAction));
  const preview = screen.getByRole<HTMLTextAreaElement>("textbox", {name:t().wfPreview});
  expect(preview.value).toContain("matched");
  for (const text of [row.label,app.name,app.uninstall_string,app.install_location,app.registry_key])
    expect(preview.value).not.toContain(text);
  expect(api.openPath).not.toHaveBeenCalled();
  fireEvent.change(preview,{target:{value:"Edited sample"}});
  fireEvent.click(screen.getByText(t().wfOpen));
  const url=new URL(vi.mocked(api.openPath).mock.calls[0]![0]);
  expect(url.origin+url.pathname).toBe("https://github.com/Tsuki-hash/Remova/issues/new");
  expect(url.searchParams.get("body")).toBe("Edited sample");
});

it("keeps a shared updater ambiguous even when another window has the same title", async () => {
  const title = "Sample release available";
  const choices = ["owner-a", "shared", "owner-b"].map(id => ({ ...row, id, title, label: "Update.exe" }));
  vi.mocked(api.listWindows).mockResolvedValueOnce({ items: choices, omitted: 0 });
  vi.mocked(api.inspectWindow).mockResolvedValueOnce({
    ...selected, candidate_id: "shared", app_key: null, state: "ambiguous",
    image_path: "C:\\Shared\\Update.exe",
    installs: ["Editor", "Converter"].map(name => ({
      ...selected.installs[0]!, name, registration: name, relation: "conflict", location: "C:\\Shared",
    })),
  });
  vi.mocked(api.windowReferences).mockResolvedValueOnce({
    references: [], incomplete: [], omitted: 0,
  });
  open();
  const entries = await screen.findAllByText(title);
  expect(entries).toHaveLength(3);
  fireEvent.click(entries[1]!);
  await screen.findByRole("heading", {name: t().winAmbiguous});
  expect(api.inspectWindow).toHaveBeenCalledWith("session", "shared", 1, false);
  expect(screen.getByText("Editor 4.2")).toBeTruthy();
  expect(screen.getByText("Converter 4.2")).toBeTruthy();
  fireEvent.click(screen.getByText(t().winCheckRef));
  await waitFor(() => expect(api.windowReferences).toHaveBeenCalledWith("session", "shared", 1));
  for (const action of [t().winReview, t().wsReview, t().folderInspectShowApp]) {
    expect(screen.queryByText(action)).toBeNull();
  }
  expect(select).not.toHaveBeenCalled();
});

it("skips consecutive closed windows and leaves a reachable list heading",async()=>{
  const rows = ["A","B","C","D"].map(id=>({...row,id,label:id+".exe"}));
  vi.mocked(api.listWindows).mockResolvedValue({items:rows,omitted:0});
  vi.mocked(api.inspectWindow).mockRejectedValue("window:gone");
  open();
  const first=await screen.findByRole("button",{name:"A.exe"});
  const last=screen.getByRole("button",{name:"D.exe"});
  for(const label of ["B.exe","C.exe"]){
    const button=screen.getByRole<HTMLButtonElement>("button",{name:label});
    fireEvent.click(button);
    await waitFor(()=>expect(button.disabled).toBe(true));
  }
  first.focus();
  fireEvent.keyDown(first,{key:"ArrowDown"});
  expect(document.activeElement).toBe(last);
  fireEvent.keyDown(last,{key:"ArrowUp"});
  expect(document.activeElement).toBe(first);
  fireEvent.click(first);
  await waitFor(()=>expect(document.activeElement).toBe(last));
  fireEvent.click(last);
  await waitFor(()=>expect(document.activeElement?.tagName).toBe("H2"));
  expect(select).not.toHaveBeenCalled();
});

it("moves focus to the next candidate if the window closes during review", async () => {
  vi.mocked(api.inspectWindow)
    .mockResolvedValueOnce(selected)
    .mockResolvedValueOnce(selected)
    .mockRejectedValueOnce("window:gone");
  open();
  fireEvent.click(await screen.findByText(row.label));
  fireEvent.click(await screen.findByText(t().winReview));
  await waitFor(() => expect(api.inspectWindow).toHaveBeenCalledTimes(3));
  expect(select).toHaveBeenCalledWith(app, true, expect.any(Function));
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "chrome.exe" })));
  expect(screen.queryByText(t().winReview)).toBeNull();
});

it("reuses empty icons and retries only failed requests until refresh",async()=>{
  const icons=vi.mocked(api.windowIcon);
  icons.mockRejectedValueOnce("unavailable");
  open();
  await waitFor(()=>expect(icons).toHaveBeenCalledTimes(2));
  const picker=screen.getByText(t().winPick);
  Object.assign(picker,{setPointerCapture:vi.fn()});
  for(const id of ["first","second"]){
    vi.mocked(api.pickWindow).mockResolvedValueOnce({...row,id,label:id+".exe"});
    vi.mocked(api.inspectWindow).mockResolvedValueOnce({...selected,candidate_id:id});
    const event=new Event("pointerdown",{bubbles:true});
    Object.assign(event,{pointerType:"mouse",button:0,pointerId:1,isPrimary:true});
    fireEvent(picker,event);
    await waitFor(()=>expect(icons).toHaveBeenCalledWith("session",id));
  }
  const ids=()=>icons.mock.calls.map(([,id])=>id);
  expect(ids().filter(id=>id==="a")).toHaveLength(2);
  expect(ids().filter(id=>id==="b")).toHaveLength(1);
  expect(ids().filter(id=>id==="first")).toHaveLength(1);
  fireEvent.click(screen.getByText(t().refreshEvidence,{exact:false}));
  await waitFor(()=>expect(ids().filter(id=>id==="b")).toHaveLength(2));
});

it("reconciles committed picks after blur even if the old response arrives last",async()=>{
  const prior=Array.from({length:257},(_,i)=>({...row,id:String(i),label:"row-"+i}));
  const latest=[{...row,id:"new",label:"new.exe"},...prior.slice(0,256)];
  vi.mocked(api.listWindows).mockResolvedValueOnce({items:prior,omitted:3}).mockResolvedValueOnce({items:latest,omitted:0});
  let finish!:()=>void;
  vi.mocked(api.pickWindow).mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve(row);}));
  open();
  await screen.findByText("row-256");
  const picker=screen.getByText(t().winPick);
  Object.assign(picker,{setPointerCapture:vi.fn()});
  const event=new Event("pointerdown",{bubbles:true});
  Object.assign(event,{pointerType:"mouse",button:0,pointerId:1,isPrimary:true});
  fireEvent(picker,event);
  await waitFor(()=>expect(api.pickWindow).toHaveBeenCalledOnce());
  fireEvent.blur(window);
  await screen.findByText("new.exe");
  await act(async()=>finish());
  expect(api.listWindows).toHaveBeenLastCalledWith("session",1,true);
  expect(screen.queryByText("row-256")).toBeNull();
  expect(api.inspectWindow).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText("row-255"));
  await waitFor(()=>expect(api.inspectWindow).toHaveBeenCalledWith("session","255",1,false));
});
it("does not queue another icon for a permanently gone candidate",async()=>{
  const icons=vi.mocked(api.windowIcon);
  icons.mockRejectedValueOnce("window:gone");
  open();
  await waitFor(()=>expect(icons).toHaveBeenCalledTimes(2));
  const picker=screen.getByText(t().winPick);
  Object.assign(picker,{setPointerCapture:vi.fn()});
  vi.mocked(api.pickWindow).mockResolvedValueOnce({...row,id:"picked"});
  vi.mocked(api.inspectWindow).mockResolvedValueOnce({...selected,candidate_id:"picked"});
  const event=new Event("pointerdown",{bubbles:true});
  Object.assign(event,{pointerType:"mouse",button:0,pointerId:1,isPrimary:true});
  fireEvent(picker,event);
  await waitFor(()=>expect(icons).toHaveBeenCalledWith("session","picked"));
  expect(icons.mock.calls.filter(([,id])=>id==="a")).toHaveLength(1);
});
it("retires an expired icon queue across picks until opening another session", async () => {
  const icons = vi.mocked(api.windowIcon);
  icons.mockRejectedValueOnce("window:expired");
  open();
  await waitFor(() => expect(icons).toHaveBeenCalledTimes(2));
  const picker = screen.getByText(t().winPick);
  Object.assign(picker, { setPointerCapture: vi.fn() });
  vi.mocked(api.pickWindow).mockResolvedValueOnce({ ...row, id: "picked" });
  vi.mocked(api.inspectWindow).mockResolvedValueOnce({ ...selected, candidate_id: "picked" });
  const event = new Event("pointerdown", { bubbles: true });
  Object.assign(event, { pointerType: "mouse", button: 0, pointerId: 1, isPrimary: true });
  fireEvent(picker, event);
  await screen.findByText("✓ " + t().winMatched);
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 100)); });
  expect(icons).toHaveBeenCalledTimes(2);
  vi.mocked(api.beginWindowInspection).mockResolvedValueOnce("new");
  fireEvent.click(screen.getByText("↻ " + t().refreshEvidence));
  await waitFor(() => expect(icons).toHaveBeenCalledWith("new", "a"));
});

it("retains successful, empty and pending icons across a cancelled pick",async()=>{
  const stable=Array.from({length:4},(_,i)=>({...row,id:String(i),label:"stable-"+i}));
  let resolveList!:(value:{items:typeof stable;omitted:number})=>void;
  const list=vi.mocked(api.listWindows);
  list.mockResolvedValueOnce({items:stable,omitted:0}).mockImplementationOnce(()=>new Promise(resolve=>{resolveList=resolve;}));
  const icons=vi.mocked(api.windowIcon);
  icons.mockClear();
  let resolveIcon!:(v:string)=>void;
  icons.mockResolvedValueOnce("data:image/png;base64,AA").mockResolvedValueOnce(null)
    .mockImplementationOnce(()=>new Promise(resolve=>{resolveIcon=resolve;})).mockRejectedValueOnce("window:denied");
  vi.mocked(api.pickWindow).mockImplementationOnce(()=>new Promise(()=>{}));
  open();
  await screen.findByText("stable-3");
  await waitFor(()=>expect(icons).toHaveBeenCalledTimes(4));
  const picker=screen.getByText(t().winPick);
  Object.assign(picker,{setPointerCapture:vi.fn()});
  const event=new Event("pointerdown",{bubbles:true});
  Object.assign(event,{pointerType:"mouse",button:0,pointerId:1,isPrimary:true});
  fireEvent(picker,event);
  await waitFor(()=>expect(api.pickWindow).toHaveBeenCalled());
  fireEvent.blur(window);
  await waitFor(()=>expect(resolveList).toBeDefined());
  await act(async()=>resolveIcon("data:image/png;base64,AQ"));
  await act(async()=>resolveList({items:[...stable,{...row,id:"extra"}],omitted:0}));
  await waitFor(()=>expect(icons).toHaveBeenCalledWith("session","extra"));
  expect(icons).toHaveBeenCalledTimes(5);
});

it("localizes feedback failure when the originating window is gone",async()=>{
  const {setLang}=await import("../i18n");
  const {WindowFeedback}=await import("../components/WindowFeedback");
  const {getToasts,toast}=await import("../lib/toast");
  let fail!:()=>void;
  vi.mocked(api.openPath).mockImplementationOnce(()=>new Promise((_,reject)=>{fail=()=>reject(new Error("offline"));}));
  setLang("zh");
  try {
    const view=render(<WindowFeedback state="matched"/>);
    fireEvent.click(screen.getByText(t().wfOpen));
    view.unmount();
    setLang("en");await act(async()=>fail());
    expect(getToasts().at(-1)?.message).toBe(t().wfFailed);
    expect(api.openPath).toHaveBeenCalledOnce();
  }finally{setLang("zh");toast.clear();}
});
