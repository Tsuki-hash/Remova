import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api } from "../lib/api";
import { useLocationLabel, useOpenLocation } from "../hooks/useOpenLocation";
import { diagnostic, type Diagnostic } from "../hooks/useDiagnostic";
import { cleanupItemReasonText } from "../lib/cleanupFeedback";
import { backendErrorText } from "../lib/backendText";
import { requestConfirmEx } from "../lib/confirm";
import { t } from "../i18n";
import { isKnownNonElevated, offerElevatedRestart } from "../lib/elevate";
import { cssStyles as css } from "../styles";
import type { ItemDetail, LockingProcess } from "../types";

type LockState = { procs: LockingProcess[]; error?: Diagnostic; pending?: boolean };

function lockFailure(error: unknown, key: "lockDiagnoseFailed" | "lockEndFailed" | "lockRetryFailed" | "lockRescanFailed") {
  if ((error instanceof Error ? error.message : error) === "lock:unverified") return () => t().lockUnverified;
  const reason = diagnostic(error);
  return () => t()[key](backendErrorText(reason()));
}

function imageUnderRoot(image: string | undefined, root: string | undefined): boolean {
  if (!image || !root) return false;
  const img = image.replace(/\//g, "\\").toLowerCase();
  const base = root.replace(/\//g, "\\").toLowerCase().replace(/\\+$/, "");
  const segments = img.split("\\");
  return img.endsWith(".exe")
    && !segments.includes("..")
    && !segments.includes(".")
    && img.startsWith(`${base}\\`);
}

function pathDepth(path: string): number {
  return path.replace(/\//g, "\\").split("\\").filter(Boolean).length;
}

/** Containing directory for a failed file in an app-less cleanup. Mirrors the
 * backend's `is_safe_fs` depth rule (drive + at least two segments), so a
 * shallow parent never renders a button the server will reject. */
function parentDirOf(path: string): string | undefined {
  const cut = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  const parent = cut > 2 ? path.slice(0, cut) : undefined;
  return parent && pathDepth(parent) >= 3 ? parent : undefined;
}

function safeOwnerPath(path: string): string | undefined {
  return pathDepth(path) >= 3 ? path : undefined;
}

// The parent owns the whole retry, including any pending process stop.
type BeginRetry = () => { dispatch(): boolean; finish(): void } | null;

function ResultGroup({
  label,
  items,
  outcome,
  expanded,
  onRetry,
  beginRetry,
  onRescan,
  retryBusy,
  lockRoot,
  allowElevatedRestart = true,
}: {
  label: string;
  items: ItemDetail[];
  outcome?: string;
  expanded: boolean;
  onRetry?: (paths: string[]) => void | Promise<void>;
  onRescan?: () => void;
  retryBusy?: boolean;
  beginRetry?: BeginRetry;
  lockRoot?: string;
  allowElevatedRestart?: boolean;
}) {
  const L = t();
  const [limit, setLimit] = useState(50);
  const {open, error: openError} = useOpenLocation(null);
  const locationLabel = useLocationLabel(outcome === "failed" ? items : null);
  const [lockInfo, setLockInfo] = useState<Record<string, LockState>>({});
  const [canRestartElevated, setCanRestartElevated] = useState(false);
  const failedForPermissions = allowElevatedRestart && items.some(item =>
    item.status === "failed" && cleanupItemReasonText(item.message, L) === L.reportPermissionDenied);
  useEffect(() => {
    if (!failedForPermissions) return;
    let mounted = true;
    void isKnownNonElevated().then(allowed => {
      if (mounted) setCanRestartElevated(allowed);
    });
    return () => { mounted = false; };
  }, [failedForPermissions]);
  const diagnosing = useRef(new Set<string>());
  const stopping = useRef<AbortController | null>(null);
  const [ending, setEnding] = useState(false);
  useLayoutEffect(() => () => {
    diagnosing.current.clear();
    stopping.current?.abort();
  }, []);

  const diagnose = async (path: string) => {
    if (retryBusy || stopping.current || diagnosing.current.has(path)) return;
    diagnosing.current.add(path);
    setLockInfo(prev => ({ ...prev, [path]: { procs: [], pending: true } }));
    try {
      const procs = await api.diagnoseLockedPath(path);
      if (diagnosing.current.has(path)) setLockInfo(prev => ({ ...prev, [path]: { procs } }));
    } catch (error) {
      if (diagnosing.current.has(path)) setLockInfo(prev => ({
        ...prev, [path]: { procs: [], error: lockFailure(error, "lockDiagnoseFailed") },
      }));
    } finally {
      diagnosing.current.delete(path);
    }
  };
  const followUp = onRetry ? {
    label: L.lockEndRetry, message: L.lockEndMessage, failure: "lockRetryFailed" as const,
    run: (path: string) => onRetry([path]),
  } : onRescan ? {
    label: L.lockEndRescan, message: L.lockRescanMessage, failure: "lockRescanFailed" as const,
    run: onRescan,
  } : null;

  const endAndContinue = async (itemPath: string, proc: LockingProcess, root: string | undefined) => {
    if (!root || !proc.path || !proc.confirmation || !followUp || retryBusy || stopping.current ||
        diagnosing.current.has(itemPath) || !lockInfo[itemPath]?.procs.includes(proc)) return;
    const attempt = beginRetry?.();
    if (attempt === null) return;
    const controller = new AbortController();
    const { signal } = controller;
    stopping.current = controller;
    setEnding(true);
    let ended = false;
    try {
      const ok = await requestConfirmEx({
        title: L.lockEndTitle,
        message: followUp.message(proc.name, proc.pid),
        targets: [itemPath, proc.path],
        targetsLabel: L.actionDetails,
        confirmLabel: L.lockEndConfirm,
        danger: true,
        holdMs: 600,
        signal,
      });
      if (!ok.ok || signal.aborted || (attempt && !attempt.dispatch())) return;
      await api.endLockingProcess(proc.pid, proc.path, itemPath, proc.confirmation);
      // A new report or closing the view retires the old continuation.
      if (signal.aborted) return;
      ended = true;
      setLockInfo(prev => {
        const next = { ...prev };
        delete next[itemPath];
        return next;
      });
      await followUp.run(itemPath);
    } catch (error) {
      if (signal.aborted) return;
      const failure = lockFailure(error, ended ? followUp.failure : "lockEndFailed");
      setLockInfo(prev => ({ ...prev, [itemPath]: { procs: [], error: failure } }));
    } finally {
      attempt?.finish();
      if (stopping.current === controller) {
        stopping.current = null;
        if (!signal.aborted) setEnding(false);
      }
    }
  };
  const failed = items.filter((item) => item.status === "failed");
  const retry = async () => {
    if (!onRetry || retryBusy || stopping.current) return;
    const attempt = beginRetry?.();
    if (attempt === null) return;
    try {
      if (!attempt || attempt.dispatch()) await onRetry(failed.map(item => item.path));
    } finally {
      attempt?.finish();
    }
  };
  return <details data-cleanup-outcome={outcome} open={expanded} style={{ marginTop: 8 }}>
    <summary>{label} · {items.length}</summary>
    {openError && <p role="alert" style={css.exactTarget}>{openError}</p>}
    {onRetry && failed.length > 0 && (
      <button
        type="button"
        style={{ ...css.btnGhost, height: 26, fontSize: 12, marginTop: 4 }}
        disabled={retryBusy || ending}
        onClick={() => void retry()}
      >
        {L.retryFailedItems} ({failed.length})
      </button>
    )}
    {/* the scroll box is reachable by keyboard so a long failure list can
        be paged with the arrow keys instead of only by mouse wheel. */}
    <div tabIndex={0} role="group" aria-label={`${label} · ${items.length}`}
      style={{ maxHeight: "min(320px, 45vh)", overflow: "auto" }}>
      {items.slice(0, limit).map((item, index) => {
        const canLocate = ["file", "dir", "path"].includes(item.kind) && /^[a-z]:[\\/]/i.test(item.path)
          && !item.path.includes('"') && ![...item.path].some(char => char.charCodeAt(0) < 32);
        const reason = cleanupItemReasonText(item.message, L);
        const canDiagnose = item.status === "failed" && canLocate && ["dir", "file"].includes(item.kind)
          && reason !== L.reportPermissionDenied && reason !== L.reportReadOnly;
        const lock = canDiagnose ? lockInfo[item.path] : undefined;
        // App cleanups authorize the install root; orphan cleanups authorize
        // the reported directory (or the failed file's parent). The backend
        // authorization map remains authoritative.
        const fallbackRoot =
          item.kind === "dir"
            ? safeOwnerPath(item.path)
            : item.kind === "file"
              ? parentDirOf(item.path)
              : undefined;
        const effectiveLockRoot = lockRoot || fallbackRoot;
        const multiple = items.length > 1;
        const target = locationLabel(item.path, index);
        const multipleProcesses = lock && lock.procs.filter(proc => proc.confirmation && imageUnderRoot(proc.path, effectiveLockRoot)).length > 1;
        return <div key={`${item.path}-${index}`} style={{ padding: "6px 0", borderBottom: "1px solid var(--border)" }}>
          {item.scope && <span>{item.scope === "User" ? L.rvScopeUser : L.rvScopeMachine}</span>}
          <code style={{ display: "block", whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>{item.path}</code>
          {item.message && <div>{reason}</div>}
          {item.status === "failed" && <button style={{ ...css.btnGhost, height: 28 }} disabled={!canLocate}
            title={canLocate ? item.path : L.reportLocateUnavailable} aria-label={`${L.openLocation}: ${target}`}
            onClick={() => void open(item.path)}>{L.openLocation}</button>}
          {allowElevatedRestart && item.status === "failed" && canRestartElevated && cleanupItemReasonText(item.message, L) === L.reportPermissionDenied && (
            <button type="button" style={{ ...css.btnGhost, height: 28 }}
              onClick={() => void offerElevatedRestart(L.reportElevateRetry)}>
              {L.elevateAskOk}
            </button>
          )}
          {canDiagnose && (
            <button type="button" style={{ ...css.btnGhost, height: 28 }}
              disabled={retryBusy || ending || lock?.pending} aria-busy={lock?.pending}
              aria-label={multiple ? L.lockDiagnose + " · " + target : undefined}
              onClick={() => void diagnose(item.path)}>{L.lockDiagnose}</button>
          )}
          {lock && (
            <div style={css.muted}>
              {lock.pending ? L.loadingGeneric : lock.error
                ? lock.error()
                : lock.procs.length === 0
                  ? L.lockDiagnoseEmpty
                  : <>
                    {lock.procs.some(proc => !proc.confirmation) && <div>{L.lockUnverified}</div>}
                    {lock.procs.map((proc) => (
                      <div key={proc.pid}>
                        {proc.name} ({proc.pid})
                        {proc.path ? <code style={{ marginLeft: 6 }}>{proc.path}</code> : null}
                        {reason === L.reportFileBusy && followUp && proc.confirmation && imageUnderRoot(proc.path, effectiveLockRoot) && (
                          <button
                            style={{ ...css.btnGhost, height: 24, marginLeft: 6 }}
                            aria-label={multiple || multipleProcesses
                              ? [followUp.label, target, proc.name, "PID " + proc.pid].join(" · ") : undefined}
                            disabled={retryBusy || ending}
                            onClick={() => void endAndContinue(item.path, proc, effectiveLockRoot)}
                          >
                            {followUp.label}
                          </button>
                        )}
                      </div>
                    ))}
                  </>}
            </div>
          )}
          {item.status === "failed" && !canLocate && <span style={css.muted}>{L.reportLocateUnavailable}</span>}
          {item.message && <details><summary>{L.reportItemDetails}</summary>
            <pre style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>{item.message}</pre></details>}
        </div>;
      })}
    </div>
    {items.length > limit && <button style={css.btnGhost} onClick={() => setLimit(n => n + 50)}>{L.reportShowMore(items.length - limit)}</button>}
  </details>;
}

/**
 * Grouped per-item cleanup outcome. Rendered inline by the software report panel
 * and, by the scoped specialty panels — the toast is gone after a
 * few seconds but a user who cleared 20 caches with 3 failures still needs to
 * know *which* 3, why, and what to do about them.
 */
export function CleanupResultDetails({
  owner,
  items,
  title,
  onRetry,
  beginRetry,
  onRescan,
  retryBusy,
  lockRoot,
  expandSkipped = false,
  allowElevatedRestart,
}: {
  /** Original report object, even when the visible rows are projected. */
  owner?: object;
  items: ItemDetail[];
  /** Rendered as a heading; omit inside a container that already labels the block. */
  title?: string;
  /** Retry the given failed paths; omit to hide the retry affordance. */
  onRetry?: (paths: string[]) => void | Promise<void>;
  /** Safe fallback after ending a process when the caller cannot retry directly. */
  onRescan?: () => void;
  retryBusy?: boolean;
  beginRetry?: BeginRetry;
  /** Install directory that bounds which locking processes may be ended. */
  lockRoot?: string;
  expandSkipped?: boolean;
  allowElevatedRestart?: boolean;
}) {
  const L = t();
  // Keep view state for a language change, but never carry an open error
  // or a set of locking processes across different cleanup reports.
  const [instance, setInstance] = useState({ owner, revision: 0 });
  if (instance.owner !== owner) setInstance({ owner, revision: instance.revision + 1 });
  const reportKey = useMemo(() => JSON.stringify([instance.revision, lockRoot, items]),
    [instance.revision, lockRoot, items]);
  const groups = [["failed", L.reportFailed], ["delayed", L.reportPendingReboot], ["skipped", L.reportSkipped],
    ["deleted", L.reportDeleted], ["planned", L.dryRunPlanned]] as const;
  const known = new Set<string>(groups.map(([status]) => status));
  const other = items.filter(item => !known.has(item.status));
  return <div key={reportKey} style={{ color: "var(--muted)", fontSize: 12 }}>
    {title && <h3 style={{ margin: "8px 0 0", fontSize: 13, fontWeight: 650, color: "var(--fg)" }}>{title}</h3>}
    {groups.map(([status, label]) => {
      const entries = items.filter(item => item.status === status);
      return entries.length ? <ResultGroup key={status} label={label} items={entries} outcome={status}
        expanded={status === "failed" || (expandSkipped && status === "skipped")}
        beginRetry={status === "failed" ? beginRetry : undefined}
        onRetry={status === "failed" ? onRetry : undefined}
        onRescan={status === "failed" ? onRescan : undefined}
        allowElevatedRestart={allowElevatedRestart}
        retryBusy={retryBusy} lockRoot={lockRoot} /> : null;
    })}
    {!!other.length && <ResultGroup label={L.reportOtherResults} items={other} expanded={false} />}
  </div>;
}
