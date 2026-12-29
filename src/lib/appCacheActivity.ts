import {api} from "./api";
import type {CacheReport} from "./appCaches";

type Snapshot={owner:string;phase:"running"|"stopping"|"finishing"|"settled";report?:CacheReport;error?:string;stopFailed?:boolean};
const listeners=new Set<()=>void>();
let snapshot:Snapshot|undefined;
// Settled results live until that installation is scanned again. An
// unrelated scan must not discard a missed reply or history warning.
const settled=new Map<string,Snapshot>();
let token:string|undefined;
let stopping:Snapshot|undefined;
function update(value?:Snapshot){
  if(value?.phase==="settled"){
    settled.set(value.owner,value);
    snapshot=undefined;
  }else snapshot=value;
  for(const notify of listeners)notify();
}

// A dispatched operation belongs to the installation even if its detail
// panel is remounted. Never persist the token or replay a previous request.
export const cacheActivity={
  get:()=>snapshot,
  result:(owner:string)=>settled.get(owner),
  subscribe(this:void,fn:()=>void){listeners.add(fn);return ()=>{listeners.delete(fn);};},
  clear(this:void,owner?:string){
    if(owner===undefined)settled.clear();
    else settled.delete(owner);
    for(const notify of listeners)notify();
  },
  async run(owner:string,id:string,selected:string[],backup:boolean){
    if(token!==undefined)throw new Error("cache:busy");
    token=id;
    settled.delete(owner);
    update({owner,phase:"running"});
    try{
      const report=await api.cleanAppCache(id,selected,backup);
      update({owner,phase:"settled",report});
    }catch(reason){
      // Only admission failures prove that no deletion started. In
      // particular cache:unknown can also be a worker failure after a write.
      const code=reason instanceof Error ? reason.message : reason;
      const denied=code==="cache:busy" || code==="cache:stale";
      update({owner,phase:"settled",error:denied?code:"cache:uncertain"});
    }finally{token=undefined;}
  },
  async stop(owner:string){
    const id=token;
    const job=snapshot;
    if(id===undefined || job?.owner!==owner || job.phase!=="running" || stopping===job)return;
    stopping=job;
    try{
      const accepted=await api.stopAppCache(id);
      if(snapshot===job)update({owner,phase:accepted?"stopping":"finishing"});
    }catch{
      if(snapshot===job)update({...job,stopFailed:true});
    }finally{
      if(stopping===job)stopping=undefined;
    }
  },
};
