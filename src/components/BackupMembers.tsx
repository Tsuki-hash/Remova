import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, type BackupMember, type MemberPage } from "../lib/api";
import { getConfirm, requestConfirm } from "../lib/confirm";
import { copyMessage, openCopyFolder, runCopy } from "../lib/saveCopy";
import { cssStyles as css } from "../styles";
import { t } from "../i18n";

export function memberMessage(error:unknown) {
  switch (String(error)) {
    case "member:expired": return t().memberExpired;
    case "member:stale": return t().memberStale;
    case "member:manual": return t().memberManual;
    case "member:limit": return t().memberLimit;
    default:return copyMessage(error);
  }
}

type Position = { parent?:string; cursor?:string; title?:string };
type Outcome = { saved?:boolean; reason?:unknown; file?:string; folder?:string };
type Props = { expired?:boolean; focusSession?:()=>void; version:string; label:string; busy:boolean; setCopying:(value:boolean)=>void; refresh?:()=>void };

export function BackupMembers({version,label,busy,setCopying,refresh,expired=false,focusSession}:Props) {
  const L=t();
  const [page,setPage]=useState<MemberPage>();
  const [trail,setTrail]=useState<Position[]>([]);
  const [loading,setLoading]=useState(false);
  const [outcome,setOutcome]=useState<Outcome>();
  const current=useRef<AbortController|null>(null);
  const anchor=useRef<HTMLButtonElement>(null);
  const receipt=useRef<HTMLDivElement>(null);
  const submitted=useRef(false);
  const resume=useRef<HTMLButtonElement|null>(null);
  const position=trail.at(-1);
  const level=trail.findIndex(step=>step.parent===position?.parent);
  useLayoutEffect(()=>{
    if (expired && !submitted.current) current.current?.abort();
  },[expired]);
  useLayoutEffect(()=>{
    const button=resume.current;
    if (!button || busy || getConfirm()) return;
    resume.current=null;
    if (document.activeElement!==document.body && document.activeElement!==button) return;
    if (receipt.current) receipt.current.focus();
    else if (button.isConnected && !button.disabled) button.focus();
    else focusSession?.();
  },[busy,outcome,expired,focusSession]);
  useEffect(()=>()=>{current.current?.abort();},[]);

  async function load(steps:Position[]) {
    if (expired || busy || getConfirm()) return;
    current.current?.abort();
    const control=new AbortController();
    current.current=control;
    setLoading(true);
    setPage(undefined);
    const next=steps.at(-1)!;
    try {
      const rows=await api.listBackupMembers(version,next.parent,next.cursor,control.signal);
      if (control.signal.aborted) return;
      setTrail(steps);
      setPage(rows);
    } catch (error) {
      if (!control.signal.aborted) setOutcome({reason:error});
    } finally {
      if (!control.signal.aborted) {
        setLoading(false);
        anchor.current?.focus();
      }
    }
  }

  async function retrieve(item:BackupMember,opener:HTMLButtonElement) {
    if (expired || busy || getConfirm() || loading || item.directory || item.bytes===null) return;
    const owner=new AbortController();
    current.current=owner;
    setCopying(true);
    try {
      const ok=await requestConfirm({title:L.memberGet,signal:owner.signal,confirmLabel:L.copyChoose,
        message:[label,item.relative,item.bytes.toLocaleString()+" B",L.memberNote,L.memberDigest].join("\n")});
      if (!ok || owner.signal.aborted) return;
      submitted.current=true;
      const report=await runCopy("member",item.relative,id=>api.retrieveBackupFile(version,item.id,id),owner.signal);
      if (owner.signal.aborted) return;
      const result=report.items[0];
      setOutcome({saved:result?.state==="saved",reason:result?.state==="unverified" ? undefined : result?.reason,
        file:item.relative,folder:report.folder});
    } catch(error) {
      if (!owner.signal.aborted) setOutcome({reason:error,file:item.relative});
    } finally {
      submitted.current=false;
      resume.current=opener;
      setCopying(false);
    }
  }

  if (expired && !outcome) return null;
  return <section aria-label={L.memberBrowse} style={{marginBlock:10}}>
    {outcome ? <div>
      <div role="status" tabIndex={-1} ref={receipt}>
        <p>{outcome.saved ? L.copySaved : memberMessage(outcome.reason)}</p>
        {outcome.file && <div style={css.exactTarget}><bdi>{label}</bdi> · <bdi>{outcome.file}</bdi></div>}
      </div>
      {outcome.folder && <button type="button" style={css.btnGhost} disabled={busy}
        onClick={openCopyFolder(outcome.folder).run}>{L.copyOpen}</button>}
      {!expired && <button type="button" style={css.btnGhost} disabled={busy} onClick={refresh}>{L.memberFresh}</button>}
    </div> : <>
      <button ref={anchor} type="button" style={css.btnGhost} disabled={busy} aria-expanded={!!page}
        onClick={()=>{
          if (!page && !loading) void load([{}]);
          else {current.current?.abort(); setPage(undefined); setTrail([]); setLoading(false);}
        }}>{loading ? L.cancelScan : L.memberBrowse}</button>
      {loading && <span role="status" style={css.muted}>{L.loadingGeneric}</span>}
      {page && <>
        <p role="status" style={css.muted}>{position?.title ?? L.memberNote}</p>
        {level>0 && <button type="button" style={css.btnGhost} disabled={busy} onClick={()=>void load(trail.slice(0,level))}>{L.memberBack}</button>}
        {position?.cursor && <button type="button" style={css.btnGhost} disabled={busy} onClick={()=>void load(trail.slice(0,-1))}>{L.memberPrevious}</button>}
        {!page.items.length && <p>{L.memberEmpty}</p>}
        <ul style={{padding:0,listStyle:"none",maxHeight:230,overflow:"auto"}}>
          {page.items.map(row=><li key={row.id} style={{display:"flex",gap:8,alignItems:"center",
            paddingBlock:5,borderBottom:"1px solid var(--border)"}}>
            {row.directory ? <button style={{...css.btnGhost,...css.exactTarget,textAlign:"left",height:"auto"}}
              disabled={busy} onClick={()=>void load([...trail,{parent:row.id,title:row.relative}])}>{row.relative}</button>
              : <>
                <bdi style={{...css.exactTarget,flex:1,minWidth:0}}>{row.relative}</bdi>
                <span style={css.muted}>{row.bytes===null ? L.memberMissing : row.bytes.toLocaleString()+" B"}</span>
                <button style={css.btnGhost} aria-label={L.memberGet+" · "+row.relative}
                  disabled={busy || row.bytes===null} onClick={event=>void retrieve(row,event.currentTarget)}>{L.memberGet}</button>
              </>}
          </li>)}
        </ul>
        {page.next && <button style={css.btnGhost} disabled={busy}
          onClick={()=>void load([...trail,{...position,cursor:page.next!}])}>{L.memberNext}</button>}
      </>}
    </>}
  </section>;
}
