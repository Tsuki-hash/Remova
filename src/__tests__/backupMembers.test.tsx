// @vitest-environment jsdom
import {act,cleanup,fireEvent,render,screen,waitFor} from "@testing-library/react";
import {it,expect,vi,afterEach} from "vitest";
import {validMemberQuery} from "../components/BackupMembers";
import {RestorePanel} from "../components/RestorePanel";
import {ConfirmHost} from "../components/ui/ConfirmHost";
import {api} from "../lib/api";
import {getConfirm,settleConfirm} from "../lib/confirm";
import {t,setLang} from "../i18n";

const data={name:"1900000000_Editor",files:1,registry:1,path_entries:1,existing:1,unavailable:0,entries:[],member_version:"preview-v1"};
const session={name:data.name,created_at:"1900000000",expires_at_unix:4102444800,sealed:true,size_kb:10};
const props={sessions:[session],pick:data.name,preview:data,busy:false,msgs:[],onRun:vi.fn(),onClose:vi.fn(),onDelete:vi.fn(),setPick:vi.fn()};
afterEach(()=>{cleanup();settleConfirm(false);vi.restoreAllMocks();setLang("zh");});

it.each(["zh","en"] as const)("uses the first preview for every page and never dispatches a full restore in %s",async lang=>{
  setLang(lang);
  const L=t();
  const list=vi.spyOn(api,"listBackupMembers").mockResolvedValueOnce({items:[{id:"root",relative:"folder",directory:true,bytes:null}],next:null})
    .mockResolvedValueOnce({items:[{id:"first",relative:"folder/a.txt",directory:false,bytes:1}],next:"later"})
    .mockResolvedValueOnce({items:[{id:"last",relative:"folder/x.txt",directory:false,bytes:11}],next:null});
  const retrieve=vi.spyOn(api,"retrieveBackupFile").mockResolvedValue({folder:"D:\\Private",items:[{name:"x.txt",state:"saved"}]});
  const refresh=vi.fn();
  render(<><RestorePanel {...props} onRetryPreview={refresh}/><ConfirmHost/></>);
  expect(list).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText(L.memberBrowse));
  fireEvent.click(await screen.findByText("folder"));
  fireEvent.click(await screen.findByText(L.memberNext));
  fireEvent.click(await screen.findByText(L.memberGet));
  expect(getConfirm()?.message).toContain("folder/x.txt");
  expect(retrieve).not.toHaveBeenCalled();
  await act(async()=>settleConfirm(true));
  expect(retrieve).toHaveBeenCalledExactlyOnceWith("preview-v1","last",expect.any(String));
  expect(list.mock.calls.map(args=>args.slice(0,3))).toEqual([["preview-v1",undefined,undefined],["preview-v1","root",undefined],["preview-v1","root","later"]]);
  expect(props.onRun).not.toHaveBeenCalled();
  expect(props.onDelete).not.toHaveBeenCalled();
  expect(await screen.findByText(L.copySaved)).toBeTruthy();
  expect(screen.getByText(L.restoreRun)).toBeTruthy();
});

it("shows preservation ahead of an administrator restart when retention has ended",()=>{
  render(<RestorePanel {...props} sessions={[{...session,expires_at_unix:1,status:"requires_admin"}]}/>);
  expect(screen.queryByText(t().restoreSessionRequiresAdmin)).toBeNull();
  expect(screen.getByText(t().memberExpired)).toBeTruthy();
  expect(screen.queryByText(t().memberBrowse)).toBeNull();
});

it("drops a late member page when the session version changes",async()=>{
  let resolve!:()=>void;
  const list=vi.spyOn(api,"listBackupMembers").mockImplementation(()=>new Promise(done=>{resolve=()=>done({items:[{id:"x",relative:"stale.txt",directory:false,bytes:1}],next:null});}));
  const view=render(<RestorePanel {...props}/>);
  fireEvent.click(screen.getByText(t().memberBrowse));
  await waitFor(()=>expect(list).toHaveBeenCalledOnce());
  view.rerender(<RestorePanel {...props} preview={{...data,member_version:"new"}}/>);
  await act(async()=>resolve());
  expect(screen.queryByText("stale.txt")).toBeNull();
  expect(list.mock.calls[0]![3].aborted).toBe(true);
});

it("a missing save reply requires a new preview and never dispatches a second write",async()=>{
  const L=t();
  const list=vi.spyOn(api,"listBackupMembers").mockResolvedValue({items:[
    {id:"one",relative:"one.txt",directory:false,bytes:6}
  ],next:null});
  const retrieve=vi.spyOn(api,"retrieveBackupFile").mockRejectedValue(new Error("reply lost"));
  const refresh=vi.fn();
  const restore=vi.fn();
  render(<><RestorePanel {...props} onRun={restore} onRetryPreview={refresh}/><ConfirmHost/></>);
  fireEvent.click(screen.getByText(L.memberBrowse));
  fireEvent.click(await screen.findByText(L.memberGet));
  await act(async()=>settleConfirm(true));
  expect(await screen.findByText(L.copyUnknown)).toBeTruthy();
  expect(screen.queryByText(L.memberGet)).toBeNull();
  fireEvent.click(screen.getByText(L.memberFresh));
  expect(refresh).toHaveBeenCalledOnce();
  expect(list).toHaveBeenCalledOnce();
  expect(retrieve).toHaveBeenCalledOnce();
  expect(restore).not.toHaveBeenCalled();
});


const file={id:"one",relative:"folder/item.txt",directory:false,bytes:6};
it.each(["saved","unverified"] as const)("preserves %s across expiration and returns keyboard focus to its receipt",async state=>{
  const L=t();
  type Report=Awaited<ReturnType<typeof api.retrieveBackupFile>>;
  let finish!:(value:Report)=>void;
  const save=vi.spyOn(api,"retrieveBackupFile").mockImplementation(()=>new Promise(done=>{finish=done;}));
  vi.spyOn(api,"listBackupMembers").mockResolvedValue({items:[file],next:null});
  const panel=(expired:boolean)=><><RestorePanel {...props} sessions={[{...session,expires_at_unix:expired?1:4102444800}]}/><ConfirmHost/></>;
  const view=render(panel(false));
  fireEvent.click(screen.getByText(L.memberBrowse));
  const button=await screen.findByText(L.memberGet);
  button.focus();
  fireEvent.click(button);
  expect(getConfirm()?.message).toContain(session.name);
  await act(async()=>settleConfirm(true));
  expect(save).toHaveBeenCalledOnce();
  view.rerender(panel(true));
  await act(async()=>finish({items:[{name:"item.txt",state}],folder:"D:\\Output"}));
  const receipt=await screen.findByText(state==="saved"?L.copySaved:L.copyUnknown);
  expect(document.activeElement?.contains(receipt)).toBe(true);
  expect(screen.getByText(file.relative)).toBeTruthy();
  expect(screen.queryByText(L.memberBrowse)).toBeNull();
  expect(screen.getByText(L.copyOpen)).toBeTruthy();
  setLang("en");
  view.rerender(panel(true));
  expect(screen.getByText(state==="saved"?t().copySaved:t().copyUnknown)).toBeTruthy();
  expect(save).toHaveBeenCalledOnce();
  expect(props.onRun).not.toHaveBeenCalled();
});

it("cancelling confirmation restores focus to the same enabled member",async()=>{
  vi.spyOn(api,"listBackupMembers").mockResolvedValue({items:[file],next:null});
  const save=vi.spyOn(api,"retrieveBackupFile");
  render(<><RestorePanel {...props}/><ConfirmHost/></>);
  fireEvent.click(screen.getByText(t().memberBrowse));
  const row=await screen.findByText(t().memberGet);
  row.focus();
  fireEvent.click(row);
  await act(async()=>fireEvent.keyDown(document,{key:"Escape"}));
  await waitFor(()=>expect(document.activeElement).toBe(row));
  expect(save).not.toHaveBeenCalled();
});

it("keeps the parent page separate from page history inside the child",async()=>{
  setLang("en");
  const L=t();
  const list=vi.spyOn(api,"listBackupMembers").mockImplementation(async(_version,parent,cursor)=>{
    if(!parent)return cursor?{items:[{id:"dir",relative:"Directory",directory:true,bytes:null}],next:null}:{items:[file],next:"root-page-2"};
    return {items:[file],next:cursor?null:"child-page-2"};
  });
  render(<RestorePanel {...props}/>);
  fireEvent.click(screen.getByText(L.memberBrowse));
  fireEvent.click(await screen.findByText(L.memberNext));
  await screen.findByText("Directory");
  expect(screen.queryByText(L.memberBack)).toBeNull();
  expect(screen.getByText("Previous page")).toBeTruthy();
  fireEvent.click(screen.getByText("Directory"));
  fireEvent.click(await screen.findByText(L.memberNext));
  await screen.findByText("Previous page");
  fireEvent.click(screen.getByText(L.memberBack));
  expect(await screen.findByText("Directory")).toBeTruthy();
  expect(list.mock.calls.at(-1)?.slice(0,3)).toEqual(["preview-v1",undefined,"root-page-2"]);
  fireEvent.click(screen.getByText("Previous page"));
  expect(await screen.findByText(L.memberNext)).toBeTruthy();
});


it("withdraws the open confirmation at expiry, focuses the session and never saves",async()=>{
  vi.spyOn(api,"listBackupMembers").mockResolvedValue({items:[file],next:null});
  const save=vi.spyOn(api,"retrieveBackupFile");
  const panel=(expired:boolean)=><><RestorePanel {...props} sessions={[{...session,expires_at_unix:expired?1:4102444800}]}/><ConfirmHost/></>;
  const view=render(panel(false));
  fireEvent.click(screen.getByText(t().memberBrowse));
  const button=await screen.findByText(t().memberGet);
  button.focus();
  fireEvent.click(button);
  expect(getConfirm()).toBeTruthy();
  await act(async()=>view.rerender(panel(true)));
  expect(getConfirm()).toBeFalsy();
  expect(document.activeElement).toBe(screen.getByRole("radio"));
  expect(save).not.toHaveBeenCalled();
});

it("does not attach a receipt to a different backup with the same display label",async()=>{
  vi.spyOn(api,"listBackupMembers").mockResolvedValue({items:[file],next:null});
  const save=vi.spyOn(api,"retrieveBackupFile").mockResolvedValue({items:[{name:"item.txt",state:"saved"}],folder:"D:\\Private"});
  const view=render(<><RestorePanel {...props}/><ConfirmHost/></>);
  fireEvent.click(screen.getByText(t().memberBrowse));
  fireEvent.click(await screen.findByText(t().memberGet));
  await act(async()=>settleConfirm(true));
  await screen.findByText(t().copySaved);
  const name="1900000001_Editor";
  view.rerender(<><RestorePanel {...props} pick={name} sessions={[session,{...session,name}]} preview={{...data,name,member_version:"other"}}/><ConfirmHost/></>);
  expect(screen.queryByText(t().copySaved)).toBeNull();
  expect(save).toHaveBeenCalledOnce();
});


it.each(["zh","en"] as const)("keeps directory errors distinct from save receipts and respects moved focus in %s",async lang=>{
  setLang(lang);
  const L=t();
  const list=vi.spyOn(api,"listBackupMembers");
  const save=vi.spyOn(api,"retrieveBackupFile");
  for(const error of ["scan:busy","member:stale","scan:unknown",null]){
    let finish!:()=>void;
    list.mockImplementationOnce(()=>new Promise((resolve,reject)=>{
      finish=()=>error?reject(new Error(error)):resolve({items:[file],next:null});
    }));
    const view=render(<RestorePanel {...props}/>);
    const anchor=screen.getByText(L.memberBrowse);
    anchor.focus();
    fireEvent.click(anchor);
    const radio=screen.getByRole("radio");
    if(!error)radio.focus();
    await act(async()=>finish());
    expect(screen.queryByText(L.copyUnknown)).toBeNull();
    if(error){
      const receipt=screen.getByText(error==="scan:busy"?L.taskBusy:error==="member:stale"?L.memberStale:L.restoreLoadFailed);
      expect(document.activeElement?.contains(receipt)).toBe(true);
    }else{
      expect(document.activeElement).toBe(radio);
    }
    view.unmount();
  }
  expect(save).not.toHaveBeenCalled();
});

it.each(["before","during","after","lost"] as const)("refresh %s publication retires browsing without losing submitted receipts",async point=>{
  const L=t();
  vi.spyOn(api,"listBackupMembers").mockResolvedValue({items:[file],next:null});
  const stop=vi.spyOn(api,"cancelCopy").mockResolvedValue(false);
  let finish!:()=>void;
  const save=vi.spyOn(api,"retrieveBackupFile").mockImplementation(()=>new Promise((resolve,reject)=>{
    finish=()=>point==="lost"?reject(new Error("response lost")):resolve({folder:"D:\\Fixture",items:[{name:"item.txt",state:"saved"}]});
  }));
  const panel=(refreshing=false,version="a")=><><RestorePanel {...props} sessions={refreshing?[]:[session]}
    pick={refreshing?"":session.name} loading={refreshing} preview={refreshing?null:{...data,member_version:version}}/><ConfirmHost/></>;
  const view=render(panel());
  fireEvent.click(screen.getByText(L.memberBrowse));
  fireEvent.click(await screen.findByText(L.memberGet));
  if(point!=="before")await act(async()=>settleConfirm(true));
  if(point==="after")await act(async()=>finish());
  await act(async()=>view.rerender(panel(true)));
  await act(async()=>view.rerender(panel(false,"b")));
  if(point==="during"||point==="lost")await act(async()=>finish());
  expect(stop).not.toHaveBeenCalled();
  expect(save).toHaveBeenCalledTimes(point==="before"?0:1);
  if(point==="before"){
    expect(getConfirm()).toBeFalsy();
    expect(screen.getByText(L.memberBrowse)).toBeTruthy();
  }else{
    expect(screen.getByText(point==="lost"?L.copyUnknown:L.copySaved)).toBeTruthy();
    expect(screen.getByText(file.relative)).toBeTruthy();
    if(point!=="lost")expect(screen.getByText(L.copyOpen)).toBeTruthy();
    expect(screen.queryByText(L.memberGet)).toBeNull();
  }
});


it("a real backup-list refresh after a late vendor exit cannot discard a submitted copy",async()=>{
  const {useMoreRestore}=await import("../hooks/useMoreRestore");
  const {vendorChanged}=await import("../lib/pendingSources");
  const L=t();
  let finish!:()=>void;
  const save=vi.spyOn(api,"retrieveBackupFile").mockImplementation(()=>new Promise(resolve=>{
    finish=()=>resolve({folder:"D:\\Private",items:[{name:"item.txt",state:"saved"}]});
  }));
  const stop=vi.spyOn(api,"cancelCopy").mockResolvedValue(false);
  const list=vi.spyOn(api,"backupSessions").mockResolvedValue([session]);
  const preview=vi.spyOn(api,"previewRestore").mockResolvedValueOnce(data).mockResolvedValue({...data,member_version:"next"});
  vi.spyOn(api,"listBackupMembers").mockResolvedValue({items:[file],next:null});
  const close=vi.spyOn(api,"closeBackupMembers").mockResolvedValue(undefined);
  let open!:()=>Promise<void>;
  const onError=vi.fn();
  function LivePanel(){
    const restore=useMoreRestore(onError);
    open=async()=>{restore.setPreviewVisible(true);await restore.loadRestore(session.name);};
    return <RestorePanel {...props} pick={restore.restorePick} sessions={restore.sessions} loading={restore.restoreLoading}
      busy={restore.restoreBusy} preview={restore.restorePreview} previewLoading={restore.previewLoading}
      onRetryPreview={restore.retryPreview} onRun={restore.runRestore}/>;
  }
  render(<><LivePanel/><ConfirmHost/></>);
  await act(async()=>open());
  fireEvent.click(await screen.findByText(L.memberBrowse));
  fireEvent.click(await screen.findByText(L.memberGet));
  await act(async()=>settleConfirm(true));
  expect(save).toHaveBeenCalledOnce();
  await act(async()=>vendorChanged());
  await waitFor(()=>expect(preview).toHaveBeenCalledTimes(2));
  expect(close).toHaveBeenCalledWith(data.member_version);
  await act(async()=>finish());
  expect(await screen.findByText(L.copySaved)).toBeTruthy();
  await act(async()=>vendorChanged());
  expect(list).toHaveBeenCalledTimes(3);
  expect(screen.getByText(L.copySaved)).toBeTruthy();
  expect(screen.getByText(L.copyOpen)).toBeTruthy();
  expect(stop).not.toHaveBeenCalled();
  expect(save).toHaveBeenCalledOnce();
});

it("keeps distinct receipts for replacements and unavailable sessions without blocking a fresh preview",async()=>{
  const first={...data,review_version:"first"};
  const second={...data,review_version:"new",member_version:"second"};
  const other={...data,name:"1900000001_Editor",review_version:"other",member_version:"third"};
  const sessions=[session,{...session,name:other.name}];
  const pane=(preview:typeof data,available=true)=><><RestorePanel {...props}
    pick={available?preview.name:""} sessions={available?sessions:[]} preview={available?preview:null}/><ConfirmHost/></>;
  vi.spyOn(api,"listBackupMembers").mockResolvedValue({items:[file],next:null});
  const save=vi.spyOn(api,"retrieveBackupFile").mockResolvedValue({items:[{name:"item.txt",state:"unverified"}],folder:"D:\\Private"});
  const take=async()=>{
    fireEvent.click(screen.getByText(t().memberBrowse));
    fireEvent.click(await screen.findByText(t().memberGet));
    await act(async()=>settleConfirm(true));
  };
  const view=render(pane(first));
  await take();
  expect(screen.getByText(t().copyUnknown)).toBeTruthy();
  view.rerender(pane(second));
  expect(screen.queryByText(t().memberFresh)).toBeNull();
  expect(screen.getByText(t().copyUnknown)).toBeTruthy();
  await take();
  expect(screen.getAllByText(t().copyOpen)).toHaveLength(2);
  expect(screen.getAllByText(t().memberFresh)).toHaveLength(1);
  view.rerender(pane(other));
  await take();
  view.rerender(pane(other,false));
  expect(screen.getAllByText(t().copyUnknown)).toHaveLength(3);
  expect(screen.getAllByText(t().copyOpen)).toHaveLength(3);
  expect(screen.queryByText(t().memberFresh)).toBeNull();
  expect(save).toHaveBeenCalledTimes(3);
});

for(const lang of ["zh","en"] as const) {
  it.each(["cancel","expire","save"] as const)("keeps detached receipts from focusing an unrelated "+lang+" confirmation (%s)",async phase=>{
    setLang(lang);
    const pane=(version:string,expired=false)=><><RestorePanel {...props}
      sessions={[{...session,expires_at_unix:expired?1:4102444800}]}
      preview={{...data,review_version:version,member_version:version}}/><ConfirmHost/></>;
    vi.spyOn(api,"listBackupMembers").mockResolvedValue({items:[file],next:null});
    const copy=vi.spyOn(api,"retrieveBackupFile").mockResolvedValue({items:[{name:"item.txt",state:"saved"}],folder:"D:\\Private"});
    const view=render(pane("first"));
    fireEvent.click(screen.getByText(t().memberBrowse));
    fireEvent.click(await screen.findByText(t().memberGet));
    await act(async()=>settleConfirm(true));
    const old=screen.getByText(t().copySaved).closest('[role="status"]');
    view.rerender(pane("second"));
    fireEvent.click(screen.getByText(t().memberBrowse));
    const button=await screen.findByText(t().memberGet);
    button.focus();
    fireEvent.click(button);
    expect(getConfirm()).toBeTruthy();
    if(phase==="expire")await act(async()=>view.rerender(pane("second",true)));
    else await act(async()=>settleConfirm(phase==="save"));
    expect(getConfirm()).toBeFalsy();
    expect(document.activeElement).not.toBe(old);
    if(phase!=="save")expect(document.activeElement).toBe(phase==="expire"?screen.getByRole("radio"):button);
    else expect(document.activeElement).toBe(screen.getAllByText(t().copySaved)[0]?.closest('[role="status"]'));
    expect(copy).toHaveBeenCalledTimes(phase==="save"?2:1);
  });
}

it("waits for composition, ignores late results and restores the original directory page", async () => {
  const L=t();
  const root={id:"dir",relative:"data",directory:true,bytes:null};
  const file={id:"a",relative:"data/local.json",directory:false,bytes:1};
  const list=vi.spyOn(api,"listBackupMembers").mockResolvedValueOnce({items:[root],next:null})
    .mockResolvedValueOnce({items:[file],next:"last"}).mockResolvedValue({items:[file],next:null});
  let finish!:()=>void;
  const search=vi.spyOn(api,"searchBackupMembers").mockImplementationOnce(()=>new Promise(done=>{
    finish=()=>done({items:[{...file,relative:"stale.json"}],page:0,total:1});
  })).mockResolvedValueOnce({items:[{...file,relative:"另一个/中文.json"}],page:0,total:201})
    .mockResolvedValueOnce({items:[{...file,id:"last",relative:"末页/中文.json"}],page:1,total:201});
  render(<RestorePanel {...props}/>);
  fireEvent.click(screen.getByText(L.memberBrowse));
  fireEvent.click(await screen.findByText("data"));
  fireEvent.click(await screen.findByText(L.memberNext));
  await screen.findByText(file.relative);
  const box=screen.getByRole("searchbox");
  fireEvent.compositionStart(box);
  fireEvent.change(box,{target:{value:"中"}});
  fireEvent.keyDown(box,{key:"Enter",isComposing:true});
  expect(search).not.toHaveBeenCalled();
  fireEvent.compositionEnd(box);
  await waitFor(()=>expect(search).toHaveBeenCalledOnce());
  fireEvent.change(box,{target:{value:"中文"}});
  fireEvent.keyDown(box,{key:"Enter"});
  await screen.findByText("另一个/中文.json");
  await act(async()=>finish());
  expect(screen.queryByText("stale.json")).toBeNull();
  expect(search.mock.calls[0]![3].aborted).toBe(true);
  fireEvent.click(screen.getByText(L.memberNext));
  await screen.findByText("末页/中文.json");
  expect(search).toHaveBeenLastCalledWith("preview-v1","中文",1,expect.any(AbortSignal));
  fireEvent.keyDown(box,{key:"Escape"});
  await screen.findByText(file.relative);
  expect(list).toHaveBeenLastCalledWith("preview-v1","dir","last",expect.any(AbortSignal));
});

it("rejects too many scalars without truncation and only saves a selected search member", async () => {
  const L=t();
  const file={id:"match",relative:"nested/empty.txt",directory:false,bytes:0};
  vi.spyOn(api,"listBackupMembers").mockResolvedValue({items:[],next:null});
  const search=vi.spyOn(api,"searchBackupMembers").mockResolvedValue({page:0,total:2,items:[file,
    {...file,id:"unknown",relative:"other/empty.txt",bytes:null}]});
  const retrieve=vi.spyOn(api,"retrieveBackupFile").mockResolvedValue({folder:"D:\\Out",items:[{name:"empty.txt",state:"saved"}]});
  render(<><RestorePanel {...props}/><ConfirmHost/></>);
  fireEvent.click(screen.getByText(L.memberBrowse));
  const box=await screen.findByRole("searchbox");
  fireEvent.change(box,{target:{value:"😀".repeat(129)}});
  fireEvent.keyDown(box,{key:"Enter"});
  expect(search).not.toHaveBeenCalled();
  fireEvent.change(box,{target:{value:"empty"}});
  fireEvent.keyDown(box,{key:"Enter"});
  const get=await screen.findByLabelText(L.memberGet+" · "+file.relative);
  expect(screen.getByLabelText(L.memberGet+" · other/empty.txt").hasAttribute("disabled")).toBe(true);
  fireEvent.click(get);
  await act(async()=>settleConfirm(false));
  expect(retrieve).not.toHaveBeenCalled();
  fireEvent.click(get);
  await act(async()=>settleConfirm(true));
  expect(retrieve).toHaveBeenCalledExactlyOnceWith("preview-v1","match",expect.any(String));
});

it("stops reading an invalid search as soon as its first invalid scalar is known", () => {
  let visited = 0;
  function* paste() {
    for (let i = 0; i < 10000; i++) { visited++; yield "😀"; }
  }
  expect(validMemberQuery(paste())).toBe(false);
  expect(visited).toBe(129);
  expect(validMemberQuery("😀".repeat(128))).toBe(true);
  expect(validMemberQuery("a"+String.fromCharCode(0x009f)+"b")).toBe(false);
  expect(validMemberQuery("a"+String.fromCharCode(0x007f)+"b")).toBe(false);
});

it("refuses a large paste and accepts exactly 128 supplementary characters", async () => {
  vi.spyOn(api, "listBackupMembers").mockResolvedValue({items:[],next:null});
  const search = vi.spyOn(api, "searchBackupMembers").mockResolvedValue({page:0,total:0,items:[]});
  render(<RestorePanel {...props}/>);
  fireEvent.click(screen.getByText(t().memberBrowse));
  const box = await screen.findByRole("searchbox");
  fireEvent.change(box, {target: {value: "a".repeat(100000)}});
  fireEvent.keyDown(box, {key: "Enter"});
  expect(screen.getByText(t().memberQuery)).toBeTruthy();
  expect(search).not.toHaveBeenCalled();
  const valid = "😀".repeat(128);
  fireEvent.change(box, {target: {value: valid}});
  fireEvent.keyDown(box, {key: "Enter"});
  await screen.findByText(t().memberNoMatches);
  expect(search).toHaveBeenCalledExactlyOnceWith("preview-v1", valid, 0, expect.any(AbortSignal));
});

for (const lang of ["zh", "en"] as const) {
  it.each(["scan:busy", "scan:cancelled", "member:page"])("keeps focus on the search field when retrying in "+lang+" (%s)", async reason => {
    setLang(lang);
    const L = t();
    vi.spyOn(api, "listBackupMembers").mockResolvedValue({items:[],next:null});
    const search = vi.spyOn(api, "searchBackupMembers");
    if (reason === "member:page") {
      search.mockResolvedValueOnce({page:0, total:201, items:[{id:"a",relative:"A.txt",directory:false,bytes:1}]});
    }
    let finish!: () => void;
    search.mockRejectedValueOnce(new Error(reason)).mockImplementationOnce(() => new Promise(resolve => {
      finish = () => resolve({page:0, total:0, items:[]});
    }));
    render(<><RestorePanel {...props}/><button>Outside</button></>);
    fireEvent.click(screen.getByText(L.memberBrowse));
    const box = await screen.findByRole("searchbox");
    box.focus();
    fireEvent.change(box, {target:{value:"txt"}});
    fireEvent.keyDown(box, {key:"Enter"});
    if (reason === "member:page") fireEvent.click(await screen.findByText(L.memberNext));
    const retry = await screen.findByRole("button", {name:L.retry});
    retry.focus();
    expect(document.activeElement).toBe(retry);
    fireEvent.click(retry);
    expect(document.activeElement).toBe(box);
    expect(search).toHaveBeenLastCalledWith("preview-v1", "txt", 0, expect.any(AbortSignal));
    const target = reason === "scan:busy" ? screen.getByText("Outside") : box;
    target.focus();
    await act(async () => finish());
    await screen.findByText(L.memberNoMatches);
    expect(document.activeElement).toBe(target);
  });
}

it("distinguishes empty, singular and plural backup search counts in English", () => {
  setLang("en");
  const L = t();
  expect(L.memberNoMatches).toBe("No matching files in this backup.");
  expect(L.memberRange(1, 1, 1, 1)).toBe("1 file · Page 1 · 1–1");
  expect(L.memberRange(2, 1, 1, 2)).toBe("2 files · Page 1 · 1–2");
  expect(L.memberRange(201, 2, 201, 201)).toBe("201 files · Page 2 · 201–201");
});
