import type { FullCleanupReport, RegistryCheckResult } from "../types";
import { api } from "./api";
import { reviewSessionFor } from "./rescanRounds";

type Phase = "legacy" | "empty" | "ready" | "running" | "complete" | "partial" | "failed" | "cancelled" | "expired";
type Status = "removed" | "present" | "unknown";
export type Review = {
  phase: Phase;
  round: number;
  results: Record<number, Status>;
  prior?: Record<number, Status>;
  deep?: RegistryCheckResult;
  deepPhase: Phase;
  deepRound: number;
};
type Job = { id?: number; stopped: boolean };
type Store = {
  value: Review;
  job?: Job;
  deepJob?: Job;
  listeners: Set<() => void>;
  subscribe: (listener: () => void) => () => void;
  snapshot: () => Review;
};

const stores = new WeakMap<FullCleanupReport, Store>();
export function deletedIds(report: FullCleanupReport) {
  return (report.item_details ?? []).flatMap((d,i) => d.status === "deleted" ? [i] : []);
}

export function reviewStore(report: FullCleanupReport): Store {
  const current = stores.get(report);
  if (current) return current;
  const listeners = new Set<() => void>();
  const total = deletedIds(report).length;
  const store: Store = {
    listeners, value: {
      phase: !report.report_id ? "legacy" : total !== report.deleted ? "failed" : total ? "ready" : "empty",
      results: {}, round: 0, deepPhase: "ready", deepRound: 0,
    },
    subscribe(listener) { listeners.add(listener); return () => {listeners.delete(listener);}; },
    snapshot: () => store.value,
  };
  stores.set(report,store);
  return store;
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
  if (job.id !== undefined) void api.cancelAssociationScan(job.id).catch(() => {});
}

async function withScan<T>(job: Job, work: (id:number) => Promise<T>) {
  const id = await api.beginAssociationScan();
  job.id = id;
  try {
    if (job.stopped) throw new Error("scan:cancelled");
    const result = await work(id);
    if (job.stopped) throw new Error("scan:cancelled");
    return result;
  } finally {
    job.id = undefined;
    void api.cancelAssociationScan(id).catch(() => {});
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
  publish(store,{ phase:"running", results:{...results}, round: retry && old.round ? old.round : old.round + 1,
    prior: retry ? old.prior : old.phase === "complete" ? old.results : undefined });
  try {
    for (let i = 0; i < pending.length; i += 64) {
      const chunk = pending.slice(i, i + 64);
      const response = await withScan(job, scan => api.verifyCleanupReport(id,chunk,scan));
      if (store.job !== job) return;
      if (response.length !== chunk.length || response.some((r,j) => r.row !== chunk[j] || !["removed","present","unknown"].includes(r.state))) {
        throw new Error("review:invalid");
      }
      for (const r of response) results[r.row] = r.state;
      publish(store,{results:{...results}});
    }
    publish(store,{phase:rows.every(i => results[i] !== "unknown") ? "complete" : "partial"});
  } catch (error) {
    publish(store,{phase:failed(error,job,Object.values(results).some(s=>s!=="unknown"))});
  } finally {store.job = undefined;}
}

export async function reviewRegistry(report:FullCleanupReport, retry = false) {
  const store = reviewStore(report);
  const id = report.report_id;
  const {deep,deepRound} = store.value;
  if (!id || store.deepJob || store.value.deepPhase === "expired") return;
  const sources = retry ? deep?.sources?.filter(s=>s.state!=="complete").map(s=>s.root) ?? [] : [];
  const job:Job = {stopped:false};
  store.deepJob=job;
  publish(store,{deepPhase:"running",deepRound: retry && deepRound ? deepRound : deepRound+1,deep:retry ? deep : undefined});
  try {
    const result = await withScan(job,scan=>api.reviewRegistrySources(id,sources,scan));
    if (store.deepJob !== job) return;
    if (!result.sources?.length || (!sources.length && result.sources.length !== 3) || (sources.length && sources.some(root=>!result.sources?.some(s=>s.root===root)))) throw new Error("review:invalid");
    const retained = deep?.sources?.filter(s=>sources.length && !sources.includes(s.root)) ?? [];
    const all=[...retained,...result.sources];
    const hits = [...(deep?.hits.filter(h=>retained.some(s=>h.key.startsWith(s.root+"\\"))) ?? []),...result.hits];
    publish(store,{
      deep:{sources:all,hits,scanned:all.reduce((sum,s)=>sum+s.scanned,0),
        truncated:result.truncated,timed_out:result.timed_out},
      deepPhase:all.every(s=>s.state==="complete") ? "complete" : "partial",
    });
  } catch (error) {
    publish(store,{deepPhase:failed(error,job,!!(retry && deep?.sources?.some(s=>s.state==="complete")))});
  } finally { store.deepJob = undefined; }
}

export function reviewCounts(report: FullCleanupReport, state:Review) {
  const rows = deletedIds(report);
  const removed = rows.filter(i=>state.results[i]==="removed").length;
  const present = rows.filter(i=>state.results[i]==="present").length;
  const unknown = Math.max(report.deleted, rows.length) - removed - present;
  const agreement = state.phase !== "complete" || !state.prior ? "unknown"
    : rows.some(i=>state.prior![i]!==state.results[i]) ? "changed" : present ? "stable" : "empty";
  return {removed,present,unknown,agreement};
}

/** A deliberately small export: no receipt, paths, newly seen names or arguments. */
export function auditEvidence(report: FullCleanupReport) {
  const state=reviewStore(report).value;
  const rounds=reviewSessionFor(report)?.rounds ?? [];
  const last=rounds.at(-1);
  return {
    phase: state.phase, round:state.round, ...reviewCounts(report,state),
    scopes: deletedIds(report).map(i=>({row:i,kind:report.item_details[i]!.kind,
      scope:report.item_details[i]!.scope, result:state.results[i] ?? "unknown"})),
    registry: {phase:state.deepPhase, round:state.deepRound, hits:state.deep?.hits.length, sources:state.deep?.sources},
    rescan: {rounds:rounds.length, complete:last?.complete, candidates:last?.items.length, omitted:last?.omitted},
  };
}
