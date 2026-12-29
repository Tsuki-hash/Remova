// @vitest-environment jsdom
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
