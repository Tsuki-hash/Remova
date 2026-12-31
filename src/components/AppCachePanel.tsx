import {useLayoutEffect,useRef,useState,useSyncExternalStore} from "react";
import {api} from "../lib/api";
import type {InstalledApp} from "../types";
import type {CachePreview} from "../lib/appCaches";
import {cacheActivity} from "../lib/appCacheActivity";
import {installIdentity} from "../lib/batchSelection";
import {getConfirm,requestConfirmEx} from "../lib/confirm";
import {byteLabel,processedLabel} from "../lib/spaceMeter";
import {CleanupResultDetails} from "./CleanupResultDetails";
import {cssStyles as css} from "../styles";
import {t} from "../i18n";

function release(scope:string|undefined){
  if(scope) void api.closeAppCache(scope).catch(()=>{});
}

export function AppCachePanel({app,disabled=false}:{app:InstalledApp;disabled?:boolean}){
  const L=t();
  const [preview,setPreview]=useState<CachePreview>();
  const owner=installIdentity(app);
  const current=useSyncExternalStore(cacheActivity.subscribe,cacheActivity.get);
  const job=current?.owner===owner?current:undefined;
  const settled=useSyncExternalStore(cacheActivity.subscribe,()=>cacheActivity.result(owner));
  const report=settled?.report;
  const running=current!==undefined;
  const [selected,setSelected]=useState<string[]>([]);
  const [backup,setBackup]=useState(true);
  const [localPhase,setPhase]=useState<"ready"|"scanning"|"confirming">("ready");
  const phase=running&&job?job.phase:localPhase;
  const [localError,setError]=useState("");
  const error=localError || settled?.error;
  const active=useRef<AbortController|null>(null);
  const scope=useRef<string|undefined>(undefined);
  const trigger=useRef<HTMLButtonElement>(null);
  useLayoutEffect(()=>()=>{
    active.current?.abort();
    release(scope.current);
  },[]);
  const busy=running||phase!=="ready"||disabled;
  const stopButton=useRef<HTMLButtonElement>(null);
  const pendingFocus=useRef<string|null>(null);
  useLayoutEffect(()=>{
    if(!pendingFocus.current || phase!=="running")return;
    const target=stopButton.current;
    const doc=target?.ownerDocument;
    const owned=pendingFocus.current===owner;
    pendingFocus.current=null;
    if(owned && doc && doc.activeElement===doc.body && !getConfirm() &&
      !doc.querySelector('dialog[open], [aria-modal="true"]'))target.focus();
  },[owner,phase]);
  const stopStatus=useRef<HTMLSpanElement>(null);
  const stopOwner=useRef<string|null>(null);
  // A previous panel may have submitted the cleanup. The mounted panel
  // owns the focus transition only if its own stop control was focused.
  useLayoutEffect(()=>{
    if(stopOwner.current!==owner || phase==="running")return;
    const target=job ? stopStatus.current : trigger.current;
    const doc=target?.ownerDocument;
    if(!doc || getConfirm() || doc.activeElement!==doc.body || doc.querySelector('[aria-modal="true"]')){
      stopOwner.current=null;
      return;
    }
    if(!job && busy)return;
    target.focus();
    if(!job)stopOwner.current=null;
  },[phase,owner,job,busy]);
  const errorText:Record<string,string>={
    "cache:uncertain":L.cacheUncertain,"cache:stale":L.cacheChanged,"cache:busy":L.cacheBusy,"cache:elevated":L.cacheStandard,
    "cache:shared":L.cacheShared,"cache:unsupported":L.cacheUnsupported,
    shared:L.cacheShared,personal:L.cachePersonal,protected:L.cacheProtected,limit:L.cacheLimit,backup:L.cacheBackupFailed,
    access:L.cacheAccessDenied,io:L.cacheIoError,
    partial:L.cachePartial,changed:L.cacheChanged,done:L.cacheDone,stopped:L.cacheStopped,locked:L.reportFileBusy,
  };
  const reasons:Record<string,string>={web:L.cacheWeb,js:L.cacheJs,compiled:L.cacheCompiled};
  const scan=async()=>{
    if(active.current?.signal.aborted || busy)return;
    cacheActivity.clear(owner);
    active.current?.abort();
    release(scope.current);
    scope.current=undefined;
    const controller=new AbortController();
    active.current=controller;
    setPreview(undefined);setSelected([]);setBackup(true);setError("");setPhase("scanning");
    try{
      const fresh=await api.scanAppCaches(app,controller.signal);
      if(controller.signal.aborted){release(fresh.scope);return;}
      scope.current=fresh.scope;
      setPreview(fresh);
    }catch(reason){
      if(!controller.signal.aborted)setError(String(reason));
    }finally{
      if(active.current===controller){if(controller.signal.aborted)active.current=null;setPhase("ready");}
    }
  };
  const base=preview?.profile.replaceAll("/","\\").replace(/\\+$/,"");
  const relativeFolder=(path:string)=>{
    const normal=path.replaceAll("/","\\");
    return base && normal.startsWith(base+"\\")?normal.slice(base.length+1):path;
  };
  const choices=preview?.rows.filter(row=>!row.reason && selected.includes(row.id)) ?? [];
  const total=choices.reduce((sum,row)=>sum+BigInt(row.bytes),0n);
  const backupNote=(labels:ReturnType<typeof t>)=>!backup ? labels.cacheNoBackup : preview?.backup_requires_admin
    ? (app.source==="HKCU" ? labels.cacheUserVault : labels.cacheMachineVault) : labels.cacheBackupNote;
  const review=async(button:HTMLButtonElement)=>{
    const signal=active.current?.signal;
    if(!preview || !choices.length || busy || !signal || signal.aborted || scope.current!==preview.scope)return;
    const ids=choices.map(row=>row.id);
    const hadFocus=button.ownerDocument.activeElement===button;
    setPhase("confirming");
    try{
      const token=await api.prepareAppCache(preview.scope,ids,backup);
      if(signal.aborted)return;
      const labels=t();
      const {ok}=await requestConfirmEx({signal,title:labels.cacheConfirm,confirmLabel:labels.cacheConfirm,danger:true,
        message:[app.name+" · "+app.version,labels.meterEstimate+" "+byteLabel(total,false),backupNote(labels)].join("\n"),
        targets:choices.map(row=>row.path)});
      if(!ok || signal.aborted)return;
      if(hadFocus)pendingFocus.current=owner;
      await cacheActivity.run(owner,token,ids,backup);
    }catch(reason){if(!signal.aborted)setError(String(reason));}
    finally{
      pendingFocus.current=null;
      if(scope.current===preview.scope){release(preview.scope);scope.current=undefined;}
      if(!signal.aborted){
        setPhase("ready");setPreview(undefined);setSelected([]);
        requestAnimationFrame(()=>{
          const button=trigger.current;
          if(signal.aborted || !button?.isConnected || button.disabled || getConfirm())return;
          const doc=button.ownerDocument;
          if(doc.activeElement===doc.body && !doc.querySelector('[aria-modal="true"]'))button.focus();
        });
      }
    }
  };
  const locked=report?.rows.filter(row=>row.status==="locked").map(row=>({
    path:row.path,kind:"dir",status:"failed",message:"sharing violation",
  }))??[];
  return <section style={{paddingBlock:8,fontSize:13,lineHeight:1.6,overflowWrap:"anywhere"}} aria-label={L.cacheOnlyAction}>
    <button type="button" ref={trigger} disabled={busy && phase!=="scanning"} style={css.btnGhost}
      onClick={()=>phase==="scanning"?active.current?.abort():void scan()}>
      {phase==="scanning"?L.cancelScan:preview||report||error?L.cacheRescan:L.cacheOnlyAction}
    </button>
    {error && <div role="alert">{errorText[error]??L.cacheUnknown}</div>}
    {preview && <div style={{padding:12,background:"var(--surface-2)",borderRadius:10,marginTop:8}}>
      <strong>{app.name} · {app.version} · {app.source}</strong>
      <div style={css.muted}>{L.cacheHint}</div>
      <bdi style={css.exactTarget}>{preview.profile}</bdi>
      {!preview.rows.length && <div role="status">{L.cacheNothing}</div>}
      {preview.rows.map(row=><div key={row.id} style={{borderTop:"1px solid var(--border)",marginTop:6,paddingTop:6}}>
        <label>
          {!row.reason && <input type="checkbox" disabled={busy} checked={selected.includes(row.id)}
            onChange={()=>setSelected(prev=>prev.includes(row.id)?prev.filter(id=>id!==row.id):[...prev,row.id])}/>}
          {reasons[row.kind]} {!row.reason && " · "+byteLabel(BigInt(row.bytes),false)}
          <bdi style={{...css.exactTarget,display:"block"}} title={row.path}>{relativeFolder(row.path)}</bdi>
        </label>
        {row.reason && <span style={css.muted}>{errorText[row.reason]??L.cacheUnknown}</span>}
      </div>)}
      {preview.rows.some(row=>!row.reason) && <>
        <div style={css.muted}>{L.cacheProof}</div>
        <label><input type="checkbox" disabled={busy} checked={backup} onChange={e=>setBackup(e.target.checked)}/>{L.cacheBackup}</label>
        <div style={css.muted}>{backupNote(L)}</div>
        <div role="status">{L.meterEstimate} {byteLabel(total,false)}</div>
        {!running && <button type="button" disabled={busy||!choices.length} style={css.btnDanger} onClick={event=>void review(event.currentTarget)}>{L.cacheReview}</button>}
      </>}
    </div>}
    {job && running && <div style={{marginTop:6}}>{phase==="running"?
      <>
        <span role="status" style={css.muted}>{L.regenCleaning} </span>
        <button ref={stopButton} type="button" style={css.btnGhost} onFocus={()=>{stopOwner.current=owner;}}
          onClick={()=>void cacheActivity.stop(owner)}>{L.cacheStop}</button>
        {job.stopFailed && <div role="alert">{L.cacheStopUnknown}</div>}
      </>:
      <span role="status" ref={stopStatus} tabIndex={-1}>{phase==="stopping"?L.cacheStopping:L.cacheFinishing}</span>}</div>}
    {report && !preview && <div role="status">
      {report.rows.map(row=><div key={row.path} style={{marginTop:8}}>
        <strong>{row.status==="stopped" && (row.unverified_backup || row.backup)
          ? L.cacheStoppedWithSession : errorText[row.status]??L.cacheUnknown}</strong>
        <bdi style={{...css.exactTarget,display:"block"}}>{row.path}</bdi>
        {row.removed>0 && <div>{L.cacheMembers} {row.removed} · {row.verified?L.cacheVerified:L.cacheUnverified}
          <div>{processedLabel(row.processed)}</div></div>}
        {row.unverified_backup
          ? <div>{L.cacheSessionUnverified} · <bdi>{row.unverified_backup}</bdi></div>
          : row.backup && <div>{L.cacheSaved} · <bdi>{row.backup}</bdi></div>}
        {!row.history_saved && <div>{L.cacheLogError}</div>}
      </div>)}
    </div>}
    {!!locked.length && !preview && <CleanupResultDetails items={locked} lockRoot={app.install_location}
      retryBusy={busy} onRescan={()=>void scan()} allowElevatedRestart={false}/>}
  </section>;
}
