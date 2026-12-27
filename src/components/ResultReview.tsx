import { cleanupKindLabel } from "../lib/cleanupPlan";
import { useEffect, useState, useSyncExternalStore } from "react";
import { t } from "../i18n";
import type { FullCleanupReport } from "../types";
import { cssStyles as css } from "../styles";
import { beginReview, cancelReview, deletedIds, reviewCounts, reviewRegistry, reviewStore, verifyReport, type Review } from "../lib/resultReview";
import { projectionOf, reviewSource } from "../lib/reportVisibility";
import { reviewSessionFor } from "../lib/rescanRounds";

export function phaseLabel(phase: Review["phase"]) {
  const L = t();
  return {
    legacy:L.rvLegacy,empty:L.rvNone,ready:L.rvReady,running:L.rvRunning,
    partial:L.rvPartial,complete:L.rvComplete,failed:L.rvFailed,cancelled:L.rvCancelled,expired:L.rvExpired,
  }[phase];
}

export function registryStateLabel(status: "complete" | "failed" | "cancelled" | "timeout" | "truncated") {
  const L = t();
  return {
    complete: L.rvComplete, failed: L.rvSourceAccess, cancelled: L.rvCancelled,
    timeout: L.deepRegistryTimedOut, truncated: L.deepRegistryTruncated,
  }[status];
}

export function evidenceSummary(report:FullCleanupReport, state:Review) {
  const L=t();
  const counts=reviewCounts(report,state);
  return [
    phaseLabel(state.phase), L.rvRound+" "+state.round,
    L.rvOpCount+" "+report.deleted, L.verifyRemoved+" "+counts.removed,
    L.verifyStillPresent+" "+counts.present,L.rvUnknown+" "+counts.unknown,
  ].join(" · ");
}

export function ResultReview({report, deep=false}:{report:FullCleanupReport; deep?:boolean}) {
  const store=reviewStore(report);
  const state=useSyncExternalStore(store.subscribe,store.snapshot);
  const L=t();
  const {phase,results,deepPhase}=state;
  const projection=projectionOf(report);
  const source=reviewSource(report);
  const hidden=projection?.hidden;
  useEffect(()=>{ if (!hidden) beginReview(source); },[source,hidden]);
  const last=reviewSessionFor(source)?.rounds.at(-1);
  const retry=["partial","failed","cancelled"].includes(phase);
  const counts=reviewCounts(report,state);
  const deepResult=state.deep;
  const rows=deletedIds(report);
  const [opened,setOpened]=useState<FullCleanupReport>();
  const expanded=opened===report;
  const [page,setPage]=useState(0);
  const start=page*64;
  const incomplete=deepResult?.sources?.some(s=>s.state!=="complete");
  const retrySources=Boolean(incomplete && ["partial","cancelled","failed"].includes(deepPhase));
  if (phase==="legacy") return <p style={css.muted}>{L.rvLegacy}</p>;
  return <section style={{ fontSize: 13, lineHeight: 1.65, padding: "12px 14px", overflowWrap: "anywhere",
    borderRadius: 10, background: "var(--surface-2)", border: "1px solid var(--border)" }} aria-label={L.verifyChecklist}>
    <strong>{L.verifyChecklist}</strong>
    <div role="status">{phase==="empty" ? L.rvNone : evidenceSummary(report,state)}</div>
    {counts.agreement!=="unknown" && <div>{counts.agreement==="stable" ? L.rvStable : counts.agreement==="empty" ? L.rvEmpty : L.rvChanged}</div>}
    {rows.length>0 && <details key={report.report_id} onToggle={event=>{setOpened(event.currentTarget.open ? report : undefined);setPage(0);}}>
      <summary style={{cursor:"pointer"}}>{L.cleanupReportDetails} · {rows.length}</summary>
      {expanded && <>
      <ol key={page} start={start+1} style={{maxHeight:210,overflow:"auto",paddingLeft:25}}>
        {rows.slice(start,start+64).map(i=>{
          const item=report.item_details[i]!;
          const scope=cleanupKindLabel(item,L);
          const status=results[projection?.indices[i] ?? i];
          return <li key={i}>
            <strong>{status==="removed" ? L.verifyRemoved : status==="present" ? L.verifyStillPresent : L.rvUnknown}</strong>
            {" · "}{scope} · <code style={{whiteSpace:"pre-wrap"}}>{item.path}</code>
          </li>;
        })}
      </ol>
      {rows.length>64 && <div>
        <button type="button" style={css.btnGhost} disabled={!page} onClick={()=>setPage(page-1)}>{L.vectorsPreviousPage}</button>
        <span role="status">{page+1} / {Math.ceil(rows.length/64)}</span>
        <button type="button" style={css.btnGhost} disabled={start+64>=rows.length} onClick={()=>setPage(page+1)}>{L.vectorsNextPage}</button>
      </div>}
      </>}
    </details>}
    {phase==="running" ? <button type="button" style={css.btnGhost} onClick={()=>cancelReview(source)}>{L.cancel}</button>
      : (retry || phase==="complete") && !hidden && deletedIds(source).length===report.deleted && report.deleted>0 &&
        <button type="button" style={css.btnGhost} onClick={()=>void verifyReport(source,retry)}>{retry ? L.rvFailedOnly : L.rvAgain}</button>}
    {last && <div>{L.rvRescan} · {last.items.length}{!last.complete && " · "+L.rvRescanIncomplete}</div>}
    {deep && <div style={{borderTop:"1px solid var(--border)",paddingTop:6,marginTop:6}}>
      {state.beforeExit && <p role="status">{L.reviewBeforeExit}</p>}
      <span style={css.muted}>{L.deepRegistryReadOnly}</span>{" "}
      {deepPhase==="running" ? <button type="button" style={css.btnGhost} onClick={()=>cancelReview(source,true)}>{L.cancel}</button> :
        !hidden && deepPhase!=="expired" && <button type="button" style={css.btnGhost} onClick={()=>void reviewRegistry(source,retrySources)}>
          {retrySources ? L.rvFailedOnly : L.deepRegistryCheck}
        </button>}
      {!hidden && retrySources && <button type="button" style={css.btnGhost} onClick={()=>void reviewRegistry(source,false)}>{L.rvAgain}</button>}
      {deepPhase!=="ready" && <div role="status">{phaseLabel(deepPhase)} · {L.rvRound} {state.deepRound}</div>}
      {deepResult && <>
        <strong>{L.rvSources}</strong>
        {deepResult.sources?.map(src=><div key={src.root}>{src.root} · {src.scanned} · {registryStateLabel(src.state)}</div>)}
        {deepResult.hits.length>0 ? projection ? <span>{L.deepRegistryHits(deepResult.hits.length)}</span> : <details><summary>{L.deepRegistryHits(deepResult.hits.length)}</summary>
          {deepResult.hits.map(hit=><div key={hit.key}><code>{hit.key}</code></div>)}</details> :
          deepPhase==="complete" && <span>{L.deepRegistryEmpty}</span>}
      </>}
    </div>}
  </section>;
}
