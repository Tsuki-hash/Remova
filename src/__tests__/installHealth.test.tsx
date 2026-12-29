// @vitest-environment jsdom
import {afterEach,expect,it,vi} from "vitest";
import {act,cleanup,fireEvent,render,screen,within} from "@testing-library/react";
import {api} from "../lib/api";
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
        const retry=screen.getByText(t().brokenInstallsRerun) as HTMLButtonElement;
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
