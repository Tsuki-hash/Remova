/**
 * Tells one cleanup history record from another of the same app.
 *
 * History keeps whole seconds, but the list used to name a record by its app
 * and its minute. Two cleanups of one app inside that minute — a retried run,
 * for instance — then had the same delete button and the same confirmation.
 */
import type { Strings } from "../i18n";
import { historyDate } from "./format";

type RecordLike = {
  id?: string;
  partial_cache?: import("../types").HistoryEntry["partial_cache"];
  app_name: string;
  deleted: number;
  failed: number;
  backup_dir?: string;
  created_at?: string;
};

export function cacheHistoryDetail(row: RecordLike, L: Strings) {
  const partial = row.partial_cache;
  if (!partial) return "";
  const reason = partial.reason === "changed" ? L.cacheChanged
    : partial.reason === "access" ? L.cacheAccessDenied
    : partial.reason === "io" ? L.cacheIoError
    : partial.reason === "locked" ? L.reportFileBusy
    : partial.reason === "backup" ? L.cacheBackupFailed
    : partial.reason === "stopped" ? L.cacheStopped
    : partial.reason === "shared" ? L.cacheShared : L.cacheUncertain;
  return L.cachePartialCount(partial.removed) + " · " + reason;
}

/** The record's time to the second, or an empty string for a legacy row. */
export function historyWhen(raw?: string): string {
  const d = historyDate(raw);
  if (!d) return "";
  const pad = (x: number) => String(x).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}

/**
 * What distinguishes `row` from the other records of the same app in
 * `history`: its time to the second and its result. A row that matches another
 * on both, or has no time at all, also gets its backup folder — or, without
 * one, a stable part of its record ID.
 */
function detailKey(row: RecordLike, when: string) {
  return JSON.stringify([row.app_name, when, row.deleted, row.failed]);
}
function suffix(row:RecordLike,L:Strings) {
  return (row.backup_dir ?? "").split(/[\\/]/).pop() || L.historyRecordRef(String(row.id ?? "").slice(-6));
}
export function historyIndex(history: readonly RecordLike[],L:Strings) {
  const times = new Map<RecordLike, string>();
  const counts=new Map<string,number>();
  const labels=new Map<string,number>();
  for(const row of history) {
    const when = historyWhen(row.created_at);
    times.set(row, when);
    const key = detailKey(row, when);
    const label=key+suffix(row,L);
    counts.set(key,(counts.get(key)??0)+1);
    labels.set(label,(labels.get(label)??0)+1);
  }
  return { counts, labels, times };
}
export function historyRecordDetail(
  row: RecordLike,
  history: readonly RecordLike[],
  L: Strings,
  index=historyIndex(history,L),
): string {
  const when = index.times.get(row) ?? historyWhen(row.created_at);
  const parts = [when, L.histRow(row.deleted, row.failed), cacheHistoryDetail(row, L)].filter(Boolean);
  const key = detailKey(row, when);
  if ((index.counts.get(key)??0)>1) {
    const label=suffix(row,L);
    parts.push(label);
    if ((index.labels.get(key+label)??0)>1 && row.id) parts.push(L.historyRecordRef(row.id));
  }
  return parts.join(" · ");
}

/** Old records identify only a name. Never guess a publisher from a current install. */
export function visibleHistory<T extends RecordLike>(row:T, names:readonly string[] | null | undefined, label:string):T {
  const title=row.app_name.trim().toLowerCase();
  if (names !== null && !names?.some(name=>name && name.trim().toLowerCase()===title)) return row;
  return {...row, app_name:label, backup_dir:""};
}
