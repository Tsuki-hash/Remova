// @vitest-environment jsdom
import {afterEach,expect,it,vi} from "vitest";
import {act,cleanup,fireEvent,render,screen} from "@testing-library/react";
import {cacheActivity} from "../lib/appCacheActivity";
import {api} from "../lib/api";
import * as confirm from "../lib/confirm";
import {t,setLang} from "../i18n";
import {ConfirmHost} from "../components/ui/ConfirmHost";
import {AppCachePanel} from "../components/AppCachePanel";
import type {InstalledApp} from "../types";
import type {CachePreview,CacheReport} from "../lib/appCaches";

const app={name:"Editor",version:"1",source:"HKCU",install_location:"C:\\Test\\App",registry_key:"key"} as InstalledApp;
const sample:CachePreview={scope:"fresh",profile:"C:\\Test\\Data",rows:[
  {id:"web",kind:"web",path:"C:\\Test\\Data\\Cache",bytes:"2048",reason:null},
  {id:"js",kind:"js",path:"C:\\Test\\Data\\Code",bytes:"4096",reason:null},
  {id:"other",kind:"compiled",path:"C:\\Test\\Data\\Other",bytes:"0",reason:"shared"},
]};
afterEach(()=>{cleanup();cacheActivity.clear();vi.restoreAllMocks();setLang("zh");});
function mount(){
  const scan=vi.spyOn(api,"scanAppCaches").mockResolvedValue(sample);
  const close=vi.spyOn(api,"closeAppCache").mockResolvedValue();
  const prepare=vi.spyOn(api,"prepareAppCache").mockResolvedValue("one");
  const clean=vi.spyOn(api,"cleanAppCache").mockResolvedValue({rows:[]});
  const ask=vi.spyOn(confirm,"requestConfirmEx").mockResolvedValue({ok:true,checked:false});
  const view=render(<AppCachePanel app={app}/>);
  return {scan,close,prepare,clean,ask,view};
}
async function press(label:string){
  await act(async()=>{fireEvent.click(screen.getByRole("button",{name:label}));});
}
it("starts empty, excludes shared rows and resubmits only a freshly reviewed subset",async()=>{
  const L=t();
  const {scan,clean,prepare,ask}=mount();
  await press(L.cacheOnlyAction);
  const boxes=screen.getAllByRole<HTMLInputElement>("checkbox");
  expect(boxes).toHaveLength(3);
  expect(boxes.map(b=>b.checked)).toEqual([false,false,true]);
  expect(screen.getByText(L.cacheShared)).toBeTruthy();
  expect(screen.getByRole<HTMLButtonElement>("button",{name:L.cacheReview}).disabled).toBe(true);
  fireEvent.click(boxes[0]!);
  fireEvent.click(boxes[2]!);
  await press(L.cacheReview);
  expect(prepare).toHaveBeenCalledWith("fresh",["web"],false);
  expect(ask).toHaveBeenCalledWith(expect.objectContaining({targets:[sample.rows[0]!.path],message:expect.stringContaining(L.cacheNoBackup)}));
  expect(clean).toHaveBeenCalledWith("one",["web"],false);
  await press(L.cacheRescan);
  expect(scan).toHaveBeenCalledTimes(2);
  expect(clean).toHaveBeenCalledOnce();
  expect((screen.getAllByRole("checkbox")[0] as HTMLInputElement).checked).toBe(false);
});
it("closes the grant on view change while a confirmation is pending",async()=>{
  const {view,ask,clean,close}=mount();
  let finish!:(value:confirm.ConfirmResult)=>void;
  ask.mockImplementation(()=>new Promise(resolve=>{finish=resolve;}));
  await press(t().cacheOnlyAction);
  fireEvent.click(screen.getAllByRole("checkbox")[1]!);
  await press(t().cacheReview);
  view.unmount();
  await act(async()=>finish({ok:true,checked:false}));
  expect(clean).not.toHaveBeenCalled();
  expect(close).toHaveBeenCalledWith("fresh");
});
it("shows actual closed members and remaining rows even after accepting stop",async()=>{
  const {clean}=mount();
  const stop=vi.spyOn(api,"stopAppCache").mockResolvedValue(true);
  let finish!:(report:CacheReport)=>void;
  clean.mockImplementation(()=>new Promise(resolve=>{finish=resolve;}));
  const L=t();
  await press(L.cacheOnlyAction);
  fireEvent.click(screen.getAllByRole("checkbox")[0]!);
  fireEvent.click(screen.getAllByRole("checkbox")[1]!);
  await press(L.cacheReview);
  await press(L.cacheStop);
  expect(stop).toHaveBeenCalledWith("one");
  expect(screen.getByText(L.cacheStopping)).toBeTruthy();
  await act(async()=>finish({rows:["partial","stopped"].map((status,i)=>({
    path:sample.rows[i]!.path,removed:1-i,status,verified:i===0,backup:null,history_saved:true,
    processed:{logical_bytes:"105",partial:true,net_bytes:null,evidence:null}
  }))}));
  expect(screen.getByText(L.cachePartial)).toBeTruthy();
  expect(screen.getByText(L.cacheStopped)).toBeTruthy();
  expect(screen.getByText(new RegExp(L.cacheVerified))).toBeTruthy();
});


it("a cancelled check can be started again and a late reply is discarded",async()=>{
  const {scan,close}=mount();
  let finish!:(value:CachePreview)=>void;
  scan.mockImplementationOnce(()=>new Promise(resolve=>{finish=resolve;}));
  await press(t().cacheOnlyAction);
  await press(t().cancelScan);
  await act(async()=>finish(sample));
  expect(close).toHaveBeenCalledWith("fresh");
  await press(t().cacheOnlyAction);
  expect(scan).toHaveBeenCalledTimes(2);
  expect(screen.getAllByRole("checkbox")).toHaveLength(3);
});


it("keeps the same running job, stop state and outcome after coming back to the installation",async()=>{
  const {view,clean}=mount();
  const stop=vi.spyOn(api,"stopAppCache").mockResolvedValue(true);
  let finish!:(report:CacheReport)=>void;
  clean.mockImplementation(()=>new Promise(resolve=>{finish=resolve;}));
  const L=t();
  await press(L.cacheOnlyAction);
  fireEvent.click(screen.getAllByRole("checkbox")[0]!);
  await press(L.cacheReview);
  view.unmount();
  const different=render(<AppCachePanel app={{...app,version:"new"}}/>);
  expect(screen.queryByText(L.cacheStop)).toBeNull();
  different.unmount();
  const back=render(<AppCachePanel app={app}/>);
  await press(L.cacheStop);
  back.unmount();
  render(<AppCachePanel app={app}/>);
  expect(screen.getByText(L.cacheStopping)).toBeTruthy();
  await act(async()=>finish({rows:[{path:sample.rows[0]!.path,status:"stopped",backup:null,removed:0,history_saved:true,
    verified:false,processed:{logical_bytes:"0",partial:false,net_bytes:null,evidence:null}}]}));
  expect(screen.getByText(L.cacheStopped)).toBeTruthy();
  expect(stop).toHaveBeenCalledWith("one");
  expect(clean).toHaveBeenCalledOnce();
});


it("shows one profile base and disambiguating relative folders while confirming absolute paths",async()=>{
  const {ask}=mount();
  await press(t().cacheOnlyAction);
  expect(screen.getAllByText(sample.profile)).toHaveLength(1);
  expect(screen.getByText("Cache")).toBeTruthy();
  expect(screen.getByText("Code")).toBeTruthy();
  fireEvent.click(screen.getAllByRole("checkbox")[1]!);
  await press(t().cacheReview);
  expect(ask).toHaveBeenCalledWith(expect.objectContaining({targets:[sample.rows[1]!.path]}));
});


it("explains per-user vault limits without silently changing the backup selection",async()=>{
  const {scan,prepare,clean,ask}=mount();
  scan.mockResolvedValue({...sample,backup_requires_admin:true});
  ask.mockResolvedValue({ok:false,checked:false});
  await press(t().cacheOnlyAction);
  const notice=screen.getByText(/管理员|administrator/i);
  expect(notice.textContent).toMatch(/当前用户|per-user/i);
  const boxes=screen.getAllByRole<HTMLInputElement>("checkbox");
  expect(boxes.at(-1)?.checked).toBe(true);
  fireEvent.click(boxes[0]!);
  await press(t().cacheReview);
  expect(prepare).toHaveBeenCalledExactlyOnceWith("fresh",["web"],true);
  expect(ask.mock.calls[0]?.[0].message).toContain(notice.textContent);
  expect(clean).not.toHaveBeenCalled();
});

for (const lang of ["zh","en"] as const){
  it.each(["saved","lost"] as const)("retains the installation's %s reply after a different scan in "+lang,async state=>{
    setLang(lang);
    const {view,clean}=mount();
    const L=t();
    let finish!:()=>void;
    clean.mockImplementationOnce(()=>new Promise((resolve,reject)=>{
      finish=()=>state==="lost"?reject(new Error("transport")):resolve({rows:[{path:sample.rows[0]!.path,status:"done",
        removed:1,verified:true,backup:null,history_saved:false,processed:{logical_bytes:"2048",partial:false,net_bytes:null,evidence:null}}]});
    }));
    await press(L.cacheOnlyAction);
    fireEvent.click(screen.getAllByRole("checkbox")[0]!);
    await press(L.cacheReview);
    view.unmount();
    const second=render(<AppCachePanel app={{...app,registry_key:"second",install_location:"C:\\Test\\Other"}}/>);
    await act(async()=>finish());
    await press(L.cacheOnlyAction);
    expect(screen.queryByText(L.cacheLogError)).toBeNull();
    expect(screen.queryByText(L.cacheUncertain)).toBeNull();
    second.unmount();
    render(<AppCachePanel app={app}/>);
    expect(screen.getByText(state==="saved"?L.cacheLogError:L.cacheUncertain)).toBeTruthy();
    if(state==="saved")expect(screen.getByText(L.cacheDone)).toBeTruthy();
    expect(clean).toHaveBeenCalledOnce();
  });
  it.each(["elsewhere","lost","dialog"] as const)("respects the current focus after a cache reply (%s) in "+lang,async state=>{
    setLang(lang);
    const {clean}=mount();
    const L=t();
    let finish!:()=>void;
    clean.mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve({rows:[]});}));
    await press(L.cacheOnlyAction);
    fireEvent.click(screen.getAllByRole("checkbox")[0]!);
    await press(L.cacheReview);
    const next=render(<button>Details</button>);
    const button=next.getByText("Details");
    if(state==="elsewhere")button.focus();
    if(state==="dialog")render(<div role="dialog" aria-modal="true"/>);
    await act(async()=>finish());
    await act(async()=>new Promise<void>(resolve=>requestAnimationFrame(()=>resolve())));
    expect(document.activeElement).toBe(state==="elsewhere"?button:state==="dialog"?document.body:screen.getByRole("button",{name:L.cacheRescan}));
    expect(clean).toHaveBeenCalledOnce();
  });
}

for(const lang of ["zh","en"] as const){
  it.each(["cache:unknown","cache:transport","cache:stale","cache:busy"] as const)("distinguishes the "+lang+" write outcome for %s",async reason=>{
    setLang(lang);
    const {scan,clean}=mount();
    const L=t();
    scan.mockRejectedValueOnce("cache:unknown");
    await press(L.cacheOnlyAction);
    expect(screen.getByRole("alert").textContent).toBe(L.cacheUnknown);
    await press(L.cacheRescan);
    clean.mockRejectedValueOnce(reason);
    fireEvent.click(screen.getAllByRole("checkbox")[0]!);
    await press(L.cacheReview);
    expect(screen.getByRole("alert").textContent).toBe(
      reason==="cache:busy"?L.cacheBusy:reason==="cache:stale"?L.cacheChanged:L.cacheUncertain);
    expect(clean).toHaveBeenCalledOnce();
  });
  it.each(["accepted","finishing","late","elsewhere","dialog"] as const)("keeps ownership of an interrupted stop on return (%s) in "+lang,async mode=>{
    setLang(lang);
    const {view,clean}=mount();
    const L=t();
    let finish!:()=>void;
    let answer!:()=>void;
    clean.mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve({rows:[]});}));
    const stop=vi.spyOn(api,"stopAppCache").mockRejectedValueOnce(new Error("lost"))
      .mockImplementationOnce(()=>new Promise((resolve,reject)=>{answer=()=>mode==="late"?reject(new Error("lost")):resolve(mode!=="finishing");}));
    await press(L.cacheOnlyAction);
    fireEvent.click(screen.getAllByRole("checkbox")[0]!);
    await press(L.cacheReview);
    view.unmount();
    const other=render(<AppCachePanel app={{...app,version:"new"}}/>);
    expect(screen.queryByText(L.cacheStop)).toBeNull();
    other.unmount();
    render(<AppCachePanel app={app}/>);
    const button=screen.getByRole("button",{name:L.cacheStop});
    button.focus();
    await press(L.cacheStop);
    const alert=screen.queryByRole("alert")?.textContent;
    await press(L.cacheStop);
    await press(L.cacheStop);
    const next=render(<button>Details</button>);
    const details=next.getByText("Details");
    if(mode==="elsewhere")details.focus();
    if(mode==="dialog")render(<div role="dialog" aria-modal="true"/>);
    if(mode!=="late")await act(async()=>answer());
    const during=document.activeElement;
    await act(async()=>finish());
    if(mode==="late")await act(async()=>answer());
    await act(async()=>new Promise<void>(resolve=>requestAnimationFrame(()=>resolve())));
    expect(alert).toBeTruthy();
    expect(alert).toBe(t().cacheStopUnknown);
    expect(stop).toHaveBeenCalledTimes(2);
    expect(clean).toHaveBeenCalledOnce();
    expect(screen.queryByRole("alert")).toBeNull();
    if(mode==="elsewhere")expect(document.activeElement).toBe(details);
    else if(mode!=="dialog"){
      if(mode!=="late")expect(during).not.toBe(document.body);
      expect(document.activeElement).toBe(screen.getByRole("button",{name:L.cacheRescan}));
    }
  });
}

it.each(["zh", "en"] as const)("discloses unverified cache sessions after a stop or read error (%s)", async lang => {
  setLang(lang);
  const L = t();
  const {clean, view} = mount();
  const common = {removed:0, verified:false, processed:{logical_bytes:"0", partial:false, net_bytes:null, evidence:null}};
  const interrupted = {
    ...common, path:sample.rows[0]!.path, status:"stopped", backup:null, unverified_backup:"1234_cache", history_saved:false,
  };
  const later = {...common, path:sample.rows[1]!.path, status:"stopped", backup:null, history_saved:true};
  clean.mockResolvedValueOnce({rows:[interrupted, later]});
  async function submit(button:string) {
    await press(button);
    for (const box of screen.getAllByRole("checkbox").slice(0, 2)) fireEvent.click(box);
    await press(L.cacheReview);
  }
  await submit(L.cacheOnlyAction);
  view.unmount();
  render(<AppCachePanel app={app}/>);
  const pending = lang === "zh" ? /备份记录未核实/ : /Unverified backup session/;
  const kept = lang === "zh" ? /已停止，缓存已保留/ : /Stopped. Cache kept/;
  expect(screen.getByText("1234_cache").parentElement?.textContent).toMatch(pending);
  expect(screen.getByText(kept)).toBeTruthy();
  expect(screen.getAllByText(L.cacheStopped)).toHaveLength(1);
  expect(screen.getByText(L.cacheLogError)).toBeTruthy();
  expect(screen.getByRole("status").textContent).not.toContain(L.cacheSaved);
  expect(clean).toHaveBeenCalledOnce();

  clean.mockResolvedValueOnce({rows:[
    {...interrupted, status:"backup", history_saved:true},
    {...later, status:"done", verified:true, removed:3, backup:"1235_cache"},
  ]});
  await submit(L.cacheRescan);
  expect(screen.getByText("1234_cache").parentElement?.textContent).toMatch(pending);
  expect(screen.getByText(L.cacheBackupFailed)).toBeTruthy();
  expect(screen.getByText("1235_cache").parentElement?.textContent).toContain(L.cacheSaved);
  expect(screen.queryByText(L.cacheLogError)).toBeNull();
  expect(clean).toHaveBeenCalledTimes(2);

  clean.mockResolvedValueOnce({rows:[{...later, backup:"1236_cache"}]});
  await submit(L.cacheRescan);
  expect(screen.getByText(kept)).toBeTruthy();
  expect(screen.getByText("1236_cache").parentElement?.textContent).toContain(L.cacheSaved);
  expect(screen.queryByText(L.cacheStopped)).toBeNull();
  expect(clean).toHaveBeenCalledTimes(3);
});

for(const lang of ["zh","en"] as const){
  it.each(["run","cancel","elsewhere","modal"])("passes keyboard control from cache review in "+lang+" (%s)",async mode=>{
    setLang(lang);
    const L=t();
    const {ask,prepare,clean}=mount();
    ask.mockRestore();
    render(<><ConfirmHost/><button>Elsewhere</button></>);
    const other=screen.getByText("Elsewhere");
    let grant!:()=>void,finish!:()=>void;
    prepare.mockImplementationOnce(()=>new Promise(resolve=>{grant=()=>resolve("one");}));
    clean.mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve({rows:[]});}));
    const stop=vi.spyOn(api,"stopAppCache").mockResolvedValue(true);
    await press(L.cacheOnlyAction);
    fireEvent.click(screen.getAllByRole("checkbox")[0]!);
    const trigger=screen.getByRole("button",{name:L.cacheReview});
    trigger.focus();
    await press(L.cacheReview);
    trigger.blur(); // Chromium blurs the disabled opener during preparation.
    await act(async()=>grant());
    expect(document.activeElement).toBe(screen.getByRole("button",{name:L.cancel}));
    if(mode==="cancel"){
      await act(async()=>{fireEvent.keyDown(document.activeElement!,{key:"Escape"});});
      await act(async()=>new Promise<void>(resolve=>requestAnimationFrame(()=>resolve())));
      expect(document.activeElement).toBe(screen.getByRole("button",{name:L.cacheOnlyAction}));
      expect(clean).not.toHaveBeenCalled();
      return;
    }
    await act(async()=>{
      confirm.settleConfirm(true);
      if(mode==="modal")void confirm.requestConfirm({title:"Other action"});
    });
    if(mode==="elsewhere")other.focus();
    const button=screen.getByRole("button",{name:L.cacheStop});
    const focused=document.activeElement;
    const messages=screen.queryAllByRole("status").map(s=>s.textContent);
    if(mode==="run")await press(L.cacheStop);
    const during=document.activeElement;
    await act(async()=>finish());
    if(mode==="modal")await act(async()=>confirm.settleConfirm(false));
    expect(clean).toHaveBeenCalledOnce();
    if(mode==="run"){
      expect(focused).toBe(button);
      expect(messages.some(text=>text?.includes(L.regenCleaning))).toBe(true);
      expect(stop).toHaveBeenCalledOnce();
      expect(during?.textContent).toBe(L.cacheStopping);
    }else if(mode==="elsewhere"){
      expect(focused).toBe(other);
      expect(document.activeElement).toBe(other);
    }else expect(focused).not.toBe(button);
  });
}

for(const lang of ["zh","en"] as const){
  it.each([true,false])("uses the language at confirmation after preparing in "+lang+" (backup %s)",async backup=>{
    setLang(lang);
    const {view,ask,prepare,clean}=mount();
    let grant!:()=>void;
    prepare.mockImplementationOnce(()=>new Promise(resolve=>{grant=()=>resolve("one");}));
    ask.mockResolvedValue({ok:false,checked:false});
    await press(t().cacheOnlyAction);
    const boxes=screen.getAllByRole("checkbox");
    fireEvent.click(boxes[0]!);
    if(!backup)fireEvent.click(boxes[2]!);
    await press(t().cacheReview);
    setLang(lang==="en"?"zh":"en");
    view.rerender(<AppCachePanel app={app}/>);
    await act(async()=>grant());
    const L=t();
    expect(ask).toHaveBeenCalledWith(expect.objectContaining({
      title:L.cacheConfirm,confirmLabel:L.cacheConfirm,message:expect.stringContaining(backup?L.cacheBackupNote:L.cacheNoBackup),
    }));
    expect(ask.mock.calls[0]![0].message).toContain(L.meterEstimate);
    expect(prepare).toHaveBeenCalledWith("fresh",["web"],backup);
    expect(clean).not.toHaveBeenCalled();
  });
}
