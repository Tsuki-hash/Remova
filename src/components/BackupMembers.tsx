import { useLayoutEffect, useRef, useState } from "react";
import { api, type BackupMember, type MemberSearchPage, type MemberPage } from "../lib/api";
import { getConfirm, requestConfirm } from "../lib/confirm";
import { copyMessage, openCopyFolder, runCopy } from "../lib/saveCopy";
import { cssStyles as css } from "../styles";
import { t } from "../i18n";
import type {CopyReceipt} from "../hooks/useMemberCopy";

export function validMemberQuery(value: Iterable<string>) {
  let length = 0;
  for (const char of value) {
    const code = char.codePointAt(0)!;
    if (++length > 128 || code < 32 || (code >= 127 && code <= 159)) return false;
  }
  return true;
}

export function memberMessage(error:unknown) {
  switch (String(error).replace(/^Error: /,"")) {
    case "member:expired": return t().memberExpired;
    case "member:stale": return t().memberStale;
    case "member:manual": return t().memberManual;
    case "member:limit": return t().memberLimit;
    default:return copyMessage(error);
  }
}

type Position = { parent?:string; cursor?:string; title?:string };


function browsingMessage(error:unknown) {
  const code=String(error).replace(/^Error: /,"");
  if(code==="scan:busy"||code==="update:busy") return t().taskBusy;
  if(["member:expired","member:stale","member:manual","member:limit","copy:account"].includes(code)) return memberMessage(code);
  return t().restoreLoadFailed;
}

export function MemberReceipt({outcome,busy,refresh,claimFocus}:{
  outcome:CopyReceipt;busy:boolean;refresh?:()=>void;claimFocus:(operation:string)=>boolean;
}) {
  const L=t();
  const receipt=useRef<HTMLDivElement>(null);
  useLayoutEffect(()=>{
    if(!busy && claimFocus(outcome.operation) && !getConfirm() && document.activeElement===document.body){
      receipt.current?.focus();
    }
  },[busy,outcome,claimFocus]);
  return <div style={{marginBlock:10}}>
    <div role="status" tabIndex={-1} ref={receipt}>
      <p>{outcome.saved ? L.copySaved : memberMessage(outcome.reason)}</p>
      <div style={css.exactTarget}><bdi>{outcome.label}</bdi> · <bdi>{outcome.file}</bdi></div>
    </div>
    {outcome.folder && <button type="button" style={css.btnGhost} disabled={busy}
      onClick={openCopyFolder(outcome.folder).run}>{L.copyOpen}</button>}
    {refresh && <button type="button" style={css.btnGhost} disabled={busy} onClick={refresh}>{L.memberFresh}</button>}
  </div>;
}
type Props = { onReceipt:(value:CopyReceipt)=>void; expired?:boolean; focusSession?:()=>void; version:string; label:string; busy:boolean; setCopying:(value:boolean)=>void; refresh?:()=>void };

export function BackupMembers({version,label,busy,setCopying,refresh,expired=false,focusSession,onReceipt}:Props) {
  const L=t();
  const [page,setPage]=useState<MemberPage>();
  const [query, setQuery] = useState("");
  const [result, setResult] = useState<MemberSearchPage>();
  const [searchError, setSearchError] = useState<"query" | "page" | "busy" | "stopped">();
  const [searching, setSearching] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const scroll = useRef<number | null>(null);
  const composing = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const sequence = useRef(0);
  const [trail,setTrail]=useState<Position[]>([]);
  const [loading,setLoading]=useState(false);
  const [outcome,setOutcome]=useState<{reason:unknown}>();
  const current=useRef<AbortController|null>(null);
  const anchor=useRef<HTMLButtonElement>(null);
  const receipt=useRef<HTMLDivElement>(null);
  const submitted=useRef(false);
  const resume=useRef<HTMLButtonElement|null>(null);
  const position=trail.at(-1);
  const level=trail.findIndex(step=>step.parent===position?.parent);
  useLayoutEffect(()=>{
    if (expired) {
      clearTimeout(timer.current);
      if (!submitted.current) current.current?.abort();
    }
  },[expired]);
  useLayoutEffect(()=>{
    const button=resume.current;
    if (!button || busy || loading || getConfirm()) return;
    resume.current=null;
    if (document.activeElement!==document.body && document.activeElement!==button) return;
    if (receipt.current) receipt.current.focus();
    else if (button.isConnected && !button.disabled) button.focus();
    else focusSession?.();
  },[busy,loading,outcome,expired,focusSession]);
  useLayoutEffect(()=>()=>{
    // An obsolete preview retires reads and confirmations. A submitted
    // write delivers its own receipt, even when a new preview replaces it.
    clearTimeout(timer.current);
    if(!submitted.current)current.current?.abort();
  },[]);

  useLayoutEffect(() => {
    if (page && !query && scroll.current !== null && list.current) {
      list.current.scrollTop = scroll.current;
      scroll.current = null;
      if (document.activeElement === document.body) input.current?.focus();
    }
  }, [page, query]);
  function invalidateSearch() {
    clearTimeout(timer.current);
    current.current?.abort();
    sequence.current++;
    setSearching(false);
    setSearchError(undefined);
    setResult(undefined);
  }

  function find(value: string, number = 0, delay = 250) {
    if (busy || expired || getConfirm() || submitted.current) return;
    invalidateSearch();
    if (value && !query) scroll.current = list.current?.scrollTop ?? 0;
    setQuery(value);
    if (composing.current) return;
    if (!validMemberQuery(value)) {
      setSearchError("query");
      return;
    }
    if (!value.trim()) {
      setQuery("");
      if (query) void load(trail, true);
      else scroll.current = null;
      return;
    }
    const control = new AbortController();
    const id = sequence.current;
    current.current = control;
    const live = () => !control.signal.aborted && id === sequence.current;
    setSearching(true);
    const run = async () => {
      if (!live()) return;
      try {
        const found = await api.searchBackupMembers(version, value, number, control.signal);
        if (!live()) return;
        if (found.page !== number) throw new Error("member:page");
        setResult(found);
      } catch (error) {
        if (!live()) return;
        const code = String(error).replace(/^Error: /, "");
        if (code === "member:query") setSearchError("query");
        else if (code === "member:page") setSearchError("page");
        else if (code === "scan:cancelled") setSearchError("stopped");
        else if (code === "scan:busy" || code === "update:busy") setSearchError("busy");
        else {
          setQuery("");
          setOutcome({ reason: error });
          resume.current = anchor.current;
        }
      } finally {
        if (live()) setSearching(false);
      }
    };
    if (delay) timer.current = setTimeout(() => void run(), delay);
    else void run();
  }

  function showSearchPage(number: number) {
    // Retry and paging controls disappear while the request is in flight.
    input.current?.focus();
    find(query, number, 0);
  }

  async function load(steps:Position[], restoring = false) {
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
      if (!control.signal.aborted) { resume.current = anchor.current; setOutcome({reason:error}); }
    } finally {
      if (!control.signal.aborted) {
        setLoading(false);
        if (!restoring) resume.current=anchor.current;
      }
    }
  }

  async function retrieve(item:BackupMember,opener:HTMLButtonElement) {
    if (expired || busy || getConfirm() || submitted.current || loading || searching || item.directory || item.bytes===null) return;
    const owner=new AbortController();
    current.current=owner;
    setCopying(true);
    let operation="";
    try {
      const ok=await requestConfirm({title:L.memberGet,signal:owner.signal,confirmLabel:L.copyChoose,
        message:[label,item.relative,item.bytes.toLocaleString()+" B",L.memberNote,L.memberDigest].join("\n")});
      if (!ok || owner.signal.aborted) return;
      submitted.current=true;
      const report=await runCopy("member",item.relative,id=>{operation=id;return api.retrieveBackupFile(version,item.id,id);},owner.signal);
      if (owner.signal.aborted) return;
      const result=report.items[0];
      onReceipt({label,version,operation,saved:result?.state==="saved",reason:result?.state==="unverified" ? undefined : result?.reason,
        file:item.relative,folder:report.folder});
    } catch(error) {
      if (!owner.signal.aborted) onReceipt({label,version,operation,reason:error,file:item.relative});
    } finally {
      submitted.current=false;
      resume.current=opener;
      setCopying(false);
    }
  }

  const rows = query ? result?.items : page?.items;
  if (expired && !outcome) return null;
  return <section aria-label={L.memberBrowse} style={{marginBlock:10}}>
    {outcome ? <div>
      <div role="status" tabIndex={-1} ref={receipt}>
        <p>{browsingMessage(outcome.reason)}</p>
      </div>
      {!expired && <button type="button" style={css.btnGhost} disabled={busy} onClick={refresh}>{L.memberFresh}</button>}
    </div> : <>
      <button ref={anchor} type="button" style={css.btnGhost} disabled={busy} aria-expanded={!!page}
        onClick={()=>{
          if (!page && !loading) void load([{}]);
          else {
            invalidateSearch();
            setQuery("");
            scroll.current = null;
            composing.current = false;
            setPage(undefined);
            setTrail([]);
            setLoading(false);
          }
        }}>{loading ? L.cancelScan : L.memberBrowse}</button>
      {loading && <span role="status" style={css.muted}>{L.loadingGeneric}</span>}
      {page && <>
        <div style={{display:"flex", flexWrap:"wrap", alignItems:"center", gap:8, marginBlock:8}}>
          <input ref={input} type="search" autoComplete="off" spellCheck={false} data-escape-clear="true"
            style={{flex:"1 1 240px",minWidth:0}} aria-label={L.memberSearch} placeholder={L.memberSearch}
            value={query} disabled={busy} onChange={event => find(event.currentTarget.value)}
            onCompositionStart={() => { composing.current = true; invalidateSearch(); }}
            onCompositionEnd={event => { composing.current = false; find(event.currentTarget.value); }}
            onKeyDown={event => {
              if (composing.current || event.nativeEvent.isComposing || getConfirm()) return;
              if (event.key === "Enter" || (event.key === "Escape" && query)) {
                event.stopPropagation();
                event.preventDefault();
                find(event.key === "Escape" ? "" : query, 0, 0);
              }
            }} />
          {query && <button type="button" style={css.btnGhost} disabled={busy} onClick={() => find("")}>{L.memberSearchClear}</button>}
          {searching && <button type="button" style={css.btnGhost} onClick={() => {
            invalidateSearch(); setSearchError("stopped"); input.current?.focus();
          }}>{L.cancelScan}</button>}
          {searchError && searchError !== "query" && <button type="button" disabled={busy}
            onClick={() => showSearchPage(0)}>{L.retry}</button>}
        </div>
        {query ? <>
          <p role="status" aria-live="polite" style={css.muted}>
            {searching ? L.loadingGeneric : searchError === "query" ? L.memberQuery :
              searchError === "stopped" ? L.memberSearchStopped : searchError === "page" ? L.memberPageError :
              searchError === "busy" ? L.taskBusy : result && (result.total === 0 ? L.memberNoMatches :
              L.memberRange(result.total, result.page + 1, result.page * 200 + 1, result.page * 200 + result.items.length))}
          </p>
          {result && result.page > 0 && <button type="button" style={css.btnGhost} disabled={busy}
            onClick={() => showSearchPage(result.page - 1)}>{L.memberPrevious}</button>}
        </> : <>
        <p role="status" style={css.muted}>{position?.title ?? L.memberNote}</p>
        {level>0 && <button type="button" style={css.btnGhost} disabled={busy} onClick={()=>void load(trail.slice(0,level))}>{L.memberBack}</button>}
        {position?.cursor && <button type="button" style={css.btnGhost} disabled={busy} onClick={()=>void load(trail.slice(0,-1))}>{L.memberPrevious}</button>}
        {!page.items.length && <p>{L.memberEmpty}</p>}
        </>}
        <ul ref={list} style={{padding:0,listStyle:"none",maxHeight:230,overflow:"auto"}}>
          {rows?.map(row=><li key={row.id} style={{display:"flex",gap:8,alignItems:"center",
            paddingBlock:5,borderBottom:"1px solid var(--border)"}}>
            {row.directory ? <button style={{...css.btnGhost,...css.exactTarget,textAlign:"left",height:"auto"}}
              disabled={busy} onClick={()=>void load([...trail,{parent:row.id,title:row.relative}])}>{row.relative}</button>
              : <>
                <bdi style={{...css.exactTarget,flex:1,minWidth:0,userSelect:"text",overflowWrap:"anywhere",whiteSpace:"pre-wrap"}}>{row.relative}</bdi>
                <span style={css.muted}>{row.bytes===null ? L.memberMissing : row.bytes.toLocaleString()+" B"}</span>
                <button style={css.btnGhost} aria-label={L.memberGet+" · "+row.relative}
                  disabled={busy || row.bytes===null} onClick={event=>void retrieve(row,event.currentTarget)}>{L.memberGet}</button>
              </>}
          </li>)}
        </ul>
        {result && (result.page + 1) * 200 < result.total && <button type="button" style={css.btnGhost}
          disabled={busy} onClick={() => showSearchPage(result.page + 1)}>{L.memberNext}</button>}
        {!query && page.next && <button style={css.btnGhost} disabled={busy}
          onClick={()=>void load([...trail,{...position,cursor:page.next!}])}>{L.memberNext}</button>}
      </>}
    </>}
  </section>;
}
