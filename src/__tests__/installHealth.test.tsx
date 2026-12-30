// @vitest-environment jsdom
import {afterEach,expect,it,vi} from "vitest";
import {act,cleanup,fireEvent,render,screen,within} from "@testing-library/react";
import {api} from "../lib/api";
import {ConfirmHost} from "../components/ui/ConfirmHost";
import {AssociationResults} from "../components/AssociationResults";
import {BrokenInstallsPanel} from "../components/BrokenInstallsPanel";
import {t,setLang} from "../i18n";
import * as confirm from "../lib/confirm";
import type {InstallHealth} from "../lib/installHealth";
import type {InstalledApp} from "../types";
const key="HKCU\\Test\\Product";
const guid="{11111111-2222-3333-4444-555555555555}";
const app={name:"Editor",version:"2.1",install_date:"",source:"HKCU",registry_key:key,
  publisher:"Publisher",install_location:"C:\\Example\\Missing",uninstall_string:"msiexec /X"+guid} as InstalledApp;
const sample:InstallHealth={batch:21,items:[{app,guid,reason:"broken_install_missing_dir",cleanup:[{path:key,stamp:"47"}]}],
  products:[{code:guid,hidden:false,conflict:false,sources:[true,false,null],action:0,reasons:["missing_location","missing_key"],
    records:[{name:app.name,key,source:"HKCU",location:app.install_location,exists:false}]}],
  sources:[{name:"msi_db",view:"",observed:1,stop:{at:1,reason:"denied"}}],
  completeness:{status:"complete",roots_scanned:4,failed_roots:[]},rules_unavailable:false,pending:false,retry:[]};
afterEach(()=>{cleanup();vi.restoreAllMocks();setLang("zh");});
function mount(entry:"msi"|"broken",data=sample){
  const read=vi.spyOn(api,"scanInstallHealth").mockResolvedValue(data);
  const remove=vi.spyOn(api,"cleanupBrokenInstall").mockResolvedValue({removed:[key],failed:[],backup_dir:"fixture"});
  const legacy=vi.spyOn(api,"brokenInstalls");
  const vendor=vi.spyOn(api,"officialUninstall");
  const ask=vi.spyOn(confirm,"requestConfirmEx").mockResolvedValue({ok:true,checked:false});
  const view=render(<BrokenInstallsPanel entry={entry} onClose={vi.fn()} onError={vi.fn()}/>);
  return {read,legacy,vendor,remove,ask,view};
}
async function press(label:string){
  const button=await screen.findByRole("button",{name:label});
  await act(async()=>{fireEvent.click(button);});
}
it.each(["msi","broken"] as const)("shows all causes and only the original registration enables a separate operation via %s",async entry=>{
  const {read,remove,legacy,vendor,ask}=mount(entry);
  const L=t();
  expect(await screen.findByText(L.healthMissingKey)).toBeTruthy();
  expect(screen.getByText(L.brokenInstallsMissingDir)).toBeTruthy();
  expect(screen.queryByText(L.brokenInstallsRemove)).toBeNull();
  expect(screen.getByText(L.healthUnknown)).toBeTruthy();
  await press(L.healthReview);
  expect(ask).not.toHaveBeenCalled();
  expect(read).toHaveBeenCalledOnce();
  expect(legacy).not.toHaveBeenCalled();
  expect(remove).not.toHaveBeenCalled();
  expect(screen.queryByText(L.healthAdmin)).toBeNull();
  await act(async()=>fireEvent.click(screen.getByText(L.brokenInstallsRemove)));
  expect(remove).toHaveBeenCalledWith(sample.items[0]);
  expect(ask).toHaveBeenCalledOnce();
  expect(vendor).not.toHaveBeenCalled();
  expect(read).toHaveBeenCalledTimes(2);
});
it.each(["msi","broken"] as const)("offers elevation before machine record confirmation and keeps focus via %s",async entry=>{
  const machine=structuredClone(sample);
  machine.items[0]!.cleanup![0]!.path="HKLM32\\Test\\Product";
  machine.items[0]!.app.source="HKLM32";
  vi.spyOn(api,"isElevated").mockResolvedValue(false);
  const {remove,ask}=mount(entry,machine);
  ask.mockResolvedValue({ok:false,checked:false});
  await press(t().healthReview);
  expect(await screen.findByText(t().healthAdmin)).toBeTruthy();
  const button=screen.getByText(t().brokenInstallsRemove);
  await act(async()=>fireEvent.click(button));
  expect(ask).toHaveBeenCalledWith(expect.objectContaining({title:t().elevateAskTitle}));
  expect(remove).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(button);
});
it("the new batch replaces both filters, including late read-only updates",async()=>{
  const {read}=mount("msi");
  const L=t();
  await screen.findByText(L.healthMissingKey);
  const progress=read.mock.calls[0]![1];
  read.mockResolvedValue({...sample,batch:22,items:[],products:[]});
  await press(L.manageReload);
  await act(async()=>progress({...sample,pending:true}));
  expect(screen.queryByText(L.healthMissingKey)).toBeNull();
  await press(L.brokenInstallsTitle);
  expect(screen.queryByText(L.healthReview)).toBeNull();
  expect(read).toHaveBeenCalledTimes(2);
});


it("keeps the selected registration separate from the list and returns focus to the corresponding result",async()=>{
  mount("msi");
  const original=await screen.findByRole("button",{name:t().healthReview});
  await press(t().healthReview);
  expect(screen.queryByRole("button",{name:t().healthReview})).toBeNull();
  expect(screen.getAllByRole("button",{name:t().navBack})).toHaveLength(1);
  expect(screen.getByText(t().introBrokenHint)).toBeTruthy();
  const back=screen.getAllByRole("button",{name: t().navBack}).at(-1)!;
  await act(async()=>fireEvent.click(back));
  expect(document.activeElement).toBe(original);
});


it.each(["msi","broken"] as const)("retires the selected permission check when returning to %s",async entry=>{
  const machine=structuredClone(sample);
  machine.items[0]!.cleanup![0]!.path="HKLM32\\Test\\Product";
  machine.items[0]!.app.source="HKLM32";
  let finish!:(v:boolean)=>void;
  const elevated=vi.spyOn(api,"isElevated").mockImplementation(()=>new Promise(done=>{finish=done;}));
  const {remove,ask,vendor}=mount(entry,machine);
  const original=await screen.findByRole("button",{name:t().healthReview});
  await press(t().healthReview);
  await act(async()=>fireEvent.click(screen.getByText(t().brokenInstallsRemove)));
  expect(elevated).toHaveBeenCalledOnce();
  await press(t().navBack);
  await act(async()=>finish(true));
  expect(ask).not.toHaveBeenCalled();
  expect(remove).not.toHaveBeenCalled();
  expect(vendor).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(original);
});


it.each(["broken","msi"] as const)("separates the vault prerequisite from machine ownership via %s",async entry=>{
  const scoped={...sample,backup_requires_admin:true};
  vi.spyOn(api,"isElevated").mockResolvedValue(false);
  const {remove,vendor,ask}=mount(entry,scoped);
  ask.mockResolvedValue({ok:false,checked:false});
  await press(t().healthReview);
  expect(screen.queryByText(t().healthAdmin)).toBeNull();
  const notice=screen.getByText(/备份.*管理员|backup.*administrator/i);
  const button=screen.getByText(t().brokenInstallsRemove);
  await act(async()=>fireEvent.click(button));
  expect(ask).toHaveBeenCalledWith(expect.objectContaining({title:t().elevateAskTitle,message:notice.textContent}));
  expect(document.activeElement).toBe(button);
  expect(remove).not.toHaveBeenCalled();
  expect(vendor).not.toHaveBeenCalled();
});

for(const lang of ["zh","en"] as const){
  it("distinguishes a filtered view from an empty inventory in "+lang,async()=>{
    setLang(lang);
    const data=structuredClone(sample);
    const product=data.products[0]!;
    product.records[0]!.exists=true;
    product.action=null;
    product.sources=[true,true,null];
    product.reasons=[];
    data.items=[];
    const L=t();
    const {read}=mount("broken",data);
    await screen.findByText(new RegExp(L.healthPending+" 1"));
    expect(screen.queryByText(L.msiEmptyIncomplete)).toBeNull();
    expect(screen.getByText(L.healthNoMissing)).toBeTruthy();
    await press(L.msiTitle);
    expect(screen.getByText("Editor")).toBeTruthy();
    read.mockResolvedValueOnce({...data,products:[]});
    await press(L.manageReload);
    expect(screen.getByText(L.msiEmptyIncomplete)).toBeTruthy();
  });
  for(const entry of ["broken","msi"] as const)it.each(["inventory:unavailable","inventory:rules","scan:cancelled","before"] as const)(
    "keeps only same-batch read-only evidence for "+entry+" in "+lang+" after %s",async reason=>{
      setLang(lang);
      const L=t();
      const {read,remove,vendor}=mount(entry);
      await screen.findByText(L.healthMissingKey);
      let fail!:()=>void;
      let late!:(data:InstallHealth)=>void;
      read.mockImplementationOnce((_signal,publish)=>new Promise((_,reject)=>{
        fail=()=>reject(new Error(reason));late=publish;
        if(reason!=="before")publish({...sample,batch:23,pending:true});
      }));
      await press(L.manageReload);
      if(reason!=="before")expect(screen.getByText("Editor")).toBeTruthy();
      await act(async()=>fail());
      const alert=await screen.findByRole("alert");
      expect(!!screen.queryByText("Editor")).toBe(reason==="inventory:unavailable");
      expect(screen.queryByRole("button",{name:L.healthReview})).toBeNull();
      expect(screen.queryByText(new RegExp(L.loadingGeneric))).toBeNull();
      const reload=within(alert).getByRole("button",{name:L.manageReload});
      let finish!:()=>void;
      read.mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve({...sample,batch:24,products:[],items:[]});}));
      reload.focus();
      await act(async()=>fireEvent.click(reload));
      expect(document.activeElement?.tagName).toBe("H2");
      await act(async()=>late({...sample,pending:true}));
      expect(screen.queryByText("Editor")).toBeNull();
      await act(async()=>finish());
      expect(document.activeElement?.tagName).toBe("H2");
      expect(screen.queryByText("Editor")).toBeNull();
      expect(remove).not.toHaveBeenCalled();expect(vendor).not.toHaveBeenCalled();
    });
}

for (const entry of ["msi","broken"] as const) {
  for (const removable of [true,false]) {
    it.each(["same","reinstalled","unreadable","after-rescan","unbound"] as const)(
      entry+" preserves the original retry registration with removal "+removable+" (%s)",async change=>{
        const data=structuredClone(sample);
        data.retry=[0];
        const first=data.items[0]!;
        if(!removable)first.cleanup=null;
        first.retry_stamp=change==="unbound"?null:"original";
        const fresh={...first,retry_stamp:change==="reinstalled"?"new":change==="unreadable"?null:"original"};
        const {legacy,remove,vendor}=mount(entry,data);
        legacy.mockResolvedValue({items:[fresh],completeness:data.completeness});
        vi.spyOn(api,"listApps").mockResolvedValue({apps:[app],completeness:data.completeness});
        const review=vi.spyOn(await import("../lib/vendorReview"),"confirmVendor").mockImplementation(
          async (_app,_backup,_read,_current,_targets,_signal,original)=>{
            if(change==="after-rescan" && original==="original") throw new Error("personal:identity");
            return "approved";
          });
        vendor.mockResolvedValue({had_command:true,ok:true,message:"done"});
        await press(t().healthReview);
        const retry=screen.getByText<HTMLButtonElement>(t().brokenInstallsRerun);
        expect(retry.disabled).toBe(change==="unbound");
        await act(async()=>fireEvent.click(retry));
        expect(legacy).toHaveBeenCalledTimes(change==="unbound"?0:1);
        const reviewed=change==="same" || change==="after-rescan";
        expect(review).toHaveBeenCalledTimes(reviewed?1:0);
        if(reviewed)expect(review.mock.calls[0]![6]).toBe("original");
        expect(vendor).toHaveBeenCalledTimes(change==="same"?1:0);
        expect(remove).not.toHaveBeenCalled();
      });
  }
}

for (const entry of ["msi","broken"] as const) {
  it.each(["escape","cancel","elsewhere","dialog"] as const)("returns to the exact cancelled action via "+entry+" (%s)",async mode=>{
    setLang(entry==="broken"?"en":"zh");
    const data=structuredClone(sample);
    data.items[0]!.retry_stamp="original";
    data.retry=[0];
    const {ask,remove,vendor,read,legacy}=mount(entry,data);
    ask.mockRestore();
    render(<><ConfirmHost/><button>Other page</button></>);
    const other=screen.getByText("Other page");
    await press(t().healthReview);
    for(const label of [t().brokenInstallsRemove,t().brokenInstallsRerun]){
      const button=screen.getByText(label);
      button.focus();
      await act(async()=>{fireEvent.click(button);});
      const cancel=screen.getByRole("button",{name:t().cancel});
      expect(document.activeElement).toBe(cancel);
      await act(async()=>{
        if(mode==="escape")fireEvent.keyDown(cancel,{key:"Escape"});
        else fireEvent.click(cancel);
        if(mode==="dialog")void confirm.requestConfirm({title:"Other"});
      });
      if(mode==="elsewhere")other.focus();
      await act(async()=>new Promise<void>(resolve=>requestAnimationFrame(()=>resolve())));
      if(mode==="dialog"){
        expect(document.activeElement).not.toBe(button);
        await act(async()=>confirm.settleConfirm(false));
      }else expect(document.activeElement).toBe(mode==="elsewhere"?other:button);
      expect(remove).not.toHaveBeenCalled();
      expect(vendor).not.toHaveBeenCalled();
      expect(legacy).not.toHaveBeenCalled();
      expect(read).toHaveBeenCalledOnce();
    }
  });
}

for(const lang of ["zh","en"] as const){
  it.each([100,101,200])("navigates the unified installation list in "+lang+" (%i)",async count=>{
    setLang(lang);
    const data=structuredClone(sample);
    const product=data.products[0]!;
    data.products=Array.from({length:count},(_,i)=>({...product,code:"Product "+i,action:null,
      records:[{...product.records[0]!,name:"Editor "+i}]}));
    const {read}=mount("msi",data);
    const L=t();
    await screen.findByText("Editor 0");
    const list=screen.getByRole("list",{name:L.healthSummary});
    if(count===100){expect(screen.queryByText(L.vectorsNextPage)).toBeNull();return;}
    const next=screen.getByText(L.vectorsNextPage);
    list.scrollTop=500;
    next.focus();
    fireEvent.click(next);
    expect(document.activeElement).toBe(next);
    expect(next.getAttribute("aria-disabled")).toBe("true");
    // A pending End scroll on the old list must not move the new page.
    list.scrollTop=700;
    expect(screen.getByRole("list").scrollTop).toBe(0);
    expect(screen.getByRole("list").firstElementChild?.textContent).toContain("Editor 100");
    fireEvent.click(next);
    expect(screen.getByText(L.vectorsPage(2,2))).toBeTruthy();
    screen.getByRole("list").scrollTop=300;
    const back=screen.getByText(L.vectorsPreviousPage);
    back.focus();
    fireEvent.click(back);
    expect(document.activeElement).toBe(back);
    expect(back.getAttribute("aria-disabled")).toBe("true");
    expect(screen.getByRole("list").scrollTop).toBe(0);
    fireEvent.click(next);
    fireEvent.click(screen.getByText(L.brokenInstallsTitle));
    expect(screen.getByRole("list").firstElementChild?.textContent).toContain("Editor 0");
    read.mockResolvedValueOnce(sample);
    await press(L.manageReload);
    expect(screen.queryByText(L.vectorsNextPage)).toBeNull();
  });

  it.each([36,37,72])("keeps comparison pages separate in "+lang+" (%i)",count=>{
    setLang(lang);
    const L=t();
    const scene=(length:number)=><AssociationResults pending={false} retry={vi.fn()} result={{
      orphans:[],omitted:0,completeness:sample.completeness,
      counts:{missing:0,unknown:length,present:0,used:0,conflict:0},
      details:Array.from({length},(_,i)=>({class:"com",entry:"Example "+i,status:"unknown",origins:[
        {view:"HKLM64",key:"key "+i,target:"",alternate:null,reason:"denied",exists:null,referenced:false}
      ]})),
    }}/>;
    const view=render(scene(count));
    const open=screen.getByText(L.assocCompare);
    fireEvent.click(open);
    const list=screen.getByRole("list");
    if(count===36){expect(screen.queryByText(L.vectorsNextPage)).toBeNull();return;}
    list.querySelector("details")!.open=true;
    list.scrollTop=600;
    const next=screen.getByText(L.vectorsNextPage);
    next.focus();
    fireEvent.click(next);
    expect(document.activeElement).toBe(next);
    expect(next.getAttribute("aria-disabled")).toBe("true");
    // A pending End scroll on the old list must not move the new page.
    list.scrollTop=700;
    expect(screen.getByRole("list").scrollTop).toBe(0);
    expect(screen.getByRole("list").firstElementChild?.textContent).toContain("Example 36");
    expect(screen.getByRole("list").querySelector("details")!.open).toBe(false);
    fireEvent.keyDown(document.activeElement!,{key:"Escape"});
    expect(document.activeElement).toBe(open);
    expect(screen.queryByRole("list")).toBeNull();
    fireEvent.click(open);
    fireEvent.click(screen.getByText(L.vectorsPreviousPage));
    expect(screen.getByRole("list").firstElementChild?.textContent).toContain("Example 0");
    fireEvent.click(screen.getByText(L.vectorsNextPage));
    screen.getByText(L.vectorsNextPage).focus();
    view.rerender(scene(1));
    expect(document.activeElement).toBe(screen.getByRole("list"));
    view.rerender(scene(count));
    open.focus();
    view.rerender(scene(1));
    expect(screen.queryByText(L.vectorsNextPage)).toBeNull();
    expect(document.activeElement).toBe(open);
    view.rerender(scene(count));
    expect(screen.getByRole("list").firstElementChild?.textContent).toContain("Example 0");
  });
}

it.each(["msi","broken"] as const)("keeps the original retry after cancelling the vendor prompt via %s",async entry=>{
  const data=structuredClone(sample);
  data.retry=[0];
  data.items[0]!.retry_stamp="original";
  const {legacy,remove,vendor,ask}=mount(entry,data);
  ask.mockRestore();
  render(<ConfirmHost/>);
  legacy.mockResolvedValue({items:data.items,completeness:data.completeness});
  vi.spyOn(api,"listApps").mockResolvedValue({apps:[app],completeness:data.completeness});
  vi.spyOn(api,"beginAssociationScan").mockResolvedValue(23);
  vi.spyOn(api,"cancelAssociationScan").mockResolvedValue(true);
  const review=vi.spyOn(api,"reviewBeforeUninstall").mockResolvedValue({
    id:"vendor",stamp:"original",locations:[],siblings:[],reasons:[],
  });
  await press(t().healthReview);
  const button=screen.getByText(t().brokenInstallsRerun);
  button.focus();
  await act(async()=>fireEvent.click(button));
  await act(async()=>confirm.settleConfirm(true));
  expect(confirm.getConfirm()?.title).toBeTruthy();
  await act(async()=>{fireEvent.keyDown(document.activeElement!,{key:"Escape"});});
  expect(remove).not.toHaveBeenCalled();
  expect(vendor).not.toHaveBeenCalled();
  expect(review).toHaveBeenCalledOnce();
  expect(document.activeElement).toBe(button);
});

it.each(["msi","broken"] as const)("preserves the keyboard position during a header refresh via %s",async entry=>{
  const {read,vendor,remove}=mount(entry);
  await screen.findByText(t().healthMissingKey);
  const button=screen.getByRole("button",{name:t().manageReload});
  let finish!:()=>void;
  read.mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve(sample);}));
  button.focus();
  fireEvent.click(button);
  const during=document.activeElement;
  await act(async()=>finish());
  expect(during?.tagName).toBe("H2");
  expect(document.activeElement).toBe(during);
  expect(vendor).not.toHaveBeenCalled();
  expect(remove).not.toHaveBeenCalled();
});

for(const initial of ["zh","en"] as const){
  it.each(["msi","broken"] as const)("uses the current language after permission review via %s from "+initial,async entry=>{
    setLang(initial);
    let finish!:(v:boolean)=>void;
    vi.spyOn(api,"isElevated").mockImplementation(()=>new Promise(done=>{finish=done;}));
    const scoped=structuredClone({...sample,backup_requires_admin:true});
    // Two equal visible labels require the original selection position.
    scoped.items.push({...scoped.items[0]!,app:{...app,registry_key:key+"2"}});
    const {remove,vendor,ask,view}=mount(entry,scoped);
    ask.mockResolvedValue({ok:false,checked:false});
    await press(t().healthReview);
    await act(async()=>fireEvent.click(screen.getByText(t().brokenInstallsRemove)));
    setLang(initial==="zh"?"en":"zh");
    view.rerender(<BrokenInstallsPanel entry={entry} onClose={vi.fn()} onError={vi.fn()}/>);
    await act(async()=>finish(true));
    expect(ask).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
      title:t().brokenInstallsRemove,confirmLabel:t().brokenInstallsRemove,targets:[key],
      message:t().brokenInstallsRemoveConfirm(app.name,t().brokenInstallsTarget(app.install_location,guid)),
      targetContext:expect.stringContaining(t().brokenSelectedPosition(1)),
    }));
    expect(remove).not.toHaveBeenCalled();
    expect(vendor).not.toHaveBeenCalled();
  });

  it("shows individual registration failures in "+initial,async()=>{
    setLang(initial);
    const sources=["denied","limit","changed","unreadable","invalid"].map((reason,at)=>({name:"uninstall",view:"HKCU",observed:2,stop:{at,reason}}));
    mount("msi",{...sample,sources});
    const node=(await screen.findByText(t().msiSources)).parentElement!;
    const expected=initial==="zh"?["登记已变化","读取失败"]:["Registration changed","Read failed"];
    [t().healthDenied,t().assocLimit,...expected,t().healthInvalid].forEach((text,i)=>{
      expect(node.textContent).toContain(text);
      expect(node.textContent).toContain(String(i));
    });
  });
}

it.each(["zh","en"] as const)("distinguishes register access, change and read failures in %s",lang=>{
  setLang(lang);
  const reasons=["denied","changed","unreadable","limit"];
  const sources=reasons.map((reason,i)=>({
    kind:"installations",view:i===0?"HKCU":i===1?"HKLM32":"HKLM64",enumerated:i+2,
    enum_limit:0,targets:0,target_limit:0,shown:0,omitted:0,display_limit:0,errors:0,
    stop:{at:i+8,reason},first_error:null,
  }));
  render(<AssociationResults pending={false} retry={vi.fn()} result={{
    sources,orphans:[],omitted:0,completeness:{...sample.completeness,status:"partial"},
    counts:{missing:0,unknown:1,present:0,used:0,conflict:0},
    details:[{class:"applications",entry:"test",status:"unknown",origins:[
      {view:"HKCU",key:"key",target:"",alternate:null,reason:"unreadable",exists:null,referenced:false},
    ]}],
  }}/>);
  const L=t();
  const target=screen.getByText(L.assocSources).parentElement!;
  const labels=[L.healthDenied,L.healthChanged,L.healthReadFailed,L.assocLimit];
  [...target.querySelectorAll(":scope > div")].forEach((line,i)=>{
    expect(line.textContent).toContain(labels[i]);
    expect(line.textContent).toContain(L.healthRecord);
    expect(line.textContent).toContain(sources[i]!.view);
    expect(line.textContent).toContain(L.healthStopped+" "+(i+8));
    expect(line.textContent).not.toContain("/0");
  });
  expect(target.querySelectorAll(":scope > div")).toHaveLength(4);
  fireEvent.click(screen.getByText(L.assocCompare));
  expect(screen.getByRole("list").textContent).toContain(L.healthReadFailed);
});

it.each(["zh","en"] as const)("records ordinary association source labels in %s",lang=>{
  setLang(lang);
  const L=t();
  for(const [first,stopped] of [[false,false],[true,false],[false,true],[true,true]] as const){
    const sources=[{
      kind:"applications",view:"HKCU",enumerated:10,
      enum_limit:10,targets:2,target_limit:10,shown:0,omitted:0,display_limit:10,errors:Number(first),
      first_error:first?{at:3,reason:"denied"}:null,stop:stopped?{at:10,reason:"limit"}:null,
    }];
    render(<AssociationResults pending={false} retry={vi.fn()} result={{
      sources,orphans:[],omitted:0,completeness:{...sample.completeness,status:first||stopped?"partial":"complete"},
      counts:{missing:0,unknown:0,present:0,used:0,conflict:0},
      details:[],
    }}/>);
    const line=screen.getByText(L.assocSources).parentElement!.querySelector("div")!.textContent;
    expect(line).toContain("HKCU");
    expect(line.includes(L.healthDenied)).toBe(first);
    expect(line.includes(L.assocLimit)).toBe(stopped);
    if(first)expect(line).toContain(L.healthFirstError+" 3");
    if(stopped)expect(line).toContain(L.healthStopped+" 10");
    cleanup();
  }
});

it.each(["zh","en"] as const)("keeps malformed registration rows distinct from source interruptions in %s",async lang=>{
  setLang(lang);
  const sources=[{name:"uninstall",view:"HKCU",observed:3,stop:null,invalid_rows:[2]},
    {name:"uninstall",view:"HKLM32",observed:4,stop:{at:9,reason:"denied"},invalid_rows:[1,4]}];
  mount("msi",{...sample,sources});
  const node=(await screen.findByText(t().msiSources)).parentElement!;
  const rows=node.querySelectorAll(":scope > div");
  expect(rows[0]?.textContent).toContain(t().healthInvalid);
  expect(rows[0]?.textContent).toContain("2");
  expect(rows[0]?.textContent).not.toContain(t().healthStopped);
  expect(rows[1]?.textContent).toContain(t().healthDenied);
  expect(rows[1]?.textContent).toContain(t().healthInvalid);
  expect(rows[1]?.textContent).toContain("1, 4");
});
