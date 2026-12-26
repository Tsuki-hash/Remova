import { useEffect, useState } from "react";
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
  const [settled, setSettled] = useState<{ scope: string; revision: number; data?: T; failed: boolean; receivedAt: number }>();
  useEffect(() => {
    if (scope === null) return;
    let current = true;
    void read(scope).then(data => {
      if (current) setSettled({ scope, revision, data, failed: false, receivedAt: Date.now() });
    }, () => {
      if (current) setSettled({ scope, revision, failed: true, receivedAt: Date.now() });
    });
    return () => { current = false; };
  }, [scope, read, revision]);
  return settled?.scope === scope && settled.revision === revision ? settled : undefined;
}

export function useTaskSources(scope: string | null, revision = 0, gateScope = scope) {
  const gate = useActivityRead(gateScope, readCurrentRestart, revision);
  const moves = useActivityRead(scope, readMoves, revision);
  const backups = useActivityRead(scope, readBackups, revision);
  const latest = (backups?.receivedAt ?? 0) / 1000 + 86400;
  return {
    gate: gate?.failed ? "unknown" : gate?.data,
    migrations: moves?.data?.entries ?? [],
    backupCount: backups?.data?.filter(session =>
      (backupRetentionExpiry(session) ?? Infinity) <= latest).length ?? 0,
    incomplete: Boolean(backups?.failed || moves?.failed || moves?.data?.incomplete),
    loading: !gate || !moves || !backups,
  };
}
