import { useEffect, useRef, useState } from "react";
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
type Outcome = { message:string; folder?:string };
type Props = { version:string; label:string; busy:boolean; setCopying:(value:boolean)=>void; refresh?:()=>void };

export function BackupMembers({version,label,busy,setCopying,refresh}:Props) {
  const L=t();
  const [page,setPage]=useState<MemberPage>();
  const [trail,setTrail]=useState<Position[]>([]);
  const [loading,setLoading]=useState(false);
  const [outcome,setOutcome]=useState<Outcome>();
  const current=useRef<AbortController|null>(null);
  const anchor=useRef<HTMLButtonElement>(null);
  const position=trail.at(-1);
  useEffect(()=>()=>{current.current?.abort();},[]);

  async function load(steps:Position[]) {
    if (busy || getConfirm()) return;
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
      if (!control.signal.aborted) setOutcome({message:memberMessage(error)});
    } finally {
      if (!control.signal.aborted) {
        setLoading(false);
        anchor.current?.focus();
      }
    }
  }

  async function retrieve(item:BackupMember) {
    if (busy || getConfirm() || loading || item.directory || item.bytes===null) return;
    const owner=new AbortController();
    current.current=owner;
    setCopying(true);
    try {
      const ok=await requestConfirm({title:L.memberGet,signal:owner.signal,confirmLabel:L.copyChoose,
        message:[label,item.relative,item.bytes.toLocaleString()+" B",L.memberNote,L.memberDigest].join("\n")});
      if (!ok || owner.signal.aborted) return;
      const report=await runCopy("member",item.relative,id=>api.retrieveBackupFile(version,item.id,id),owner.signal);
      if (owner.signal.aborted) return;
      const result=report.items[0];
      setOutcome({message:result?.state==="saved" ? L.copySaved : result?.state==="unverified" ? L.copyUnknown :
        memberMessage(result?.reason),folder:report.folder});
    } catch(error) {
      if (!owner.signal.aborted) setOutcome({message:memberMessage(error)});
    } finally {
      setCopying(false);
    }
  }

  return <section aria-label={L.memberBrowse} style={{marginBlock:10}}>
    {outcome ? <div>
      <p role="status">{outcome.message}</p>
      {outcome.folder && <button type="button" style={css.btnGhost} disabled={busy}
        onClick={openCopyFolder(outcome.folder).run}>{L.copyOpen}</button>}
      <button type="button" style={css.btnGhost} disabled={busy} onClick={refresh}>{L.memberFresh}</button>
    </div> : <>
      <button ref={anchor} type="button" style={css.btnGhost} disabled={busy} aria-expanded={!!page}
        onClick={()=>{
          if (!page && !loading) void load([{}]);
          else {current.current?.abort(); setPage(undefined); setTrail([]); setLoading(false);}
        }}>{loading ? L.cancelScan : L.memberBrowse}</button>
      {loading && <span role="status" style={css.muted}>{L.loadingGeneric}</span>}
      {page && <>
        <p role="status" style={css.muted}>{position?.title ?? L.memberNote}</p>
        {trail.length>1 && <button style={css.btnGhost} disabled={busy} onClick={()=>void load(trail.slice(0,-1))}>{L.memberBack}</button>}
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
                  disabled={busy || row.bytes===null} onClick={()=>void retrieve(row)}>{L.memberGet}</button>
              </>}
          </li>)}
        </ul>
        {page.next && <button style={css.btnGhost} disabled={busy}
          onClick={()=>void load([...trail,{...position,cursor:page.next!}])}>{L.memberNext}</button>}
      </>}
    </>}
  </section>;
}
