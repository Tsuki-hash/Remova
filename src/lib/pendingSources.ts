import { space } from "./spaceMeter";
import { useMemo, useSyncExternalStore } from "react";
import type { IgnoreLists, PendingMigration } from "./api";
import type { Strings } from "../i18n";
import { getHistoryRevision, subscribeHistoryRevision } from "./historyRevision";

const changesPending = new Set([
  "ignore_publisher", "ignore_app_name", "unignore_publisher", "unignore_app_name",
  "unignore_path", "apply_ignore_suggestions",
  "remove_npm_globals", "delete_firewall_rules",
  "reset_corrupt_uninstall_reviews", "dismiss_pending_uninstall_review", "clear_corrupt_reboot_gate",
  "run_official_uninstall", "delete_backup_session", "restore_session_by_name", "migrate_copy",
  "migrate_cutover", "migrate_finish", "migrate_rollback", "dismiss_migration_reminder", "cleanup_broken_install",
]);

export function migrationReminderText(move: PendingMigration, labels: Strings) {
  if (move.manual_only) return labels.pendingMoveManualVolume;
  switch (move.state) {
    case "copy_pending": return labels.pendingMoveCopyPending;
    case "copied": return move.source_restored ? labels.pendingMoveRestored : labels.pendingMoveCopied;
    case "cutover": return labels.pendingMoveCutover;
    case "cleanup_pending": return labels.pendingMoveCleanup;
    case "recovery_pending": return labels.pendingMoveRecover;
    default: return labels.pendingMoveCheck;
  }
}
let generation = 0;
const listeners = new Set<() => void>();
const subscribe = (fn: () => void) => {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
};
export const pendingRevision = () => JSON.stringify([getHistoryRevision(), generation]);
export function refreshPending() {
  generation++;
  listeners.forEach(fn => fn());
}
// Only an explicit refresh discards the user's last verification. Background
// reads after a failed write must preserve the error for the same reminder.
let manualRefresh = 0;
export function refreshPendingFromUser() {
  manualRefresh++;
  refreshPending();
}
export const readManualRefresh = () => manualRefresh;
export function usePendingRefresh() {
  return useSyncExternalStore(subscribe, readManualRefresh);
}

// Vendor observation affects every broken-registration row. Publish the
// transition even when the initiating panel is no longer mounted.
const vendorChanges = new Set<() => void>();
export function onVendorChange(read: () => void) {
  vendorChanges.add(read);
  return () => { vendorChanges.delete(read); };
}
export function vendorChanged() {
  space.invalidate();
  refreshPending();
  vendorChanges.forEach(read => read());
}

export function watchPendingWrite<T>(command: string, operation: Promise<T>) {
  return changesPending.has(command) ? operation.finally(refreshPending) : operation;
}

// Each account has its own app process. Keep only in-flight reads, never a
// persisted result. A new projection or write must not join a previous read.
const scopeKey = (history: ReturnType<typeof getHistoryRevision>, revision: number, rules?: IgnoreLists) =>
  JSON.stringify([history, revision, rules?.names, rules?.publishers, rules?.paths]);

export const currentPendingScope = (rules?: IgnoreLists) => scopeKey(getHistoryRevision(), generation, rules);

export function usePendingScope(rules?: IgnoreLists) {
  const history = useSyncExternalStore(subscribeHistoryRevision, getHistoryRevision);
  const revision = useSyncExternalStore(subscribe, () => generation);
  return useMemo(() => scopeKey(history, revision, rules), [history, revision, rules]);
}

export function sharePendingRead<T>(read: () => Promise<T>) {
  const inFlight = new Map<string, Promise<T>>();
  return (scope: string, refresh = false) => {
    const existing = inFlight.get(scope);
    if (!refresh && existing) return existing;
    const request = read().finally(() => {
      if (inFlight.get(scope) === request) inFlight.delete(scope);
    });
    inFlight.set(scope, request);
    return request;
  };
}

export function gateStatus(value: unknown) {
  return value === "clear" || value === "pending" || value === "corrupt" ? value : "unknown";
}
