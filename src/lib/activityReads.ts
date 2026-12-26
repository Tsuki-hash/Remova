import { useEffect, useMemo, useState } from "react";
import { api } from "./api";
import { backupRetentionExpiry } from "./backupSession";
import { gateStatus, pendingRevision, sharePendingRead } from "./pendingSources";

export const readBackups = sharePendingRead(async () => api.backupSessions());
export const readRecentHistory = sharePendingRead(async () => api.history());
export const readHistoryList = sharePendingRead(async () => api.history(true));
const readMoves = sharePendingRead(async () => api.pendingMigrations());
const readGate = sharePendingRead(async () => gateStatus(await api.rebootGateStatus()));
export const readRestart = (fresh = false) => readGate(pendingRevision(), fresh);
const readCurrentRestart = () => readRestart();

// Track each source independently. A slow inventory must never hide a
// completed restart check or prevent an explicit refresh.
export function useActivityRead<T>(scope: string | null, read: (scope: string) => Promise<T>, revision = 0) {
  // Leaving and returning to the same scope starts a new read. An old
  // empty answer cannot stand in for a new response after the inbox closes.
  const request = useMemo(() => ({scope, read, revision}), [scope, read, revision]);
  const [settled, setSettled] = useState<{ request: typeof request; data?: T; failed: boolean; receivedAt: number }>();
  useEffect(() => {
    const {scope, read} = request;
    if (scope === null) return;
    let current = true;
    void read(scope).then(data => {
      if (current) setSettled({ request, data, failed: false, receivedAt: Date.now() });
    }, () => {
      if (current) setSettled({ request, failed: true, receivedAt: Date.now() });
    });
    return () => { current = false; };
  }, [request]);
  return settled?.request === request ? settled : undefined;
}

export function useTaskSources(scope: string | null, revision = 0, gateScope = scope) {
  const gate = useActivityRead(gateScope, readCurrentRestart, revision);
  const moves = useActivityRead(scope, readMoves, revision);
  const backups = useActivityRead(scope, readBackups, revision);
  const backupCount = useMemo(() => {
    if (!backups?.data) return 0;
    const latest = backups.receivedAt / 1000 + 86400;
    return backups.data.filter(session => (backupRetentionExpiry(session) ?? Infinity) <= latest).length;
  }, [backups]);
  return {
    gate: gate?.failed ? "unknown" : gate?.data,
    migrations: moves?.data?.entries ?? [],
    backupCount,
    incomplete: Boolean(backups?.failed || moves?.failed || moves?.data?.incomplete),
    loading: !gate || !moves || !backups,
  };
}
