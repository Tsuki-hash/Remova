import {useLayoutEffect,useRef,useState} from "react";
import {useResultPages} from "./ResultPages";
import {cssStyles as css} from "../styles";
import {t} from "../i18n";
import type {ShellAssocScanResult} from "../types";

const PAGE=36;
const priority:Record<string,number>={conflict:0,unknown:1,missing:2,used:3,present:4};
export function AssociationResults({result,retry,pending}:{result:ShellAssocScanResult;retry:React.MouseEventHandler<HTMLButtonElement>;pending:boolean}){
  const L=t();
  const [expanded,setExpanded]=useState(false);
  const {list,pageKey,controls,start}=useResultPages(result.details?.length??0,PAGE);
  const button=useRef<HTMLButtonElement>(null);
  const panel=useRef<HTMLDivElement>(null);
  const close=()=>{setExpanded(false);button.current?.focus();};
  useLayoutEffect(()=>{if(expanded)panel.current?.focus();},[expanded]);
  const counts=result.counts;
  if(!counts)return null;
  const labels:Record<string,string>={missing:L.assocMissing,unknown:L.assocUnknown,conflict:L.assocConflict,
    present:L.assocPresent,used:L.assocUsed,applications:L.assocApplications,url_protocol:L.assocProtocols,
    classes:L.assocClass,com:"COM",compat_store:L.assocCompat,open_command:L.assocCommands,
    service:L.assocService,host:L.assocHost,remote:L.assocRemote,variable:L.assocVariable,ambiguous:L.assocAmbiguous,
    installations:L.healthRecord,changed:L.healthChanged,denied:L.healthDenied,invalid:L.healthInvalid,unreadable:L.healthReadFailed,incomplete:L.assocUnfinished,timeout:L.assocTimeout,
    limit:L.assocLimit,cancelled:L.cancelScan,HKCU:L.assocView64,HKCU32:L.assocView32,HKLM64:L.assocMachine64,HKLM32:L.assocMachine32};
  const details=[...result.details??[]].sort((a,b)=>(priority[a.status]??9)-(priority[b.status]??9));
  const sharedMissing=result.sources?.reduce((total,source)=>total+(source.shared_missing??0),0)??0;
  const sharedLimit=result.sources?.find(source=>source.shared_missing)?.display_limit;
  const interrupted=result.sources?.some(s=>s.stop||s.errors)||result.completeness.failed_roots.length>0;
  return <section style={{padding:12,background:"var(--surface-2)",borderRadius:10,marginBlock:10}} aria-label={L.assocCaption}>
    <strong>{L.assocCaption}</strong>
    <div style={{display:"flex",gap:"5px 14px",flexWrap:"wrap",alignItems:"center",marginBlock:4}}>
      <div role="status" style={{display:"flex",gap:"4px 10px",flexWrap:"wrap"}}>
        <span>{L.assocMissing} {counts.missing}</span>
        <span>{L.assocConflict} {counts.conflict}</span>
        <span>{L.assocUnknown} {counts.unknown}</span>
        {!!counts.present && <span>{L.assocPresent} {counts.present}</span>}
        {!!counts.used && <span>{L.assocUsed} {counts.used}</span>}
        {(interrupted||pending)&&<span>{L.assocUnfinished}</span>}
      </div>
      {!!details.length && <button type="button" ref={button} style={css.btnGhost} aria-expanded={expanded}
        onClick={()=>setExpanded(value=>!value)}>{L.assocCompare}</button>}
      {!pending && (interrupted||counts.unknown>0) && <button type="button" style={css.btnGhost} onClick={retry}>{L.assocRetry}</button>}
    </div>
    {expanded && <div ref={panel} role="group" aria-label={L.assocCompare} tabIndex={-1}
      onKeyDown={e=>{if(e.key==="Escape"){e.preventDefault();e.stopPropagation();close();}}}>
      <div style={css.muted}>{L.assocReadOnly}</div>
      <div key={pageKey} {...list} style={{maxHeight:"38vh",overflow:"auto"}} tabIndex={0} role="list" aria-label={L.assocCaption}>
        {details.slice(start,start+PAGE).map(item=><div
          key={JSON.stringify([item.class,item.entry,item.origins[0]?.view,item.origins[0]?.key])} style={{paddingBlock:8,borderBottom:"1px solid var(--border)"}} role="listitem">
          <strong style={css.exactText}>{item.entry} · {labels[item.class]} · {labels[item.status]}</strong>
          {item.origins.map(o=><div key={JSON.stringify([o.view,o.key,o.target,o.alternate])} role="group" aria-label={[o.view,labels[o.view],o.target||o.key].join(" · ")}
            style={{marginTop:5,overflowWrap:"anywhere"}}>
            <span style={css.muted}>{labels[o.view]} · {o.view}
              {o.reason && " · "+(labels[o.reason]??L.assocUnknown)}
              {o.referenced && " · "+L.assocUsed}
              {o.exists!==null && " · "+(o.exists?L.assocPresent:L.assocTargetMissing)}
            </span>
            {o.target && <div><bdi style={css.exactTarget}>{o.target}</bdi></div>}
            {o.alternate && <div>ServerExecutable · <bdi style={css.exactTarget}>{o.alternate}</bdi></div>}
            <details><summary>{L.assocSources}</summary><bdi style={css.exactTarget}>{o.key}</bdi></details>
          </div>)}
        </div>)}
      </div>
      <div style={{...css.toolbar,flexWrap:"wrap"}}>
        {controls}
        <button type="button" style={css.btnGhost} onClick={close}>{L.assocClose}</button>
      </div>
    </div>}
    <details style={css.muted}>
      <summary>{L.assocSources}</summary>
      {!!sharedLimit && <div>{L.assocSharedLimit} {sharedMissing}/{sharedLimit}</div>}
      {result.sources?.map((s,i)=>{
        const {stop,first_error:first}=s;
        const errors=<>
          {first && (first.at!==stop?.at || first.reason!==stop.reason) && <>
            {" · "}{L.healthFirstError} {first.at} · {labels[first.reason]??L.assocUnknown}
          </>}
          {stop && <> · {L.healthStopped} {stop.at} · {labels[stop.reason]??L.assocUnknown}</>}
        </>;
        if(s.kind==="installations")return <div key={i} style={{paddingBlock:3}}>
          {s.view} · {L.healthRecord} · {L.healthSeen} {s.enumerated}
          {errors}
        </div>;
        return <div key={i} style={{paddingBlock:3}}>
          {s.view} · {labels[s.kind]} · {L.healthSeen} {s.enumerated}/{s.enum_limit} · {L.assocTargets} {s.targets}/{s.target_limit}
          {" · "}{L.assocShown} {s.shown}{!!s.merged && " · "+L.assocMerged+" "+s.merged} · {L.assocSkipped} {s.omitted}
          {Object.entries(s.displayed_by_status??{}).map(([status,count])=>{
            const independent=count-(status==="missing" ? s.shared_missing??0 : 0);
            return independent>0 && <span key={status}> · {labels[status]??L.assocUnknown} {independent}/{s.display_limit}</span>;
          })}
          {stop && <> · {L.assocUnfinished}</>}{errors}
        </div>;
      })}
    </details>
  </section>;
}
