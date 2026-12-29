import { t } from "../i18n";

export type Processed = {
  logical_bytes:string; partial:boolean; net_bytes:string|null;
  evidence: {volume:string;start:number;end:number}|null;
};
export type MeterBatch={
  id:string; volume:string; observed:number; visited:number; bytes:string;
  roots:{path:string;source:string;selectable:boolean}[];
  groups:{roots:number[];bytes:string}[];
  gaps:[number|null,string][];
};

export function byteLabel(n:bigint,partial:boolean) {
  if (!n && partial) return t().reportSizeUnknown;
  const units=["B","KiB","MiB","GiB","TiB","PiB"];
  let unit=0,scale=1n;
  while (unit+1<units.length && n>=scale*1024n) {unit++;scale*=1024n;}
  const decimal=(n*10n/scale)%10n;
  return (partial?"≥ ":"")+String(n/scale)+(decimal?"."+String(decimal):"")+" "+units[unit];
}
export function selectedBytes(batch:MeterBatch,selection:ReadonlySet<number>){
  return batch.groups.reduce((sum,group)=>sum+(group.roots.some(i=>selection.has(i) && batch.roots[i]?.selectable)
    ? BigInt(group.bytes) : 0n),0n);
}
export function processedLabel(p:Processed,markdown=false){
  const L=t();
  const label=(value:string,partial:boolean) => /^\d{1,39}$/.test(value) ? byteLabel(BigInt(value),partial) : L.reportSizeUnknown;
  const net=p.net_bytes!=null && !p.partial && p.evidence?.volume && p.evidence.end>p.evidence.start
    ? (markdown?"Net freed":L.meterNet)+" "+label(p.net_bytes,false)
    : markdown?"Net space freed not verified":L.netUnknown;
  return (markdown?"Logical data processed":L.meterLogical)+" "+label(p.logical_bytes,p.partial)+" · "+net;
}

type Snapshot={batch?:MeterBatch; selected:ReadonlySet<number>; last?:number; reading:boolean; writing:boolean; failed:boolean};
const empty=():Snapshot=>({selected:new Set(),reading:false,writing:false,failed:false});
const listeners=new Set<()=>void>();
let state=empty();
let reader:AbortController|undefined;
let changes=0,writers=0;
const update=(next:Snapshot)=>{state=next;for(const fn of listeners)fn();};
function reset(){
  const active=reader;
  reader=undefined;
  active?.abort();
}
// Only the compact membership groups outlive a panel. The native identity
// map is dropped as soon as the scan returns. Never accumulate observations.
export const space={
  subscribe(this:void,fn:()=>void){listeners.add(fn);return ()=>{listeners.delete(fn);};},
  get:()=>state,
  revision:()=>changes,
  write(){
    const last=state.batch?.observed ?? state.last;
    writers++; changes++;
    reset();
    update({...empty(),last,writing:true});
    let done=false;
    return ()=>{
      if(done)return;
      done=true;
      if(--writers===0){changes++;update({...state,writing:false});}
    };
  },
  clear(this:void){reset();update({...empty(),writing:writers>0});},
  toggle(i:number){
    if(!state.batch?.roots[i]?.selectable)return;
    const selected=new Set(state.selected);
    if(selected.has(i))selected.delete(i);else selected.add(i);
    update({...state,selected});
  },
  async read(start:(signal:AbortSignal)=>Promise<MeterBatch>){
    if(writers||reader)return;
    const request=new AbortController();
    reader=request;
    const revision=changes;
    update({...empty(),reading:true,last:state.batch?.observed??state.last});
    try {
      const batch=await start(request.signal);
      if(reader===request && revision===changes)update({...empty(),batch});
    }catch{
      if(reader===request && !request.signal.aborted)update({...state,reading:false,failed:true});
    }finally{
      if(reader===request)reader=undefined;
    }
  }
};
