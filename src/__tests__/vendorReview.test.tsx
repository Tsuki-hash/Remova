// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, it, expect, vi } from "vitest";
import { ConfirmHost } from "../components/ui/ConfirmHost";
import { api, type VendorReview } from "../lib/api";
import { confirmVendor, vendorOptions } from "../lib/vendorReview";
import { setLang, t } from "../i18n";
import type { InstalledApp } from "../types";

afterEach(cleanup);

const app = { name: "Fixture", version: "2.5", source: "HKCU", install_location: "C:\\Apps\\Second",
  uninstall_string: "hidden.exe --account Secret" } as InstalledApp;
const review: VendorReview = {
  id: "one-use", stamp: "original-install", reasons: ["keys", "database", "external"], locations: ["C:\\Apps\\Second"],
  siblings: [{ name: "Fixture", version: "1.2", source: "HKLM64", registration: "v1", location: "C:\\Apps\\First" }],
};

it("shows both installations without commands and never implies a database is a message", () => {
  const options = vendorOptions(app, review, true);
  const text = [options.message, ...options.sections!.map(s => s.text)].join("\n");
  expect(text).toContain(review.siblings[0]!.location);
  expect(text).toContain(t().sourceHklm64);
  expect(text).toContain(t().reviewExternal);
  expect(text).toContain(app.version);
  expect(text).toContain(t().reviewDatabase);
  expect(text).toContain(t().reviewVendorBackup);
  expect(text).not.toContain(t().reviewMessages);
  expect(text).not.toContain("Secret");
  expect(JSON.stringify(vendorOptions(app, { ...review, reasons: [], siblings: [] }, false))).toContain(t().reviewVendorNoBackup);
});

it("opens a verified location, focuses keep and releases no permission on escape", async () => {
  const L = t();
  const open = vi.spyOn(api, "openPath").mockResolvedValue(undefined);
  const read = async () => review;
  render(<ConfirmHost />);
  let job!: Promise<string | undefined>;
  await act(async () => { job = confirmVendor(app, false, read); });
  expect(document.activeElement).toBe(screen.getByText(L.reviewVendorCancel));
  fireEvent.click(screen.getByText(L.openLocation + " · " + review.locations[0]));
  expect(open).toHaveBeenCalledWith(review.locations[0]);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(await job).toBeUndefined();
  await act(async () => { job = confirmVendor(app, false, read); });
  fireEvent.click(screen.getByText(L.reviewVendorProceed + " · " + app.version));
  expect(await job).toBe("one-use");
  open.mockRestore();
});

it.each(["zh","en"] as const)("distinguishes equal installs and explains automatic joint cleanup in %s", lang => {
  setLang(lang);
  for (const [chosen,kept] of [["{A}","{B}"],["{B}","{A}"]] as const) {
    for (const backup of [true,false]) {
      const opt = vendorOptions({...app,registry_key:"HKCU\\Uninstall\\"+chosen},
        {...review,siblings:[{...review.siblings[0]!,source:app.source,version:app.version,
          location:app.install_location,registration:kept}]},backup,2);
      expect(opt.message).toContain(chosen);
      expect(opt.message).not.toContain(kept);
      expect(opt.sections![0]!.text).toContain(kept);
      expect(opt.sections!.map(s=>s.text)).toContain(t().reviewJointScope(2,backup));
      expect(opt.sections!.map(s=>s.text)).not.toContain(t().reviewVendorNoBackup);
    }
  }
});

it.each(["ready", "failed"] as const)("retires a %s scan reservation that arrives after leaving", async outcome => {
  const { getConfirm } = await import("../lib/confirm");
  const owner = new AbortController();
  const cancel = vi.spyOn(api, "cancelAssociationScan").mockResolvedValue(true);
  const read = vi.spyOn(api, "reviewBeforeUninstall").mockResolvedValue(review);
  let finish!: () => void;
  vi.spyOn(api, "beginAssociationScan").mockImplementation(() => new Promise((resolve, reject) => {
    finish = () => outcome === "ready" ? resolve(64) : reject(new Error("stale"));
  }));
  try {
    const result = confirmVendor(app, false, undefined, undefined, undefined, owner.signal);
    owner.abort();
    finish();
    await expect(result).resolves.toBeUndefined();
    expect(read).not.toHaveBeenCalled();
    expect(cancel).toHaveBeenCalledTimes(outcome === "ready" ? 1 : 0);
    if (outcome === "ready") expect(cancel).toHaveBeenCalledWith(64);
    expect(getConfirm()).toBeNull();
  } finally {
    vi.restoreAllMocks();
  }
});

it("reports a failed scan reservation while its owner is active", async () => {
  const cancel = vi.spyOn(api, "cancelAssociationScan").mockResolvedValue(true);
  vi.spyOn(api, "beginAssociationScan").mockRejectedValue(new Error("scan unavailable"));
  try {
    await expect(confirmVendor(app, false, undefined, undefined, undefined, new AbortController().signal))
      .rejects.toThrow("scan unavailable");
    expect(cancel).not.toHaveBeenCalled();
  } finally {
    vi.restoreAllMocks();
  }
});

it("closes only the reviewed vendor prompt and frees its scan once on leave", async () => {
  const { getConfirm, settleConfirm } = await import("../lib/confirm");
  const { waitFor } = await import("@testing-library/react");
  const owner = new AbortController();
  const cancel = vi.spyOn(api, "cancelAssociationScan").mockResolvedValue(true);
  vi.spyOn(api, "reviewBeforeUninstall").mockResolvedValue(review);
  vi.spyOn(api, "beginAssociationScan").mockResolvedValue(73);
  try {
    const result = confirmVendor(app, false, undefined, undefined, undefined, owner.signal);
    await waitFor(() => expect(getConfirm()?.signal).toBe(owner.signal));
    owner.abort();
    await expect(result).resolves.toBeUndefined();
    expect(getConfirm()).toBeNull();
    expect(cancel).toHaveBeenCalledOnce();
    expect(cancel).toHaveBeenCalledWith(73);
  } finally {
    settleConfirm(false);
    vi.restoreAllMocks();
  }
});

it("does not replace a newer prompt when an earlier broken record review finishes", async () => {
  const { BrokenInstallsPanel } = await import("../components/BrokenInstallsPanel");
  const { getConfirm, requestConfirm, settleConfirm } = await import("../lib/confirm");
  const { waitFor } = await import("@testing-library/react");
  const record = { name:"Example", version:"1.2.3", publisher:"Vendor", source:"HKLM64",
    registry_key:"example", install_location:"C:\\Program Files\\Example", display_icon:"",
    uninstall_string:"MsiExec.exe /X{11111111-1111-1111-1111-111111111111}", quiet_uninstall_string:"",
    estimated_size_kb:1, install_date:"" };
  const completeness = {status:"complete" as const, roots_scanned:1, failed_roots:[]};
  const broken = {retry_stamp:"original",guid:"{11111111-1111-1111-1111-111111111111}", reason:"broken_install_missing_dir",app:record};
  let finish!: () => void;
  vi.spyOn(api,"brokenInstalls").mockResolvedValue({items:[broken],completeness});
  vi.spyOn(api,"appIconData").mockResolvedValue(null);
  vi.spyOn(api,"beginAssociationScan").mockResolvedValue(81);
  vi.spyOn(api,"cancelAssociationScan").mockResolvedValue(true);
  vi.spyOn(api,"reviewBeforeUninstall").mockImplementation(()=>new Promise(done=>{finish=()=>done(review);}));
  const uninstall=vi.spyOn(api,"officialUninstall").mockRejectedValue(new Error("unexpected call"));
  const view=render(<BrokenInstallsPanel onClose={vi.fn()} onError={vi.fn()}
    readInventory={async()=>({apps:[record],completeness})}/>);
  try {
    fireEvent.click(await screen.findByRole("button",{name:t().brokenInstallsActionFor(t().brokenInstallsRerun, record.name,record.install_location,broken.guid)}));
    await act(async()=>{settleConfirm(true);});
    await waitFor(()=>expect(api.reviewBeforeUninstall).toHaveBeenCalledOnce());
    view.unmount();
    expect(api.cancelAssociationScan).toHaveBeenCalledExactlyOnceWith(81);
    const newer=requestConfirm({ title: "New task" });
    const current=getConfirm()?.id;
    await act(async()=>{finish();});
    expect(uninstall).not.toHaveBeenCalled();
    expect(api.cancelAssociationScan).toHaveBeenCalledOnce();
    expect(getConfirm()?.title).toBe("New task");
    expect(getConfirm()?.id).toBe(current);
    settleConfirm(true);
    await expect(newer).resolves.toBe(true);
  } finally {
    settleConfirm(false);
    view.unmount();
    vi.restoreAllMocks();
  }
});


it.each(["zh", "en"] as const)("saving shortcuts cannot grant a vendor launch in %s", async lang => {
  setLang(lang);
  const L = t();
  const read = vi.fn().mockResolvedValueOnce({...review, exportable:true})
    .mockResolvedValueOnce({...review,id:"renewed",exportable:true});
  const preview = vi.spyOn(api,"previewConfigExport").mockResolvedValue({id:"preview",name:"keybindings.json",bytes:64});
  const copy = vi.spyOn(api,"exportConfig").mockResolvedValue({folder:"D:\\Private",items:[{name:"keybindings.json",state:"saved"}]});
  const release = vi.spyOn(api,"closeConfigExport").mockResolvedValue(undefined);
  const uninstall = vi.spyOn(api,"officialUninstall");
  render(<ConfirmHost/>);
  try {
    let job!:Promise<string|undefined>;
    await act(async()=>{job=confirmVendor(app,false,read);});
    await act(async()=>fireEvent.click(screen.getByText(L.exportFirst)));
    expect(preview).toHaveBeenCalledWith(app,{vendorReview:review.id});
    expect(copy).not.toHaveBeenCalled();
    const selection=screen.getByRole<HTMLInputElement>("checkbox");
    expect(selection.checked).toBe(false);
    expect((screen.getByText(L.copyChoose).closest("button") as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(selection);
    await act(async()=>fireEvent.click(screen.getByText(L.copyChoose)));
    expect(copy).toHaveBeenCalledTimes(1);
    expect(uninstall).not.toHaveBeenCalled();
    await act(async()=>fireEvent.click(screen.getByText(L.copyReturn)));
    expect(release).toHaveBeenCalledWith("preview");
    expect(read).toHaveBeenCalledTimes(2);
    expect(uninstall).not.toHaveBeenCalled();
    await act(async()=>fireEvent.click(screen.getByText(L.reviewVendorProceed+" · "+app.version)));
    expect(await job).toBe("renewed");
  } finally {
    preview.mockRestore(); copy.mockRestore(); release.mockRestore(); uninstall.mockRestore();
  }
});

it.each(["lost","failed","switched","cancelled"] as const)("never replays the old vendor approval after a %s copy",async scenario=>{
  const L=t();
  const read=vi.fn().mockResolvedValueOnce({...review,exportable:true})
    .mockResolvedValueOnce({...review,id:"fresh",exportable:true});
  let active=true;
  const preview=vi.spyOn(api,"previewConfigExport").mockResolvedValue({id:"grant",name:"keybindings.json",bytes:34});
  const copy=vi.spyOn(api,"exportConfig").mockImplementation(async()=>{
    if(scenario==="lost")throw new Error("reply lost");
    if(scenario==="switched")active=false;
    if(scenario==="cancelled")return {folder:"",items:[{name:"keybindings.json",state:"skipped",reason:"copy:cancel"}]};
    return {folder:"D:\\Example",items:[{name:"keybindings.json",state:"failed",reason:"copy:source"}]};
  });
  const close=vi.spyOn(api,"closeConfigExport").mockResolvedValue(undefined);
  const uninstall=vi.spyOn(api,"officialUninstall");
  render(<ConfirmHost/>);
  try {
    let pending!:Promise<string|undefined>;
    await act(async()=>{pending=confirmVendor(app,false,read,()=>active);});
    await act(async()=>fireEvent.click(screen.getByText(L.exportFirst)));
    fireEvent.click(screen.getByRole("checkbox"));
    await act(async()=>fireEvent.click(screen.getByText(L.copyChoose)));
    if(scenario==="switched"){
      const {getToasts}=await import("../lib/toast");
      expect(getToasts().some(item=>item.sticky && item.message===L.copyFailed)).toBe(true);
      expect(read).toHaveBeenCalledOnce();
    }else{
      expect(screen.getByText(scenario==="lost"?L.copyUnknown:scenario==="cancelled"?L.copyCancelled:L.copyFailed)).toBeTruthy();
      await act(async()=>fireEvent.click(screen.getByText(L.configAbandon)));
      expect(read).toHaveBeenCalledTimes(2);
      expect(screen.getByText(L.reviewVendorWarning)).toBeTruthy();
      fireEvent.keyDown(document,{key:"Escape"});
    }
    expect(await pending).toBeUndefined();
    expect(close).toHaveBeenCalledExactlyOnceWith("grant");
    expect(copy).toHaveBeenCalledOnce();
    expect(uninstall).not.toHaveBeenCalled();
  } finally {
    close.mockRestore();copy.mockRestore();preview.mockRestore();uninstall.mockRestore();
  }
});

it.each(["zh","en"] as const)("keeps a committed export independent of a newer prompt in %s",async lang=>{
  const {exportFirst}=await import("../lib/saveCopy");
  const {getConfirm,requestConfirm,setConfirmChecked,settleConfirm}=await import("../lib/confirm");
  const {toast,getToasts}=await import("../lib/toast");
  const {waitFor}=await import("@testing-library/react");
  setLang(lang);toast.clear();
  const preview=vi.spyOn(api,"previewConfigExport").mockResolvedValue({id:"grant",name:"keys.xml",bytes:4});
  const close=vi.spyOn(api,"closeConfigExport").mockResolvedValue(undefined);
  const stop=vi.spyOn(api,"cancelCopy").mockResolvedValue(false);
  let finish!:()=>void;
  const save=vi.spyOn(api,"exportConfig").mockImplementation(()=>new Promise(resolve=>{
    finish=()=>resolve({folder:"D:\\Copy",items:[{name:"keys.xml",state:"saved"}]});
  }));
  const owner=new AbortController();
  try{
    const pending=exportFirst(app,{vendorReview:"review"},()=>true,owner.signal);
    await waitFor(()=>expect(getConfirm()?.checkbox).toBeTruthy());
    setConfirmChecked(true);settleConfirm(true);
    await waitFor(()=>expect(save).toHaveBeenCalledOnce());
    owner.abort();
    const other=requestConfirm({title:"Unrelated"});
    const id=getConfirm()?.id;
    finish();
    expect(await pending).toBe(false);
    expect(getConfirm()?.id).toBe(id);
    expect(getConfirm()?.title).toBe("Unrelated");
    const receipts=getToasts().filter(item=>item.sticky);
    expect(receipts).toHaveLength(1);
    expect(receipts[0]?.copies).toHaveLength(1);
    expect(receipts[0]?.message).toBe(t().copyExported);
    expect(receipts[0]?.action?.label).toBe(t().copyOpen);
    expect(save).toHaveBeenCalledOnce();
    expect(close).toHaveBeenCalledExactlyOnceWith("grant");
    expect(stop).toHaveBeenCalledOnce();
    settleConfirm(false);await other;
  }finally{
    settleConfirm(false);toast.clear();setLang("zh");
    for(const spy of [preview,save,close,stop])spy.mockRestore();
  }
});

for(const initial of ["zh","en"] as const){
  it.each(["escape","save","fail","result"])("localizes export after both asynchronous boundaries from "+initial+" (%s)",async mode=>{
    const {exportFirst}=await import("../lib/saveCopy");
    const {getConfirm,settleConfirm}=await import("../lib/confirm");
    setLang(initial);
    let ready!:()=>void;
    const preview=vi.spyOn(api,"previewConfigExport").mockImplementation(()=>new Promise(resolve=>{
      ready=()=>resolve({id:"copy-grant",name:"keys.xml",bytes:4});
    }));
    let finish!:()=>void;
    const save=vi.spyOn(api,"exportConfig").mockImplementation(()=>new Promise((resolve,reject)=>{
      finish=()=>mode==="fail"?reject(new Error("copy:write")):
        resolve({folder:"D:\\Copy",items:[{name:"keys.xml",state:"saved"}]});
    }));
    const close=vi.spyOn(api,"closeConfigExport").mockResolvedValue(undefined);
    const uninstall=vi.spyOn(api,"officialUninstall");
    try {
      render(<ConfirmHost/>);
      const job=exportFirst(app,{vendorReview:"review"},()=>true);
      if(mode!=="result")setLang(initial==="zh"?"en":"zh");
      await act(async()=>ready());
      expect(getConfirm()).toMatchObject({title:t().exportFirst,confirmLabel:t().copyChoose,cancelLabel:t().copyReturn});
      expect(getConfirm()?.message).toContain(t().exportHelp);
      expect(getConfirm()?.message).toContain(t().sourceHkcu);
      if(mode!=="escape"){
        fireEvent.click(screen.getByRole("checkbox"));
        await act(async()=>fireEvent.click(screen.getByText(t().copyChoose)));
        expect(save).toHaveBeenCalledExactlyOnceWith("copy-grant","keys.xml",expect.any(String));
        setLang(mode==="result"?(initial==="zh"?"en":"zh"):initial);
        await act(async()=>finish());
        expect(getConfirm()).toMatchObject({title:t().exportFirst,message:mode==="fail"?t().copyFailed:t().copyExported,
          confirmLabel:mode==="fail"?t().configAbandon:t().copyReturn,cancelLabel:t().cancel});
      }
      await act(async()=>fireEvent.keyDown(document,{key:"Escape"}));
      await job;
      expect(close).toHaveBeenCalledExactlyOnceWith("copy-grant");
      expect(save).toHaveBeenCalledTimes(mode==="escape"?0:1);
      expect(uninstall).not.toHaveBeenCalled();
    }finally{
      cleanup();settleConfirm(false);await Promise.resolve();await Promise.resolve();setLang("zh");
      for(const spy of [preview,save,close,uninstall])spy.mockRestore();
    }
  });
}

it.each([false,true])("keeps newer prompts during a joint vendor review (closed %s)",async closed=>{
  const {getConfirm,requestConfirm,settleConfirm}=await import("../lib/confirm");
  let finish!:()=>void;
  const job=confirmVendor(app,true,()=>new Promise(resolve=>{finish=()=>resolve(review);}),()=>true,["Original"]);
  const newer=requestConfirm({title:"New task"});
  const id=getConfirm()?.id;
  if(closed)settleConfirm(false);
  finish();await Promise.resolve();await Promise.resolve();
  const shown=getConfirm()?.id;
  settleConfirm(false);
  expect(await job).toBeUndefined();
  expect(await newer).toBe(false);
  expect(shown).toBe(closed?undefined:id);
});

it.each(["zh","en"] as const)("refreshes joint target labels when review returns in %s",async lang=>{
  const {getConfirm,settleConfirm}=await import("../lib/confirm");
  const path="C:\\Fixture\\Selected";
  setLang(lang==="en"?"zh":"en");
  let finish!:()=>void;
  const job=confirmVendor(app,true,()=>new Promise(resolve=>{finish=()=>resolve(review);}),()=>true,
    ()=>[t().rvDirectory+" · "+path]);
  try {
    setLang(lang);
    finish();await Promise.resolve();
    expect(getConfirm()?.targets).toEqual([t().rvDirectory+" · "+path]);
    expect(getConfirm()?.title).toBe(t().reviewVendorTitle);
    expect(JSON.stringify(getConfirm()?.sections)).toContain(t().reviewJointScope(1,true));
    settleConfirm(false);
    expect(await job).toBeUndefined();
  } finally {settleConfirm(false);setLang("zh");}
});
