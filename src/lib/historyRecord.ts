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
  app_name: string;
  deleted: number;
  failed: number;
  backup_dir?: string;
  created_at?: string;
};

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
export function historyRecordDetail(
  row: RecordLike,
  history: readonly RecordLike[],
  L: Strings,
): string {
  const when = historyWhen(row.created_at);
  const parts = [when, L.histRow(row.deleted, row.failed)].filter(Boolean);
  const twin = (other: RecordLike) =>
    other !== row
    && other.app_name === row.app_name
    && historyWhen(other.created_at) === when
    && other.deleted === row.deleted
    && other.failed === row.failed;
  if (history.some(twin)) {
    const folder = (row.backup_dir ?? "").split(/[\\/]/).pop();
    parts.push(folder || L.historyRecordRef(String(row.id ?? "").slice(-6)));
  }
  return parts.join(" · ");
}
