import {api} from "./api";
import type {CacheReport} from "./appCaches";

type Snapshot={owner:string;phase:"running"|"stopping"|"finishing"|"settled";report?:CacheReport;error?:string};
const listeners=new Set<()=>void>();
let snapshot:Snapshot|undefined;
let token:string|undefined;
function update(value?:Snapshot){
  snapshot=value;
  for(const notify of listeners)notify();
}

// A dispatched operation belongs to the installation even if its detail
// panel is remounted. Never persist the token or replay a previous request.
export const cacheActivity={
  get:()=>snapshot,
  subscribe(this:void,fn:()=>void){listeners.add(fn);return ()=>{listeners.delete(fn);};},
  clear(this:void){
    if(snapshot?.phase==="settled")update();
  },
  async run(owner:string,id:string,selected:string[],backup:boolean){
    if(token!==undefined)throw new Error("cache:busy");
    token=id;
    update({owner,phase:"running"});
    try{
      const report=await api.cleanAppCache(id,selected,backup);
      update({owner,phase:"settled",report});
    }catch(reason){
      update({owner,phase:"settled",error:typeof reason==="string"&&reason.startsWith("cache:")?reason:"cache:uncertain"});
    }finally{token=undefined;}
  },
  async stop(owner:string){
    const id=token;
    if(id===undefined||snapshot?.owner!==owner||snapshot.phase!=="running")return;
    const accepted=await api.stopAppCache(id).catch(()=>null);
    if(token===id&&accepted!==null)update({owner,phase:accepted?"stopping":"finishing"});
  },
};
