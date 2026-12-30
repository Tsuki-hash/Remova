import type {FullCleanupReport,InstalledApp,OfficialUninstallResult} from "../types";

import {vendorChanged} from "./pendingSources";
import {installIdentity} from "./batchSelection";

export type Reply={operation_id:number;report:FullCleanupReport|null;late:OfficialUninstallResult|null};
type Result="terminal"|"expired"|"unknown";

// The operation may still be changing files after its observer fails.
// Only the two live observation states promise a later result.
export const unavailable = "vendor:unavailable";
export function watching(message?:string,status?:FullCleanupReport["uninstall_status"]) {
  return message!==unavailable && (message==="vendor:timeout" || message==="vendor:wait" || status==="observing");
}
export function observationUnavailable(reply?:Reply){
  return reply?.late?.message===unavailable || reply?.report?.uninstall_message===unavailable;
}

// The native ledger retains 512 operations. A lost reply and a batch row
// may both observe one terminal result, even on separate reads. Retain only
// the process-local operation numbers, never an application's identity.
const announced=new Set<number>();
export function vendorTerminal(id:number) {
  if(announced.has(id))return;
  if(announced.size>=512)announced.delete(announced.values().next().value!);
  announced.add(id);
  vendorChanged();
}

// A row may become hidden while the user is already checking it. Share
// only an in-flight read of that exact operation and installation.
const reads=new Map<string,Promise<Reply>>();
export function readOperation(id:number,app:InstalledApp,start:()=>Promise<Reply>){
  const key=id+"-"+installIdentity(app);
  const pending=reads.get(key);
  if(pending)return pending;
  const next=start().finally(()=>reads.delete(key));
  reads.set(key,next);
  return next;
}

// Read only the operation that was actually submitted. Cancellation of the
// inspection never cancels or replays any native write.
export function followOperation(id:number, read:()=>Promise<Reply>,
  finish:(result:Result,reply?:Reply)=>void, onReport?:(report:FullCleanupReport)=>void){
  let active=true;
  let delay=750;
  let failures=0;
  let reported=false;
  let timer:ReturnType<typeof setTimeout>|undefined;
  const inspect=async()=>{
    let reply:Reply|undefined;
    try {
      reply=await read();
      if(!reply){if(active)finish("unknown");return;}
      failures=0;
    }catch(error){
      if(!active)return;
      const expired=(error instanceof Error?error.message:error)==="batch:expired";
      if(expired || ++failures>=3){finish(expired?"expired":"unknown");return;}
    }
    if(!active)return;
    if(reply){
      if(reply.operation_id!==id){finish("unknown");return;}
      const report=reply.report;
      if(report && !reported){reported=true;onReport?.(report);}
      if(reply.late || (report && !watching(report.uninstall_message,report.uninstall_status))){
        finish("terminal",reply);
        return;
      }
    }
    timer=setTimeout(()=>void inspect(),delay);
    delay=Math.min(5000,delay*2);
  };
  void inspect();
  return ()=>{active=false;clearTimeout(timer);};
}
