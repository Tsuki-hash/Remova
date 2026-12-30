import { t } from "../i18n";

export type VolumeChange={drive:string;start:number;end:number;before:string;after:string};
export type Processed = {
  volume_changes?:VolumeChange[];
  logical_bytes:string; partial:boolean; net_bytes:string|null;
  evidence: {volume:string;start:number;end:number}|null;
};
export type MeterBatch={
  id:string; volume:string; mount?:string|null; observed:number; visited:number; bytes:string;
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
export function volumeLabel(changes?:VolumeChange[],markdown=false) {
  const parts=changes?.flatMap(row=>{
    if(!/^[A-Z]$/.test(row.drive) || !Number.isSafeInteger(row.start) || !Number.isSafeInteger(row.end)
      || row.end<row.start || ![row.before,row.after].every(n=>/^\d{1,20}$/.test(n))) return [];
    const delta=BigInt(row.after)-BigInt(row.before);
    const size=(delta<0n?"−":delta>0n?"+":"")+byteLabel(delta<0n?-delta:delta,false);
    return [row.drive+": "+size];
  });
  return parts?.length ? " · "+(markdown?"Volume free space change":t().volumeChange)+" "+parts.join(", ") : "";
}
export function processedLabel(p:Processed,markdown=false){
  const L=t();
  const label=(value:string,partial:boolean) => /^\d{1,39}$/.test(value) ? byteLabel(BigInt(value),partial) : L.reportSizeUnknown;
  const net=p.net_bytes!=null && !p.partial && p.evidence?.volume && p.evidence.end>p.evidence.start
    ? (markdown?"Net freed":L.meterNet)+" "+label(p.net_bytes,false)
    : markdown?"Net space freed not verified":L.netUnknown;
  return (markdown?"Logical data processed":L.meterLogical)+" "+label(p.logical_bytes,p.partial)+" · "+net+volumeLabel(p.volume_changes,markdown);
}

type Snapshot={batch?:MeterBatch; selected:ReadonlySet<number>; last?:number; reading:boolean; writing:boolean; unresolved:boolean; failed:boolean};
export function createSpaceSession(){
  // A lost vendor handle cannot produce a reliable exit in this session.
  // Retiring the poll and ordinary write leases must not clear this state.
  let unresolved=false;
  const empty=():Snapshot=>({selected:new Set(),reading:false,writing:false,failed:false,unresolved});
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
  const space={
    paused:()=>unresolved || writers>0,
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
    vendorUnconfirmed(){
      if(unresolved)return;
      unresolved=true;
      space.invalidate();
    },
    invalidate(){
      changes++;
      reset();
      update({...empty(),last:state.batch?.observed ?? state.last,writing:writers>0});
    },
    clear(this:void){reset();update({...empty(),writing:writers>0});},
    toggle(i:number){
      if(!state.batch?.roots[i]?.selectable)return;
      const selected=new Set(state.selected);
      if(selected.has(i))selected.delete(i);else selected.add(i);
      update({...state,selected});
    },
    async read(start:(signal:AbortSignal)=>Promise<MeterBatch>){
      if(space.paused()||reader)return;
      const request=new AbortController();
      reader=request;
      const revision=changes;
      update({...empty(),reading:true,last:state.batch?.observed??state.last});
      try {
        const batch=await start(request.signal);
        if(reader===request && revision===changes)update({...empty(),batch});
      }catch(error){
        if((error instanceof Error?error.message:error)==="vendor:unavailable")space.vendorUnconfirmed();
        if(reader===request && !request.signal.aborted)update({...state,reading:false,failed:true});
      }finally{
        if(reader===request)reader=undefined;
      }
    }
  };
  return space;
}

export const space=createSpaceSession();
