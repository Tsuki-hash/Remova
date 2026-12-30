// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { FullCleanupReport, RegistryCheckResult } from "../types";
import { t } from "../i18n";
import { ResultReview } from "../components/ResultReview";
import { api } from "../lib/api";
import { auditEvidence, cancelReview, retainObservedReview, reviewRegistry, reviewStore, verifyReport } from "../lib/resultReview";
import { buildAuditJson, buildAuditMarkdown } from "../lib/exportAuditReport";
const report = (id="private-receipt", count=8) => ({
  report_id:id,app_name:"Fixture",deleted:count,failed:0,skipped:3,delayed:1,errors:[],backup_dir:"",
  uninstall_ok:false,uninstall_message:"skipped", dry_run:false, restore_point_ok:false, restore_point_msg:"",
  aborted:false, item_details:Array.from({length:count+4},(_,i)=>({
    path:"C:\\Users\\Hidden\\file"+i, kind:"file",message:"",status:i<count ? "deleted" : i===count ? "delayed" : "skipped",
  })),
} satisfies FullCleanupReport);
beforeEach(()=>{
  vi.spyOn(api,"beginAssociationScan").mockResolvedValue(77);
  vi.spyOn(api,"cancelAssociationScan").mockResolvedValue(true);
});
afterEach(()=>{cleanup();vi.restoreAllMocks();});
it("checks actual deletions, retries a single unknown and freezes both export formats",async()=>{
  const r=report();
  const write=vi.spyOn(api,"fullCleanup");
  const read=vi.spyOn(api,"verifyCleanupReport").mockImplementationOnce(async (_,rows)=>rows.map(row=>({
    row,state:row<6 ? "removed" as const : row===6 ? "present" as const : "unknown" as const,
  }))).mockResolvedValueOnce([{row:7,state:"removed"}]);
  render(<ResultReview report={r}/>);
  await screen.findByText(t().rvFailedOnly);
  expect(read).toHaveBeenCalledWith(r.report_id,[0,1,2,3,4,5,6,7],77);
  const evidence=auditEvidence(r);
  expect(evidence).toMatchObject({phase:"partial",round:1,removed:6,present:1,unknown:1});
  fireEvent.click(screen.getByText(t().rvFailedOnly));
  await screen.findByText(t().rvAgain);
  expect(read).toHaveBeenLastCalledWith(r.report_id,[7],77);
  expect(write).not.toHaveBeenCalled();
  expect(auditEvidence(r)).toMatchObject({phase:"complete",round:1,removed:7,present:1,unknown:0});
  const options={evidence,capturedAt:"2030-01-01T00:00:00.000Z"};
  const json=buildAuditJson(r,0,null,options);
  expect(json.verification).toEqual(evidence);
  const md=buildAuditMarkdown(r,0,null,options);
  expect(md).toContain(json.exported_at);
  expect(md).toContain("Removed 6 · Present 1 · Unknown 1");
  expect(JSON.stringify(json)+md).not.toMatch(/Hidden|private-receipt/);
});
it("never turns lost responses or cancellation into absence",async()=>{
  const r=report("first",65);
  const read=vi.spyOn(api,"verifyCleanupReport").mockRejectedValueOnce("offline");
  await verifyReport(r);
  expect(auditEvidence(r)).toMatchObject({phase:"failed",unknown:65});
  read.mockImplementationOnce(async (_,ids)=>ids.map(row=>({row,state:"removed" as const})))
    .mockImplementationOnce(async ()=>{cancelReview(r);return [{row:64,state:"removed"}];});
  await verifyReport(r,true);
  expect(auditEvidence(r)).toMatchObject({phase:"cancelled",removed:64,unknown:1});
  read.mockRejectedValueOnce("review:expired");
  await verifyReport(r,true);
  expect(auditEvidence(r)).toMatchObject({phase:"expired",removed:64});
  expect(auditEvidence(report("",8)).phase).toBe("legacy");
  expect(auditEvidence(report("none",0)).phase).toBe("empty");
});
it("ignores an old response in a new panel and distinguishes stable nonempty from empty",async()=>{
  const first=report("first",1);
  const second=report("second",1);
  let resolve!: (r:{row:number;state:"removed"}[])=>void;
  const read=vi.spyOn(api,"verifyCleanupReport").mockReturnValueOnce(new Promise(finish=>{resolve=finish;}))
    .mockResolvedValue([{row:0,state:"present"}]);
  const view=render(<ResultReview report={first}/>);
  await waitFor(()=>expect(read).toHaveBeenCalledOnce());
  view.rerender(<ResultReview report={second}/>);
  await screen.findByText(t().rvAgain);
  await act(async()=>{resolve([{row:0,state:"removed"}]);});
  fireEvent.click(screen.getByText(t().rvAgain));
  await screen.findByText(t().rvStable);
  expect(reviewStore(second).value.results[0]).toBe("present");
  read.mockResolvedValue([{row:0,state:"removed"}]);
  fireEvent.click(screen.getByText(t().rvAgain));
  await screen.findByText(t().rvChanged);
  fireEvent.click(screen.getByText(t().rvAgain));
  await screen.findByText(t().rvEmpty);
});
it("rechecks a failed registry view alone, preserving earlier hits", async()=>{
  const r=report();
  const first:RegistryCheckResult={scanned:6,hits:[{key:"A\\Demo",name:"Demo",detail:"top_level"}],timed_out:false,truncated:false,
    sources:["A","B","C"].map(root=>({root,scanned:2,state:root==="B"?"failed":"complete"}))};
  const verify=vi.spyOn(api,"reviewRegistrySources").mockResolvedValueOnce(first).mockResolvedValueOnce({
    ...first,hits:[],scanned:4,sources:[{root:"B",scanned:4,state:"complete"}],
  });
  await reviewRegistry(r);
  expect(auditEvidence(r).registry.phase).toBe("partial");
  await reviewRegistry(r,true);
  expect(verify).toHaveBeenLastCalledWith(r.report_id,["B"],77);
  expect(auditEvidence(r).registry).toMatchObject({phase:"complete",hits:1,round:1});
  expect(reviewStore(r).value.deep?.scanned).toBe(8);
});

it("keeps completed sources when a targeted retry is cancelled", async()=>{
  const r=report("retry",0);
  const first:RegistryCheckResult={scanned:8,timed_out:false,truncated:false,hits:[{key:"A\\Demo",name:"Demo",detail:"top_level"}],
    sources:["A","B","C"].map(root=>({root,scanned:root==="B"?0:4,state:root==="B"?"failed":"complete"}))};
  const read=vi.spyOn(api,"reviewRegistrySources").mockResolvedValueOnce(first).mockImplementationOnce(async()=>{
    cancelReview(r,true);throw new Error("scan:cancelled");
  }).mockResolvedValueOnce({...first,scanned:4,hits:[],sources:[{root:"B",scanned:4,state:"complete"}]});
  render(<ResultReview report={r} deep/>);
  fireEvent.click(screen.getByText(t().deepRegistryCheck));
  fireEvent.click(await screen.findByText(t().rvFailedOnly));
  await waitFor(()=>expect(auditEvidence(r).registry.phase).toBe("cancelled"));
  expect(auditEvidence(r).registry.hits).toBe(1);
  fireEvent.click(screen.getByText(t().rvFailedOnly));
  await waitFor(()=>expect(auditEvidence(r).registry.phase).toBe("complete"));
  expect(read.mock.calls.map(call=>call[1])).toEqual([[],["B"],["B"]]);
  expect(auditEvidence(r).registry).toMatchObject({hits:1,round:1});
});

it.each([41,80,300,500,2000])("preserves tail results without mounting a collapsed report of %i rows",async count=>{
  const r=report("pages",count);
  vi.spyOn(api,"verifyCleanupReport").mockImplementation(async(_,ids)=>ids.map(row=>({
    row,state:row===count-1?"unknown" as const:row===count-2?"present" as const:"removed" as const,
  })));
  const {container}=render(<ResultReview report={r}/>);
  await screen.findByText(t().rvFailedOnly);
  expect(container.querySelectorAll("li")).toHaveLength(0);
  const summary=container.querySelector("summary")!;
  fireEvent.click(summary);
  await waitFor(()=>expect(container.querySelectorAll("li")).toHaveLength(Math.min(64,count)));
  for(let offset=64;offset<count;offset+=64)fireEvent.click(screen.getByText(t().vectorsNextPage));
  const last=container.querySelectorAll("li");
  expect(last.length).toBeLessThanOrEqual(64);
  expect(last[last.length-1]!.textContent).toContain(t().rvUnknown);
  expect(last[last.length-1]!.textContent).toContain("file"+(count-1));
  expect(last[last.length-2]!.textContent).toContain(t().verifyStillPresent);
  expect(auditEvidence(r)).toMatchObject({removed:count-2,present:1,unknown:1});
  fireEvent.click(summary);
  await waitFor(()=>expect(container.querySelectorAll("li")).toHaveLength(0));
});

it("retains hits in a failing view until a complete read replaces that view",async()=>{
  const r=report();
  const source=(root:string,state:"complete"|"failed"|"timeout"|"truncated")=>({root,state,scanned:1});
  const hit={key:"B\\Demo",name:"Demo",detail:"top_level"};
  const first={scanned:3,timed_out:false,truncated:false,hits:[hit],
    sources:[source("A","complete"),source("B","failed"),source("C","complete")]};
  const reader=vi.spyOn(api,"reviewRegistrySources").mockResolvedValueOnce(first);
  await reviewRegistry(r);
  for(const state of ["failed","timeout","truncated","complete"] as const) {
    reader.mockResolvedValueOnce({...first,sources:[source("B",state)],
      hits:state==="truncated"?[{...hit,key:"B\\DEMO"}]:[]});
    await reviewRegistry(r,true);
    expect(auditEvidence(r).registry).toMatchObject({hits:state==="complete"?0:1,round:1});
    expect(reader.mock.calls.at(-1)?.[1]).toEqual(["B"]);
  }
});

it("keeps an earlier empty read marked until a new full registry check finishes", async()=>{
  const prior={...report(),app_key:"current"};
  const observed={...prior,uninstall_ok:true};
  const empty:RegistryCheckResult={scanned:3,hits:[],timed_out:false,truncated:false,
    sources:["A","B","C"].map(root=>({root,scanned:1,state:"complete"}))};
  let finish!:(r:RegistryCheckResult)=>void;
  const read=vi.spyOn(api,"reviewRegistrySources").mockReturnValueOnce(new Promise(resolve=>{finish=resolve;}))
    .mockResolvedValueOnce(empty);
  const pending=reviewRegistry(prior);
  await vi.waitFor(()=>expect(read).toHaveBeenCalledOnce());
  retainObservedReview(prior,observed);
  finish(empty);
  await pending;
  expect(auditEvidence(observed).registry).toMatchObject({before_exit:true,hits:0,phase:"complete"});
  await reviewRegistry(observed);
  expect(auditEvidence(observed).registry).toMatchObject({before_exit:false,round:2});
  const duplicate = {...observed};
  retainObservedReview(prior,duplicate);
  expect(auditEvidence(duplicate).registry).toMatchObject({before_exit:false,round:2});
});

it.each([false,true])("coalesces repeated review stops and a late worker completion (%s)",async deep=>{
  const r=report();
  const write=vi.spyOn(api,"fullCleanup");
  let finish!:()=>void;
  vi.mocked(api.cancelAssociationScan).mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve(true);}));
  const interrupt=async()=>{
    cancelReview(r,deep);cancelReview(r,deep);
    throw new Error("scan:cancelled");
  };
  vi.spyOn(api,"verifyCleanupReport").mockImplementation(interrupt);
  vi.spyOn(api,"reviewRegistrySources").mockImplementation(interrupt);
  if(deep)await reviewRegistry(r);else await verifyReport(r);
  finish();
  await Promise.resolve();
  expect(api.cancelAssociationScan).toHaveBeenCalledExactlyOnceWith(77);
  expect(write).not.toHaveBeenCalled();
});
