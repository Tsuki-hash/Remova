import {useSyncExternalStore} from "react";
import {t} from "../i18n";
import {api} from "../lib/api";
import {space,selectedBytes,byteLabel} from "../lib/spaceMeter";
import {cssStyles as css} from "../styles";

const pathKey=(raw:string)=>raw.replaceAll("/","\\").replace(/\\+$/,"").toLowerCase();

export function SpaceReview({start=false,path,drive,mount}:{start?:boolean;path?:string;drive?:string;mount?:string|null}){
  const L=t();
  const {batch,selected,reading,writing,unresolved,failed,last}=useSyncExternalStore(space.subscribe,space.get);
  if(!start && !batch)return null;
  const time=(value:number)=>new Date(value*1000).toLocaleString();
  const sources:Record<string,string>={radar:L.diskRadarTitle,overview:L.diskOverviewTitle,cache:L.spaceRegen,tools:L.spaceCacheHint};
  const reason:Record<string,string>={budget:L.meterBudget,unreadable:L.meterUnavailable,link:L.meterLink,
    volume:L.meterVolume,changed:L.meterChanged,sources:L.meterIncomplete,ignored:L.meterIgnored};
  const partial=!!batch?.gaps.length;
  const status=unresolved?L.vendorUnavailable+" "+L.netUnknown:writing?L.meterPending:reading?L.loadingGeneric:failed?L.meterFailure:last?L.meterRefresh:null;
  const focus=batch?.roots.flatMap((row,i)=>path!==undefined && pathKey(row.path)===pathKey(path)?[i]:[]);
  const different=drive!==undefined && (!mount || !batch?.mount || mount!==batch.mount);
  const summary=batch && (path===undefined ? BigInt(batch.bytes) : batch.groups.reduce((sum,g)=>
    sum+(g.roots.some(i=>focus?.includes(i))?BigInt(g.bytes):0n),0n));
  return <section style={{marginBlock:10,fontSize:13}} aria-label={L.meterSummary}>
    {start && <div style={{display:"flex",gap:8,alignItems:"center",flexWrap:"wrap"}}>
      <button type="button" style={css.btnGhost} disabled={writing||unresolved}
        onClick={()=>reading?space.clear():void space.read(api.measureSpace)}>
        {reading?L.cancelScan:L.meterStart}
      </button>
      {batch && <button type="button" style={css.btnGhost} onClick={space.clear}>{L.cancel}</button>}
      {status && <span role="status" style={css.muted}>{last ? time(last)+" · ":""}{status}</span>}
    </div>}
    {batch && <div style={{padding:"10px 12px",marginTop:8,borderRadius:10,background:"var(--surface-2)",lineHeight:1.65}}>
      <div style={css.muted}>{L.meterSummary} · {time(batch.observed)} · {batch.volume}</div>
      {different || (path!==undefined && !focus?.length) ? <span>{L.meterOutside}</span> :
      <>
        <div role="status" style={{display:"flex",gap:"4px 18px",flexWrap:"wrap"}}>
          <strong>{L.meterMeasured} {byteLabel(summary!,partial)}</strong>
          {path===undefined && <span>{L.meterEstimate} {byteLabel(selectedBytes(batch,selected),partial && !!selected.size)}</span>}
          <span>{L.netUnknown}</span>
        </div>
        <details>
          <summary style={{cursor:"pointer"}}>{L.meterSources} · {batch.roots.length}{partial?" · "+L.meterIncomplete:""}</summary>
          <p style={css.muted}>{L.meterHelp}</p>
          {batch.gaps.filter(([index])=>index===null).map(([,why])=><div key={why}>{reason[why]}</div>)}
          <div style={{maxHeight:240,overflow:"auto"}} tabIndex={0}>
            {batch.roots.map((row,i)=>{
              if(path!==undefined && !focus?.includes(i))return null;
              const covered=batch.groups.filter(g=>g.roots.includes(i));
              const gaps=batch.gaps.filter(([id])=>id===i);
              const size=covered.reduce((n,g)=>n+BigInt(g.bytes),0n);
              const overlap=new Set(covered.flatMap(g=>g.roots).filter(n=>n!==i).map(n=>sources[batch.roots[n]!.source]));
              return <label key={i} style={{display:"block",padding:"6px 0",borderTop:"1px solid var(--border)"}}>
                {start && row.selectable && <input type="checkbox" checked={selected.has(i)} onChange={()=>space.toggle(i)}/>}
                <bdi style={css.exactTarget}>{row.path}</bdi> · {byteLabel(size,!!gaps.length)}
                <div style={css.muted}>{sources[row.source]}{overlap.size>0 && " · "+L.meterOverlap+" · "+[...overlap].join(", ")}
                  {gaps.map(([,why])=>" · "+reason[why])}</div>
              </label>;
            })}
          </div>
        </details>
      </>}
    </div>}
  </section>;
}
