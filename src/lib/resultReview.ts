import type { FullCleanupReport, RegistryCheckResult } from "../types";
import { projectionOf, reviewSource } from "./reportVisibility";
import { api } from "./api";
import { scanReservation } from "./scanReservation";
import { reviewSessionFor } from "./rescanRounds";

type Phase = "legacy" | "empty" | "ready" | "running" | "complete" | "partial" | "failed" | "cancelled" | "expired";
type Status = "removed" | "present" | "unknown";
export type Review = {
  phase: Phase;
  round: number;
  results: Record<number, Status>;
  prior?: Record<number, Status>;
  totals?: { removed: number; present: number };
  deep?: RegistryCheckResult;
  deepPhase: Phase;
  deepRound: number;
  beforeExit?:boolean;
};
type Job = { reservation?: ReturnType<typeof scanReservation>; stopped: boolean };
type Store = {
  value: Review;
  job?: Job;
  deepJob?: Job;
  exitRevision: number;
  listeners: Set<() => void>;
  subscribe: (listener: () => void) => () => void;
  snapshot: () => Review;
};

const stores = new WeakMap<FullCleanupReport, Store>();
// Reports are immutable. Preserve original indices even for mixed outcomes.
const deletedRows = new WeakMap<FullCleanupReport, readonly number[]>();
export function deletedIds(report: FullCleanupReport) {
  let rows = deletedRows.get(report);
  if (!rows) {
    rows = (report.item_details ?? []).flatMap((d,i) => d.status === "deleted" ? [i] : []);
    deletedRows.set(report, rows);
  }
  return rows;
}

export function reviewStore(report: FullCleanupReport): Store {
  report = reviewSource(report);
  const current = stores.get(report);
  if (current) return current;
  const listeners = new Set<() => void>();
  const total = deletedIds(report).length;
  const store: Store = {
    listeners, exitRevision: 0, value: {
      phase: !report.report_id ? "legacy" : total !== report.deleted ? "failed" : total ? "ready" : "empty",
      results: {}, round: 0, deepPhase: "ready", deepRound: 0,
    },
    subscribe(listener) { listeners.add(listener); return () => {listeners.delete(listener);}; },
    snapshot: () => store.value,
  };
  stores.set(report,store);
  return store;
}

/** Called only after the dispatch observer matched the operation and target. */
export function retainObservedReview(previous:FullCleanupReport,updated:FullCleanupReport) {
  if (!previous.report_id || previous.report_id!==updated.report_id ||
      !previous.app_key || previous.app_key!==updated.app_key) return;
  const store=stores.get(previous);
  if (!store) return;
  stores.set(updated,store);
  // A native operation has one terminal exit. Duplicate observations can
  // share results but must not make a more recent full check look stale.
  if (store.exitRevision) return;
  store.exitRevision++;
  if (store.value.deepRound) publish(store,{beforeExit:true});
}

function publish(store: Store, patch: Partial<Review>) {
  store.value = {...store.value, ...patch};
  for (const listener of store.listeners) listener();
}

export function cancelReview(report: FullCleanupReport, deep = false) {
  const store = reviewStore(report);
  const job = deep ? store.deepJob : store.job;
  if (!job) return;
  job.stopped = true;
  job.reservation?.requestStop();
}

async function withScan<T>(job: Job, work: (id:number) => Promise<T>) {
  const id = await api.beginAssociationScan();
  const reservation = scanReservation(id);
  job.reservation = reservation;
  try {
    if (job.stopped) throw new Error("scan:cancelled");
    const result = await work(id);
    if (job.stopped) throw new Error("scan:cancelled");
    return result;
  } finally {
    job.reservation = undefined;
    reservation.release();
  }
}

function failed(error:unknown, job:Job, partial:boolean):Phase {
  const code = error instanceof Error ? error.message : String(error);
  if (code === "review:expired") return "expired";
  if (job.stopped || code === "scan:cancelled") return "cancelled";
  return partial ? "partial" : "failed";
}

export function beginReview(report: FullCleanupReport) {
  if (report.report_id && reviewStore(report).value.phase === "ready") void verifyReport(report);
}

/** Each chunk belongs to a single operation. Partial retries keep known facts. */
export async function verifyReport(report: FullCleanupReport, retry = false) {
  const store = reviewStore(report);
  const id = report.report_id;
  const old = store.value;
  const rows = deletedIds(report);
  if (!id || store.job || !rows.length || rows.length !== report.deleted || old.phase === "expired") return;
  const job: Job = {stopped:false};
  store.job = job;
  const pending = rows.filter(i => !retry || !old.results[i] || old.results[i] === "unknown");
  const results = retry ? {...old.results} : {} as Review["results"];
  const totals = retry ? {...(old.totals ?? countResults(rows, old.results))} : {removed:0, present:0};
  publish(store,{ phase:"running", totals:{...totals}, results:{...results}, round: retry && old.round ? old.round : old.round + 1,
    prior: retry ? old.prior : old.phase === "complete" ? old.results : undefined });
  try {
    for (let i = 0; i < pending.length; i += 64) {
      const chunk = pending.slice(i, i + 64);
      const response = await withScan(job, scan => api.verifyCleanupReport(id,chunk,scan));
      if (store.job !== job) return;
      if (response.length !== chunk.length || response.some((r,j) => r.row !== chunk[j] || !["removed","present","unknown"].includes(r.state))) {
        throw new Error("review:invalid");
      }
      for (const r of response) {
        results[r.row] = r.state;
        if (r.state !== "unknown") totals[r.state]++;
      }
      publish(store,{results:{...results}, totals:{...totals}});
    }
    publish(store,{phase:totals.removed + totals.present === rows.length ? "complete" : "partial"});
  } catch (error) {
    publish(store,{phase:failed(error,job,totals.removed + totals.present > 0)});
  } finally {store.job = undefined;}
}

export async function reviewRegistry(report:FullCleanupReport, retry = false) {
  const store = reviewStore(report);
  const id = report.report_id;
  const {deep,deepRound} = store.value;
  const startRevision = store.exitRevision;
  if (!id || store.deepJob || store.value.deepPhase === "expired") return;
  const sources = retry ? deep?.sources?.filter(s=>s.state!=="complete").map(s=>s.root) ?? [] : [];
  const job:Job = {stopped:false};
  store.deepJob=job;
  publish(store,{deepPhase:"running",deepRound: retry && deepRound ? deepRound : deepRound+1,deep:retry ? deep : undefined});
  try {
    const result = await withScan(job,scan=>api.reviewRegistrySources(id,sources,scan));
    if (store.deepJob !== job) return;
    const reads = new Map(result.sources?.map(source => [source.root, source]));
    if (reads.size !== (sources.length || 3) || reads.size !== result.sources?.length ||
        sources.some(root => !reads.has(root))) throw new Error("review:invalid");
    const all = sources.length && deep?.sources
      ? deep.sources.map(source => reads.get(source.root) ?? source)
      : [...reads.values()];
    // A partial read can add evidence. Only a complete view can retire prior hits.
    const replaced = [...reads.values()].filter(s => s.state === "complete").map(s => s.root.toUpperCase()+"\\");
    const retained = sources.length ? deep?.hits.filter(hit =>
      !replaced.some(prefix => hit.key.toUpperCase().startsWith(prefix))) ?? [] : [];
    const hits = [...new Map([...retained, ...result.hits].map(h => [h.key.toUpperCase(),h])).values()];
    publish(store,{
      deep:{sources:all,hits,scanned:all.reduce((sum,s)=>sum+s.scanned,0),
        truncated:result.truncated,timed_out:result.timed_out},
      // A delayed response cannot certify the state after the vendor exited.
      beforeExit:sources.length ? store.value.beforeExit : store.exitRevision !== startRevision,
      deepPhase:all.every(s=>s.state==="complete") ? "complete" : "partial",
    });
  } catch (error) {
    publish(store,{deepPhase:failed(error,job,!!(retry && deep?.sources?.some(s=>s.state==="complete")))});
  } finally { store.deepJob = undefined; }
}

function countResults(rows: readonly number[], results: Review["results"]) {
  const totals = {removed:0, present:0};
  for (const row of rows) {
    const status = results[row];
    if (status && status !== "unknown") totals[status]++;
  }
  return totals;
}

export function reviewCounts(report: FullCleanupReport, state:Review) {
  const rows = deletedIds(reviewSource(report));
  const {removed,present} = state.totals ?? countResults(rows,state.results);
  const unknown = Math.max(report.deleted, rows.length) - removed - present;
  const agreement = state.phase !== "complete" || !state.prior ? "unknown"
    : rows.some(i=>state.prior![i]!==state.results[i]) ? "changed" : present ? "stable" : "empty";
  return {removed,present,unknown,agreement};
}

/** A deliberately small export: no receipt, paths, newly seen names or arguments. */
export function auditEvidence(report: FullCleanupReport) {
  const state=reviewStore(report).value;
  const indices=projectionOf(report)?.indices;
  const rounds=reviewSessionFor(reviewSource(report))?.rounds ?? [];
  const last=rounds.at(-1);
  return {
    phase: state.phase, round:state.round, ...reviewCounts(report,state),
    scopes: deletedIds(report).map(i=>({row:i,kind:report.item_details[i]!.kind,
      scope:report.item_details[i]!.scope, result:state.results[indices?.[i] ?? i] ?? "unknown"})),
    registry: {before_exit:state.beforeExit, phase:state.deepPhase, round:state.deepRound, hits:state.deep?.hits.length, sources:state.deep?.sources},
    rescan: {rounds:rounds.length, complete:last?.complete, candidates:last?.items.length, omitted:last?.omitted},
  };
}
