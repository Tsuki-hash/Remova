import {useState} from "react";
import {cssStyles as css} from "../styles";
import {t} from "../i18n";
import type {InstallHealth} from "../lib/installHealth";

export type HealthView="msi"|"broken";
const PAGE=100;
export function InstallHealthResults({data,view,change,review,refresh,busy,interruptedRead=false}:{
  data:InstallHealth;view:HealthView;change:(v:HealthView)=>void;
  review:(id:number,from:HTMLButtonElement)=>void;refresh:React.MouseEventHandler<HTMLButtonElement>;busy:boolean;interruptedRead?:boolean;
}){
  const L=t();
  const [page,setPage]=useState(0);
  const labels:Record<string,string>={missing_location:L.brokenInstallsMissingDir,missing_key:L.healthMissingKey,
    missing_record:L.healthMissingRecord,missing_database:L.healthMissingDatabase};
  const sources:Record<string,string>={uninstall:L.healthRecord,installer_keys:L.healthKey,msi_db:L.healthDatabase};
  const columns=[L.healthRecord,L.healthKey,L.healthDatabase];
  const products=view==="msi"?data.products:data.products.filter(p=>p.records.some(r=>r.exists===false));
  const count=data.products.filter(p=>p.reasons.length>0).length;
  const incomplete=data.products.reduce((total,p)=>total+(p.conflict||p.sources.includes(null)
    ?Math.max(p.records.length,1):p.records.filter(r=>r.exists===null).length),0);
  const interrupted=data.sources.some(s=>s.stop!==null);
  const pages=Math.ceil(products.length/PAGE);
  const current=Math.min(page,Math.max(0,pages-1));
  return <section aria-label={L.healthSummary}>
    <nav style={{...css.toolbar,flexWrap:"wrap"}} aria-label={L.healthSummary}>
      {(["broken","msi"] as const).map(key=><button type="button" key={key}
        style={key===view?css.btn:css.btnGhost} aria-pressed={key===view} onClick={()=>{change(key);setPage(0);}}>
        {key==="broken"?L.brokenInstallsTitle:L.msiTitle}
      </button>)}
    </nav>
    <p role="status">
      {L.healthConfirmed} {count} · {L.healthPending} {incomplete}
      {interruptedRead?" · "+L.healthPartial:data.pending?" · "+L.loadingGeneric:interrupted?" · "+L.healthPartial:""}
    </p>
    {data.rules_unavailable && <div role="alert">{L.inventoryRules}</div>}
    <details className="remova-tool-disclosure">
      <summary>{L.msiSources}</summary>
      {data.sources.map((s,i)=><div key={i}>{sources[s.name]} {s.view} · {L.healthSeen} {s.observed}
        {s.stop && <> · {s.stop.reason==="invalid"?L.healthInvalid:s.stop.reason==="denied"?L.healthDenied:L.healthPartial}
          {" · "}{L.healthStopped} {s.stop.at}</>}
      </div>)}
      {interrupted && !interruptedRead && <button type="button" style={css.btnGhost} disabled={busy} onClick={refresh}>{L.healthRetry}</button>}
    </details>
    {pages>1 && <nav style={css.toolbar} aria-label={L.msiTitle}>
      <button type="button" style={css.btnGhost} disabled={!current} onClick={()=>setPage(current-1)}>{L.vectorsPreviousPage}</button>
      <span role="status">{L.vectorsPage(current+1,pages)}</span>
      <button type="button" style={css.btnGhost} disabled={current+1>=pages} onClick={()=>setPage(current+1)}>{L.vectorsNextPage}</button>
    </nav>}
    {!products.length && !data.pending && <p style={css.muted}>{
      view==="broken" && data.products.length ? L.healthNoMissing :
      interrupted||data.rules_unavailable||data.completeness.status!=="complete"?
      L.msiEmptyIncomplete:view==="msi"?L.msiEmpty:L.brokenInstallsEmpty}</p>}
    <div role="list" aria-label={L.healthSummary} style={{maxHeight:"55vh",overflow:"auto",marginBlock:8}} tabIndex={0}>
      {products.slice(current*PAGE,(current+1)*PAGE).map(p=>{
        const id=p.action;
        const original=id===null?undefined:data.items[id];
        const canReview=original&&!p.conflict&&!p.hidden&&!data.pending&&!interruptedRead;
        return <article role="listitem" className="tool-record" key={p.code}>
          <div className="tool-record-text">
            <strong style={css.exactText}>{p.hidden?(data.rules_unavailable?L.hiddenName:L.backendAppIgnored):
              p.records[0]?.name||p.code}</strong>
            <div style={{display:"flex",gap:"4px 12px",flexWrap:"wrap"}}>
              {p.reasons.map(r=><span key={r}>{labels[r]}</span>)}
              {p.conflict && <span>{L.healthConflict}</span>}
              {!p.conflict&&!p.records.length&&<span>{L.healthLocationUnknown}</span>}
              {!p.conflict&&p.records[0]?.exists===true && <span>{L.healthExists}</span>}
              {!p.conflict&&p.records[0]?.exists===null && <span>{L.healthLocationUnknown}</span>}
            </div>
            <div style={{...css.muted,display:"flex",flexWrap:"wrap",gap:"2px 14px",fontSize:12}}>
              {p.sources.map((found,i)=><span key={i}>{columns[i]} · <b>{found===null?L.healthUnknown:found?L.healthPresent:L.healthAbsent}</b></span>)}
            </div>
            {!p.hidden && <details className="remova-tool-row-detail">
              <summary>{L.brokenInstallsGuid}</summary>
              <bdi style={css.exactTarget}>{p.code}</bdi>
              {p.records.map((r,i)=><div key={i} style={{...css.exactTarget,marginTop:4}}>
                {r.source} · {r.name||L.msiUnnamed} · {p.conflict && (r.exists===null?L.healthLocationUnknown:r.exists?L.healthExists:L.brokenInstallsMissingDir)}
                <div>{r.key}</div><div>{r.location}</div>
              </div>)}
            </details>}
          </div>
          {canReview && id!==null && <button type="button" style={css.btnGhost} disabled={busy}
            onClick={e=>review(id,e.currentTarget)}>{L.healthReview}</button>}
        </article>;
      })}
    </div>
  </section>;
}
