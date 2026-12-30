// @vitest-environment jsdom
import "./spaceSession";
import {afterEach,expect,it,vi} from "vitest";
import {act,cleanup,fireEvent,render,screen} from "@testing-library/react";
import {api} from "../lib/api";
import {SpaceReview} from "../components/SpaceReview";
import {space, selectedBytes, byteLabel, processedLabel, type MeterBatch} from "../lib/spaceMeter";
import {reportSizes} from "../lib/reportSizes";
import {buildAuditJson} from "../lib/exportAuditReport";
import type {FullCleanupReport} from "../types";
import {t} from "../i18n";

const sample:MeterBatch={
  id:"batch", volume:"C:",observed:1798100000,bytes:"10737418240",visited:3,gaps:[],
  roots:["overview","cache","radar"].map((source,i)=>({source,path:i?"C:\\App\\Cache":"C:\\App",selectable:i===1})),
  groups:[{roots:[0],bytes:"7516192768"},{roots:[0,1,2],bytes:"3221225472"}],
};
afterEach(()=>{cleanup();space.clear();vi.restoreAllMocks();});

it("one review supplies all pages and a hundred changes do not rescan",async()=>{
  const read=vi.spyOn(api,"measureSpace").mockResolvedValue(sample);
  const view=render(<SpaceReview start/>);
  await act(async()=>{fireEvent.click(screen.getByText(t().meterStart));});
  expect(view.container.textContent).toContain("10 GiB");
  fireEvent.click(screen.getByText(new RegExp(t().meterSources)));
  const choice=screen.getByRole("checkbox");
  for(let i=0;i<101;i++)fireEvent.click(choice);
  expect(view.container.textContent).toContain("3 GiB");
  expect(view.container.textContent).toContain(t().netUnknown);
  view.unmount();
  render(<SpaceReview path={sample.roots[0]!.path}/>);
  expect(screen.getByRole("status").textContent).toContain("10 GiB");
  expect(read).toHaveBeenCalledOnce();
});

it("a write invalidates before its reply and a late read cannot repopulate the old batch",async()=>{
  let done!:(b:MeterBatch)=>void;
  const pending=space.read(()=>new Promise(resolve=>{done=resolve;}));
  const finish=space.write();
  expect(space.get().writing).toBe(true);
  done(sample);
  await pending;
  finish();
  expect(space.get().batch).toBeUndefined();
  expect(space.get().writing).toBe(false);
  await space.read(async()=>sample);
  expect(space.get().batch).toEqual(sample);
  const after=space.write();
  expect(space.get().batch).toBeUndefined();
  expect(space.get().last).toBe(sample.observed);
  after();
  expect(space.get().batch).toBeUndefined();
});

it("server groups are a logical union and old estimates and unavailable net values stay distinct",()=>{
  expect(selectedBytes(sample,new Set([0,1,2]))).toBe(3221225472n);
  expect(byteLabel(2n,false)).toBe("2 B");
  expect(byteLabel(0n,true)).toBe(t().reportSizeUnknown);
  const old={reclaimed_kb:12,item_details:[],errors:[]} as unknown as FullCleanupReport;
  const report={...old,processed:{logical_bytes:"2",partial:false,net_bytes:null,evidence:null}};
  expect(reportSizes(old)).toContain(t().oldEstimate);
  expect(reportSizes(report)).toContain(t().netUnknown);
  expect(reportSizes(report)).toContain("2 B");
  expect(buildAuditJson(report,0,null).report.processed).toEqual(report.processed);
  expect(processedLabel({...report.processed,net_bytes:"10"})).toContain(t().netUnknown);
});

it("an ignored descendant is reported without offering its parent as a selection",async()=>{
  const scoped:MeterBatch={...sample,gaps:[[1,"ignored"]],roots:sample.roots.map(row=>({...row,selectable:false}))};
  await space.read(async()=>scoped);
  render(<SpaceReview start/>);
  fireEvent.click(screen.getByText(new RegExp(t().meterSources)));
  expect(screen.getByText(new RegExp(t().meterIgnored))).toBeTruthy();
  expect(screen.queryByRole("checkbox")).toBeNull();
  expect(selectedBytes(scoped,new Set([1]))).toBe(0n);
});


it("does not reuse a measurement for an excluded drive, an unknown mount or a remount",async()=>{
  const batch={...sample,mount:"volume-c",roots:[...sample.roots,{path:"D:\\Cache",source:"tools",selectable:false}],gaps:[[3,"volume"]] as [number,string][]};
  await space.read(async()=>batch);
  const panel=(drive:string,mount:string|null)=><SpaceReview drive={drive} mount={mount}/>;
  const view=render(panel("C","volume-c"));
  expect(view.container.textContent).toContain("10 GiB");
  for(const [drive,mount] of [["D","volume-d"],["C",null],["C","new-c"]] as const){
    view.rerender(panel(drive,mount));
    expect(view.container.textContent).not.toContain("10 GiB");
    expect(view.container.textContent).toContain(t().meterOutside);
  }
});
it("renders signed free-byte changes separately from attribution and preserves them for audit",()=>{
  for (const [after,delta] of [["800","−200 B"],["1050","+50 B"],["1000","0 B"]] as const) {
    const p={logical_bytes:"2",partial:false,net_bytes:null,evidence:null,volume_changes:[{drive:"D",start:1,end:2,before:"1000",after}]};
    const report={item_details:[],errors:[],processed:p} as unknown as FullCleanupReport;
    expect(processedLabel(p)).toContain(t().netUnknown);
    expect(processedLabel(p)).toContain(delta);
    expect(processedLabel(p,true)).toContain(delta);
    expect(buildAuditJson(report,0,null).report.processed).toEqual(p);
  }
});
it("a vendor transition cancels an obsolete scan and retires the previous batch",async()=>{
  const {vendorChanged}=await import("../lib/pendingSources");
  await space.read(async()=>sample);
  vendorChanged();
  expect(space.get().batch).toBeUndefined();
  let finish!:(data:MeterBatch)=>void;
  let signal!:AbortSignal;
  const pending=space.read(s=>{signal=s;return new Promise(done=>{finish=done;});});
  vendorChanged();
  expect(signal.aborted).toBe(true);
  finish(sample);
  await pending;
  expect(space.get().batch).toBeUndefined();
});
it("describes estimates without promising reclaimable space in either language",async()=>{
  const {setLang}=await import("../i18n");
  try{
    for(const lang of ["zh","en"] as const) {
      setLang(lang);
      expect(t().conclusionSpace("5 KiB")).not.toMatch(/释放|freed/i);
      expect(t().regenDone(2,"5 KiB")).toContain(t().netUnknown);
      expect(t().regenReclaimedUnknown(1)).toContain(t().netUnknown);
    }
  } finally {setLang("zh");}
});


it("keeps overlapping vendor observations independent until late success or lost authority",async()=>{
  const {observeVendor}=await import("../lib/uninstallFeedback");
  const {toast}=await import("../lib/toast");
  type Reply=Awaited<ReturnType<typeof api.inspectCleanupRequest>>;
  const ops=new Map<number,(reply:Reply)=>void>();
  const watcher=vi.spyOn(api,"inspectCleanupRequest").mockImplementation(id=>new Promise(done=>{ops.set(id,done);}));
  const result=vi.fn();
  const unknown=vi.fn();
  const app={name:"fixture"} as Parameters<typeof observeVendor>[0];
  try{
    observeVendor(app,17,result);
    observeVendor(app,18,result,unknown);
    expect(space.get().writing).toBe(true);
    const read=vi.fn(async()=>sample);
    await space.read(read);
    expect(read).not.toHaveBeenCalled();
    ops.get(17)!({operation_id:17,report:null,late:{ok:true,had_command:true,message:"done"}});
    await vi.waitFor(()=>expect(result).toHaveBeenCalledOnce());
    expect(space.get().writing).toBe(true);
    ops.get(18)!({operation_id:19,report:null,late:null});
    await vi.waitFor(()=>expect(unknown).toHaveBeenCalledOnce());
    expect(space.get().writing).toBe(false);
    await space.read(read);
    expect(read).toHaveBeenCalledOnce();
    expect(watcher).toHaveBeenCalledTimes(2);
  } finally {toast.clear();}
});


it("a changing identity marks every affected root but leaves an unrelated zero exact",async()=>{
  const scoped:MeterBatch={...sample,bytes:"3",groups:[{roots:[0],bytes:"3"}],gaps:[[null,"changed"],[0,"changed"],[1,"changed"]]};
  await space.read(async()=>scoped);
  const view=render(<SpaceReview start/>);
  fireEvent.click(screen.getByText(new RegExp(t().meterSources)));
  const labels=Array.from(view.container.querySelectorAll("label"),node=>node.textContent);
  expect(labels[0]).toContain("≥ 3 B");
  expect(labels[1]).toContain(t().reportSizeUnknown);
  expect(labels[2]).toContain("0 B");
  expect(labels[2]).not.toContain(t().meterChanged);
});

it("keeps an unconfirmed vendor separate from live writers, clears stale reads and survives a panel reopen",async()=>{
  const {space:meter}=await import("../lib/spaceMeter");
  const read=vi.fn(async()=>sample);
  let late!:(result:MeterBatch)=>void;
  const earlier=meter.read(()=>new Promise(resolve=>{late=resolve;}));
  const first=meter.write(),second=meter.write();
  meter.vendorUnconfirmed();
  first();
  expect(meter.get().writing).toBe(true);
  late(sample);await earlier;
  second();
  expect(meter.get()).toMatchObject({unresolved:true,writing:false,reading:false});
  const page=render(<SpaceReview start/>);
  expect(screen.getByRole("status").textContent).toContain(t().vendorUnavailable);
  expect(screen.getByText<HTMLButtonElement>(t().meterStart).disabled).toBe(true);
  page.unmount();
  meter.clear();meter.invalidate();
  await meter.read(read);
  expect(read).not.toHaveBeenCalled();
  expect(meter.get().batch).toBeUndefined();
  render(<SpaceReview start/>);
  expect(screen.getByRole("status").textContent).toContain(t().netUnknown);
});
