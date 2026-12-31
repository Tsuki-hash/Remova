import { ToolPageHeader } from "./ToolPage";
import { BackButton } from "./ui/BackButton";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { api } from "../lib/api";
import { t, formatSize } from "../i18n";
import { cssStyles as css } from "../styles";
import { formatError } from "../lib/format";
import { backendErrorText } from "../lib/backendText";
import { requestConfirmEx } from "../lib/confirm";
import { toast } from "../lib/toast";
import type { MigrationPlan, MigrationState, MigrationStatus, MigrationRollbackReport } from "../types";

const REJECTION_TEXT: Record<string, string> = {
  source_short_name: "migrateRejSourceShortName",
  source_missing: "migrateRejSourceMissing",
  source_is_reparse: "migrateRejSourceReparse",
  same_path: "migrateRejSamePath",
  nested_paths: "migrateRejNested",
  source_protected_tree: "migrateRejProtected",
  backup_protected_tree: "migrateRejProtected",
  migration_library_changed: "migrateRejLibraryChanged",
  migration_junction_unverified: "migrateRejJunctionChanged",
  source_cmd_metachar: "migrateRejSourceCharacters",
  target_cmd_metachar: "migrateRejTargetCharacters",
  backup_cmd_metachar: "migrateRejBackupCharacters",
  backup_not_local_fixed: "migrateRejBackupDrive",
  backup_ancestor_reparse: "migrateRejBackupLink",
  backup_is_reparse: "migrateRejBackupLink",
  backup_missing: "migrateRejBackupMissing",
  backup_not_directory: "migrateRejBackupType",
  target_missing: "migrateRejDestinationMissing",
  target_not_directory: "migrateRejDestinationType",
  source_msix: "migrateRejMsix",
  source_squirrel_updater: "migrateRejSquirrel",
  backup_path_taken: "migrateRejBackupTaken",
  target_not_local_fixed: "migrateRejTargetDrive",
  target_parent_missing: "migrateRejTargetParent",
  target_is_reparse: "migrateRejTargetReparse",
  target_not_empty: "migrateRejTargetNotEmpty",
  target_migration_conflict: "migrateRejTargetClaimed",
  target_migration_unverified: "migrateRejTargetUnverified",
  migration_record_store: "migrateRecordStore",
  target_migration_capacity: "migrateHistoryFull",
  source_too_many_files: "migrateRejTooMany",
  source_tree_too_deep: "migrateRejTreeTooDeep",
  target_directory_permissions_differ: "migrateRejDirectoryPermissionsDiffer",
  source_unreadable: "migrateRejSourceUnreadable",
  source_hardlinks: "migrateRejHardlinks",
  source_not_local_fixed: "migrateRejSourceDrive",
  source_ancestor_reparse: "migrateRejAncestorReparse",
  target_ancestor_reparse: "migrateRejAncestorReparse",
  target_protected_tree: "migrateRejTargetProtected",
  target_not_enough_space: "migrateRejNoSpace",
  target_space_unknown: "migrateRejSpaceUnknown",
  target_publication_unsupported: "migrateRejPublicationUnsupported",
  source_directory_streams_unsupported: "migrateRejDirectoryStreams",
  source_efs_unsupported: "migrateRejEfs",
  target_efs_unsupported: "migrateRejTargetEfs",
  source_child_reparse: "migrateRejSourceChildReparse",
  migration_volume_unsupported: "migrateRejVolumeType",
  migration_compressed_unsupported: "migrateRejCompression",
  migration_case_sensitive_unsupported: "migrateRejCaseSensitive",
  migration_directory_mode_unavailable: "migrateRejDirectoryMode",
};

const CLEANUP_PENDING_PREFIX = "migrate:cleanup_pending:";
const ADMISSION_PREFIXES = ["admission refused:", "refusing to finish:", "refusing to roll back:"];

// Match the spelling rules of migration_path_key for ordinary local paths.
// This key is only for in-memory notices. File operations and confirmations
// always use the user's original pair and the backend's identity checks.
function migrationChannel(source: string, target: string) {
  const key = (path: string) => path.trim().split(/[\\/]+/)
    .filter(segment => segment !== ".").join("\\").replace(/\\+$/, "").toLowerCase();
  return JSON.stringify(["migration", key(source), key(target)]);
}

// Only the backend can provide a verified alternate spelling. Notice keys
// never replace either path in an operation or confirmation.
function noticeChannel(value: unknown, fallback: string): string {
  if (!Array.isArray(value) || value.length !== 2) return fallback;
  const source: unknown = value[0];
  const target: unknown = value[1];
  return typeof source === "string" && source.trim() && typeof target === "string" && target.trim()
    ? migrationChannel(source, target) : fallback;
}

function pendingNotice(payload: string, target: string, channel: string) {
  const L = t();
  const details = (pending:string, active:string, reason:string) =>
    [L.migratePendingFolder, pending, L.migrateTarget, active, backendErrorText(reason)].filter(Boolean).join("\n");

  if (payload.startsWith("{")) {
    try {
      const data: unknown = JSON.parse(payload);
      if (data && typeof data === "object" && "pending" in data && "target" in data && "reason" in data &&
          typeof data.pending === "string" && data.pending && typeof data.target === "string" && data.target &&
          typeof data.reason === "string") {
        return {
          detail: details(data.pending, data.target, data.reason),
          channel: noticeChannel("notice_paths" in data ? data.notice_paths : undefined, channel),
        };
      }
    } catch {
      // Leave unrecognized diagnostics intact for recovery.
    }
  }
  // Earlier versions included the exact submitted target at the end. Match
  // that suffix as a whole; punctuation in a path is never a field delimiter.
  const active = target.trim();
  const suffix = ". The live target remains at " + active + ".";
  const split = payload.indexOf(": ");
  if (active && split > 2 && payload.endsWith(suffix) && split + 2 <= payload.length - suffix.length) {
    return {detail: details(payload.slice(0, split), active, payload.slice(split + 2, -suffix.length)), channel};
  }
  return {detail:payload, channel};
}

type MigrationOperation = {
  source: string;
  target: string;
  phase: "action" | "planning" | "copying";
  copyId: number | null;
  cancelRequested: boolean;
  cancelRequest?: Promise<void>;
};

// An operation can outlive the panel or the entire More page.
let activeMigration: MigrationOperation | null = null;
const migrationListeners = new Set<() => void>();
const getActiveMigration = () => activeMigration;
function subscribeMigration(listener: () => void) {
  migrationListeners.add(listener);
  return () => { migrationListeners.delete(listener); };
}
function setActiveMigration(operation: MigrationOperation | null) {
  activeMigration = operation;
  for (const listener of migrationListeners) listener();
}

function rejectionText(L: ReturnType<typeof t>, code: string): string {
  const key = REJECTION_TEXT[code];
  return key ? (L[key as keyof typeof L] as string) : code;
}

function rollbackDetail(L: ReturnType<typeof t>, report: MigrationRollbackReport): string | undefined {
  const message = report.message ?? "";
  // Older backends appended the recovery status and paths to the reason.
  const delimiter = message.indexOf("; the junction ");
  const explanation = delimiter < 0 ? message : message.slice(0, delimiter);
  const legacy = delimiter < 0 ? "" : message.slice(delimiter + 2);
  const parts = explanation ? [migrationErrorText(L, explanation)] : [];
  if (report.recovery) {
    const {restored, backup, target} = report.recovery;
    parts.push(restored ? L.migrateLinkRestored : L.migrateLinkUncertain, backup);
    if (!restored) parts.push(target);
  } else if (legacy) {
    const restored = "the junction was restored and the backup remains at ";
    const uncertain = "the junction could not be verified after restoration. The backup remains at ";
    if (legacy.startsWith(restored)) parts.push(L.migrateLinkRestored, legacy.slice(restored.length));
    else if (legacy.startsWith(uncertain)) parts.push(L.migrateLinkUncertain, legacy.slice(uncertain.length).replace(" and the target remains at ", "\n"));
    else parts.push(legacy);
  }
  return parts.length ? parts.join("\n") : undefined;
}

function migrationErrorText(L: ReturnType<typeof t>, error: unknown, ipc = false): string {
  const raw = error instanceof Error ? error.message : String(error);
  const prefix = ADMISSION_PREFIXES.find(text => raw.startsWith(text));
  if (prefix) {
    // Split only the leading list of machine codes. User paths can contain
    // commas and semicolons, and must be shown exactly as received.
    const rest = raw.slice(prefix.length).trim();
    const end = rest.indexOf(";");
    const codes = end < 0 ? rest : rest.slice(0, end);
    const reasons = codes.split(",").map(code => rejectionText(L, code.trim()));
    if (end >= 0) reasons.push(rest.slice(end + 1).trim());
    return [...new Set(reasons)].join("\n");
  }
  return REJECTION_TEXT[raw] ? rejectionText(L, raw) : backendErrorText(ipc ? formatError(error) : raw);
}

/**
 * Junction directory migration: Plan → Copy → Cutover → Finish, each
 * phase a separate button gated by the server-derived state; Rollback is
 * offered whenever the cutover is in place. Only-move: the source tree
 * survives as `<source>.bak` until Finish verifies it away.
 */
export function MigratePanel({ onClose, initialSource = "", initialTarget = "", explicit = false }: {
  onClose: () => void;
  initialSource?: string;
  initialTarget?: string;
  /** The user picked this exact pending task, so another running migration must not take the panel over. */
  explicit?: boolean;
}) {
  const L = t();
  const operation = useSyncExternalStore(subscribeMigration, getActiveMigration);
  const handoff = initialSource !== "" || initialTarget !== "";
  const [sourceInput, setSource] = useState(() => handoff ? initialSource : operation?.source ?? "");
  const [targetInput, setTarget] = useState(() => handoff ? initialTarget : operation?.target ?? "");
  // An explicitly picked pair keeps its own context: the running task must not
  // take over the paths, and its cancel control must not sit under a row the
  // user opened for something else. Reopening the tool without an explicit
  // pick still follows the running migration.
  const [followActive, setFollowActive] = useState(false);
  useEffect(() => { setFollowActive(false); }, [initialSource, initialTarget]);
  // Compared against the pair on screen, not the props: once the user starts
  // their own migration the running operation is that pair and must be followed.
  const handedOver = explicit && !followActive &&
    (operation === null || operation.source !== sourceInput || operation.target !== targetInput);
  const waiting = handedOver && operation !== null;
  const source = handedOver ? sourceInput : operation?.source ?? sourceInput;
  const target = handedOver ? targetInput : operation?.target ?? targetInput;
  const recoveryChannel = migrationChannel(source, target);
  const [plan, setPlan] = useState<MigrationPlan | null>(null);
  const [status, setState] = useState<MigrationStatus | null>(null);
  const retainedCopy = status !== null && typeof status === "object" && "source_restored" in status;
  const restoredCopy = retainedCopy && status.source_restored;
  const state = retainedCopy ? "copied" : status !== null && typeof status === "object" ? "inconsistent" : status;
  const refusal = status !== null && typeof status === "object" && "reason" in status ? status.reason : null;
  const sourceReview = status !== null && typeof status === "object" && "original_source" in status ? status.original_source : null;
  const sourceField = useRef<HTMLInputElement>(null);
  const [statusFailed, setStatusFailed] = useState(false);
  const [actionFocus, setActionFocus] = useState<HTMLButtonElement | null>(null);
  const primaryAction = useRef<HTMLButtonElement>(null);
  const cancellingFocus = useRef<HTMLButtonElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const retryStatus = useRef<HTMLButtonElement>(null);
  const statusChecking = useRef<HTMLDivElement>(null);
  // Set when the retry control is activated with the keyboard on it: the
  // control leaves the page while the probe runs, so focus has to be handed
  // on instead of dropping back to the document.
  const retryFocusPending = useRef(false);
  const handedFocus = useRef<HTMLElement | null>(null);
  const hasPaths = !!source.trim() && !!target.trim();
  const busy = operation !== null && !waiting;
  // While a hand-off waits behind the running migration, nothing on screen may
  // belong to the running task: its phase, its copy id and its cancel control
  // stay out of this view.
  const shownOperation = handedOver ? null : operation;
  const reopenedDuringOperation = useRef(busy);
  // Monotonic id for status probes: the probe runs on the blocking pool shared
  // with every scan, so a slow answer for an older path pair can arrive after
  // a newer one and must never overwrite its state.
  const statusGen = useRef(0);
  const invalidateStatus = useCallback(() => { ++statusGen.current; }, []);
  const mounted = useRef(false);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      invalidateStatus();
    };
  }, [invalidateStatus]);

  const editPath = (setPath: (value: string) => void, value: string) => {
    if (activeMigration) return;
    invalidateStatus();
    setState(null);
    setStatusFailed(false);
    setPlan(null);
    setPath(value);
  };

  const refreshState = useCallback(async (src: string, dst: string, fallback: MigrationState | null = null) => {
    if (!mounted.current || !src.trim() || !dst.trim()) return;
    const gen = ++statusGen.current;
    setStatusFailed(false);
    try {
      const next = await api.migrateStatus(src, dst);
      if (gen === statusGen.current) setState(next);
    } catch {
      if (gen === statusGen.current) {
        setState(fallback);
        setStatusFailed(fallback === null);
      }
    }
  }, []);

  // The pair on screen is probed once its paths settle; an edit is debounced.
  // Only the paths trigger it: the flags that mark a panel as waiting behind,
  // or following, another operation change while the paths stay, and an
  // action's own read has already told the truth about them by then.
  useLayoutEffect(() => {
    if ((activeMigration && !handedOver) || reopenedDuringOperation.current) return;
    const scheduled = statusGen.current;
    const timer = setTimeout(() => {
      if (scheduled === statusGen.current) void refreshState(source, target);
    }, 300);
    return () => clearTimeout(timer);
    // `handedOver` is deliberately absent: a hand-off flag changes while the
    // paths stay, and the settle effect above already answers for that.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [source, target, refreshState]);

  // The other operation may have changed this pair while the panel waited
  // behind it. Do not expose actions from the old probe while checking again.
  const wasWaiting = useRef(waiting);
  useLayoutEffect(() => {
    const settled = wasWaiting.current && !waiting;
    wasWaiting.current = waiting;
    if (!settled || (activeMigration && !handedOver) || reopenedDuringOperation.current) return;
    setState(null);
    void refreshState(source, target);
  }, [waiting, source, target, handedOver, refreshState]);

  useEffect(() => {
    if (waiting) return;
    if (!busy && reopenedDuringOperation.current) {
      reopenedDuringOperation.current = false;
      void refreshState(source, target);
    }
  }, [busy, waiting, source, target, refreshState]);

  useLayoutEffect(() => {
    // The retry control leaves the page while its probe runs. Focus is handed
    // to the status line meanwhile, then to the next step of this flow: the
    // primary action on success, the retry control on failure. Focus the user
    // moved elsewhere (typing a path, for instance) is never taken back.
    if (!retryFocusPending.current) return;
    const doc = document;
    const active = doc.activeElement;
    // React reuses the node for the status line and the failure box, so the
    // element that was handed focus is tracked instead of compared by role.
    const lost = active === doc.body || active === retryStatus.current || active === handedFocus.current;
    if (!lost) {
      retryFocusPending.current = false;
      return;
    }
    if (hasPaths && state === null && !statusFailed && !busy) {
      const node = statusChecking.current ?? title.current;
      handedFocus.current = node;
      node?.focus();
      return;
    }
    retryFocusPending.current = false;
    handedFocus.current = null;
    if (primaryAction.current && !primaryAction.current.disabled) {
      primaryAction.current.focus();
    } else if (retryStatus.current) {
      retryStatus.current.focus();
    } else {
      title.current?.focus();
    }
  }, [state, statusFailed, busy, hasPaths]);

  useLayoutEffect(() => {
    if (busy || (hasPaths && state === null && !statusFailed)) return;
    const opener = cancellingFocus.current ?? actionFocus;
    cancellingFocus.current = null;
    if (!opener) return;
    setActionFocus(null);
    const doc = opener.ownerDocument;
    if (doc.activeElement !== doc.body && doc.activeElement !== opener) return;
    if (opener.isConnected && !opener.disabled) {
      opener.focus();
    } else if (primaryAction.current && !primaryAction.current.disabled) {
      primaryAction.current.focus();
    } else if (retryStatus.current) {
      retryStatus.current.focus();
    } else {
      title.current?.focus();
    }
  }, [actionFocus, busy, hasPaths, state, statusFailed]);

  // Only a visible panel needs a status probe. A completed operation
  // must release the global slot even while that local read is pending.
  const refreshAfterAction = (fallback: MigrationState | null = null) => {
    if (!mounted.current) return;
    setState(null);
    void refreshState(source, target, fallback);
  };

  const withBusy = async (opener: HTMLButtonElement, work: () => Promise<void>) => {
    if (activeMigration) return;
    setActiveMigration({ source, target, phase: "action", copyId: null, cancelRequested: false });
    try {
      await work();
    } finally {
      setActiveMigration(null);
      if (mounted.current) setActionFocus(opener);
    }
  };

  // The four phase actions are plain async functions; the call sites below are
  // their single withBusy wrapper.
  const startMigration = async () => {
    setPlan(null);
    if (activeMigration) setActiveMigration({ ...activeMigration, phase: "planning" });
    let copyId: number | null = null;
    let copying = false;
    let released = false;
    let cancelledBeforeCopy = false;
    try {
      copyId = await api.beginMigrateCopy(source, target);
      if (activeMigration) setActiveMigration({ ...activeMigration, copyId });
      const plan = await api.migratePlan(source, target, copyId);
      if (activeMigration?.cancelRequested) {
        cancelledBeforeCopy = true;
        try {
          await activeMigration.cancelRequest;
          released = true;
        } catch {
          // The finalizer retries releasing the reservation before settling.
        }
        return;
      }
      setPlan(plan);
      if (!plan.ok) return;
      if (activeMigration) setActiveMigration({ ...activeMigration, phase: "copying" });
      copying = true;
      const r = await api.migrateCopy(copyId);
      const labels = t();
      toast.success(labels.migrateCopyDone(r.files, formatSize(r.source_kb)), {
        channel: recoveryChannel,
        detail: r.reparse_skipped.length ? labels.migrateCopySkipped(r.reparse_skipped.length) : undefined,
      });
    } catch (e) {
      // A cancel is the user's own choice, not a failure. Check the raw error:
      // formatError would already localize it, hiding the token.
      const raw = typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
      if (raw === "migrate:cancelled") {
        released = true;
        // Planning is read-only. A cancelled plan has no disk changes to
        // inspect. Once copying started we must still recheck its result.
        if (!copying) {
          cancelledBeforeCopy = true;
          return;
        }
        toast.info(t().migrateCancelled);
      }
      else {
        // A transport failure can arrive before the native worker claims the ID.
        copying = false;
        toast.error(migrationErrorText(t(), e, true));
      }
    } finally {
      if (!copying && !released && copyId !== null) {
        try {
          await api.cancelMigrateCopy(copyId);
          released = true;
        } catch (error) {
          toast.error(migrationErrorText(t(), error, true));
        }
      }
      if (cancelledBeforeCopy && released) toast.info(t().migrateCancelled);
      if (activeMigration) setActiveMigration({ ...activeMigration, copyId: null, phase: "action" });
    }
    refreshAfterAction();
  };

  const cancelCopy = (opener: HTMLButtonElement) => {
    const operation = activeMigration;
    if (!operation || operation.copyId === null || operation.cancelRequested) return;
    const { copyId } = operation;
    if (opener.ownerDocument.activeElement === opener) cancellingFocus.current = opener;
    const request = api.cancelMigrateCopy(copyId);
    setActiveMigration({ ...operation, cancelRequested: true, cancelRequest: request });
    void request.catch((e) => {
      if (activeMigration?.copyId !== copyId || activeMigration.phase !== "copying") return;
      setActiveMigration({ ...activeMigration, cancelRequested: false, cancelRequest: undefined });
      toast.error(migrationErrorText(t(), e, true));
    });
  };

  const confirmPaths = (message: string) => `${message}\n${L.migrateSource}: ${source}\n${L.migrateTarget}: ${target}`;
  const copyPending = state === "copy_pending";
  const cleanupPending = state === "cleanup_pending";
  const recoveryPending = state === "recovery_pending";

  const runCutover = async () => {
    const { ok } = await requestConfirmEx({
      title: L.migrateCutoverTitle,
      message: confirmPaths(L.migrateCutoverConfirm),
      confirmLabel: L.migrateCutover,
      danger: true,
    });
    if (!ok) return;
    try {
      const r = await api.migrateCutover(source, target);
      const labels = t();
      if (r.ok) {
        toast.success(labels.migrateCutoverDone, { channel: recoveryChannel });
      } else {
        toast.error(r.rolled_back ? labels.migrateRolledBack : labels.migrateCutoverFailed, {
          detail: r.error ? migrationErrorText(labels, r.error) : undefined,
          ...(r.rolled_back ? { channel: recoveryChannel } : {}),
        });
      }
    } catch (e) {
      // An IPC-level rejection (worker died, command unavailable) must say so
      // and still leave the panel on a fresh state, or the user is stuck on a
      // stale step with no way forward.
      toast.error(migrationErrorText(t(), e, true));
    }
    refreshAfterAction();
  };

  const runFinish = async () => {
    const { ok } = await requestConfirmEx({
      title: cleanupPending ? L.migrateRetryCleanup : L.migrateFinishTitle,
      message: confirmPaths(cleanupPending ? L.migrateRetryCleanupConfirm : L.migrateFinishConfirm),
      confirmLabel: cleanupPending ? L.migrateRetryCleanup : L.migrateFinish,
      danger: true,
    });
    if (!ok) return;
    let fallback: MigrationState | null = null;
    try {
      const r = await api.migrateFinish(source, target, true);
      if (r.removed_bak) {
        fallback = "finished";
        toast.success(t().migrateFinishDone, { channel: noticeChannel(r.notice_paths, recoveryChannel) });
      } else {
        toast.error(t().migrateFinishRefused, {
          detail: r.missing_in_target.slice(0, 10).join("\n"),
        });
      }
    } catch (e) {
      const raw = typeof e === "string" ? e : e instanceof Error ? e.message : "";
      if (raw.startsWith(CLEANUP_PENDING_PREFIX)) {
        fallback = "cleanup_pending";
        toast.error(t().migrateCleanupPending, {
          sticky: true,
          ...pendingNotice(raw.slice(CLEANUP_PENDING_PREFIX.length).trim(), target, recoveryChannel),
        });
      } else {
        toast.error(migrationErrorText(t(), e, true));
      }
    }
    refreshAfterAction(fallback);
  };

  const runRollback = async () => {
    const actionLabel = recoveryPending ? L.migrateRecover : L.migrateRollback;
    const { ok } = await requestConfirmEx({
      title: actionLabel,
      message: confirmPaths(recoveryPending ? L.migrateRecoverConfirm : L.migrateRollbackConfirm),
      confirmLabel: actionLabel,
      danger: true,
    });
    if (!ok) return;
    try {
      const r = await (recoveryPending ? api.migrateRecover : api.migrateRollback)(source, target);
      const labels = t();
      const channel = noticeChannel(r.notice_paths, recoveryChannel);
      if (r.ok) {
        toast.success(recoveryPending ? labels.migrateRecoverDone : labels.migrateRollbackDone, {channel});
      } else {
        toast.error(recoveryPending ? labels.migrateRecoverFailed : labels.migrateRollbackFailed, {
          detail: rollbackDetail(labels, r),
          ...(r.recovery || r.message?.includes("; the junction ") ? {sticky:true, channel} : {}),
        });
      }
    } catch (e) {
      toast.error(migrationErrorText(t(), e, true));
    }
    refreshAfterAction();
  };


  const suggestedName = sourceReview ?? (plan?.rejections.includes("source_short_name") &&
    plan.target === target.trim() ? plan.source : null);
  const useOriginalName = suggestedName && suggestedName !== source.trim() && <>
    <div style={{ ...css.exactTarget, marginBlock: 8 }}>{suggestedName}</div>
    <button type="button" style={css.btnGhost} disabled={busy || waiting} onClick={event => {
      editPath(setSource, suggestedName);
      // The suggestion disappears on edit. Keep keyboard focus on the
      // revised input without starting the next action or waiting for I/O.
      if (event.detail === 0) sourceField.current?.focus();
    }}>{L.migrateUseSourceName}</button>
  </>;

  return (
    <section style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }} aria-label={L.migrateTitle}>
      <ToolPageHeader tool="migrate" title={L.toolboxMigrate} titleRef={title}
        headline={sourceReview ? L.introMove : recoveryPending || cleanupPending || copyPending || state === "inconsistent" ? L.introMoveRecover
          : restoredCopy ? L.pendingMoveRestored : state === "copied" ? L.introMoveVerified : state === "cutover" ? L.introMoved
          : state === "finished" ? L.introMoveFinished : L.introMove}
        hint={retainedCopy || state === "finished" || recoveryPending || cleanupPending || state === "inconsistent" ? undefined
          : !hasPaths ? L.introMoveHint : L.migrateNote} art="cache"
        back={<BackButton onClick={onClose} />} />

      {!retainedCopy && (!hasPaths || state !== null) && !recoveryPending && state !== "inconsistent" && (() => {
        const steps = [L.stepPlan, L.stepCopy, L.stepCutover, L.stepFinish];
        // The current step is the action the user takes NEXT: after a copy
        // the cutover is next; after a cutover the finish is next.
        const idx = shownOperation?.phase === "planning" ? 0 : shownOperation?.phase === "copying" || copyPending ? 1 : state === "cutover" || cleanupPending ? 3 : state === "copied" ? 2 : state === "finished" ? 4 : 0;
        return (
          <ol aria-label={L.introSteps} className="move-steps">
            {steps.map((label, i) => {
              const done = i < idx;
              const current = i === idx;
              return (
                <li
                  key={label}
                  aria-current={current ? "step" : undefined}
                  data-complete={done || undefined}
                >
                  <span aria-hidden>{done ? "✓" : i + 1}</span>{label}
                </li>
              );
            })}
          </ol>
        );
      })()}

      <div className="move-fields" role="group" aria-label={L.introDirectories}>
      <label>
        <span style={{ ...css.muted, fontSize: 12, minWidth: 96 }}>{L.migrateSource}</span>
        <input ref={sourceField} style={{ ...css.input, height: 40 }} value={source} disabled={busy || waiting}
          onChange={(e) => editPath(setSource, e.target.value)}
          placeholder={"C:\\Users\\me\\AppData\\Local\\SomeApp"} />
      </label>
      <label>
        <span style={{ ...css.muted, fontSize: 12, minWidth: 96 }}>{L.migrateTarget}</span>
        <input style={{ ...css.input, height: 40 }} value={target} disabled={busy || waiting}
          onChange={(e) => editPath(setTarget, e.target.value)}
          placeholder={"D:\\Moved\\SomeApp"} />
      </label>
      </div>
      {hasPaths && state === null && !busy && (
        statusFailed
          ? <div role="alert">
              {L.migrateStatusUnavailable}{" "}
              <button type="button" ref={retryStatus} style={css.btnGhost} onClick={(event) => {
                // Only a keyboard activation starts the focus hand-off: a
                // pointer click has its own focus and must not be overridden.
                if (event.detail === 0) retryFocusPending.current = true;
                void refreshState(source, target);
              }}>
                {L.retry}
              </button>
            </div>
          : <div role="status" ref={statusChecking} tabIndex={-1}>{L.migrateStatusChecking}</div>
      )}
      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center", marginTop: 6, justifyContent: "flex-end" }}>
        {!sourceReview && (!hasPaths || state !== null || busy) && <button
          ref={primaryAction}
          type="button"
          style={{ ...(retainedCopy ? css.btnGhost : css.btn), height: 34 }}
          disabled={busy || waiting || !hasPaths || state === null || state === "finished" || state === "inconsistent"}
          onClick={({ currentTarget }) => {
            if (recoveryPending) void withBusy(currentTarget, runRollback);
            else if (state === "copied") void withBusy(currentTarget, runCutover);
            else if (state === "cutover" || cleanupPending) void withBusy(currentTarget, runFinish);
            else if (state === "idle" || state === "absent" || copyPending) void withBusy(currentTarget, startMigration);
          }}
        >
          {busy
            ? L.migrateWorking
            : recoveryPending
              ? L.migrateRecover
              : state === "copied"
                ? restoredCopy ? L.migrateSwitchAgain : L.migrateCutover
                : cleanupPending
                  ? L.migrateRetryCleanup
                  : state === "cutover" ? L.migrateFinish : copyPending ? L.migrateResumeCopy : L.migrateStart}
        </button>}
        {state === "cutover" && (
          <button type="button" style={{ ...css.btnGhost, height: 34 }} disabled={busy || waiting} onClick={({ currentTarget }) => void withBusy(currentTarget, runRollback)}>
            {L.migrateRollback}
          </button>
        )}
        {state === "cutover" && (
          <span style={{ ...css.muted, fontSize: 12 }}>{L.migrateFinishLater}</span>
        )}
        {shownOperation?.copyId != null && (
          <button type="button" style={{ ...css.btnGhost, height: 30 }} disabled={shownOperation.cancelRequested}
            onClick={({ currentTarget }) => cancelCopy(currentTarget)}>
            {L.migrateCancelCopy}
          </button>
        )}
      </div>

      {waiting && operation && (
        <div role="status" style={{ ...css.muted, ...css.exactText, fontSize: 12, marginTop: 6 }}>
          {L.migrateAnotherRunning(operation.source, operation.target)}
          <button type="button" style={{ ...css.btnGhost, height: 28, marginLeft: 8 }} onClick={() => {
            // Switch the panel to the running pair and keep it there after the
            // operation settles, so the user reads one coherent migration.
            // Like a tool reopened during an operation, the pair is read once
            // when the operation ends instead of staying on its last reading.
            reopenedDuringOperation.current = true;
            setFollowActive(true);
            setSource(operation.source);
            setTarget(operation.target);
            invalidateStatus();
            setState(null);
            setStatusFailed(false);
            setPlan(null);
          }}>
            {L.migrateShowRunning}
          </button>
        </div>
      )}

      {shownOperation && shownOperation.phase !== "action" && (
        <p role="status" style={css.muted}>{shownOperation.cancelRequested ? L.migrateCancelling :
          shownOperation.phase === "planning" ? L.migrateCheckingPlan : L.migrateCopying}</p>
      )}

      {state === "inconsistent" && (
        <div role="alert" style={{ color: "var(--danger-text)", fontSize: 12, marginTop: 6 }}>
          {sourceReview ? <>{L.migrateRejSourceShortName}{useOriginalName}</> : refusal ? rejectionText(L,refusal) : L.migrateStateInconsistent}
        </div>
      )}
      {recoveryPending && (
        <div role="alert" style={{ color: "var(--warn-ink)", fontSize: 12, marginTop: 6 }}>
          {L.migrateRecoveryPending}
        </div>
      )}
      {cleanupPending && (
        <div role="alert" style={{ color: "var(--warn-ink)", fontSize: 12, marginTop: 6 }}>
          {L.migrateCleanupPending}
        </div>
      )}

      {!sourceReview && plan?.ok && state !== "finished" && <div className="tool-data">
        <div><span>{L.introSize}</span><strong>{plan.source_kb_capped ? "≥ " : ""}{formatSize(plan.source_kb)}</strong></div>
        <div><span>{L.introFree}</span><strong>{formatSize(plan.target_free_kb)}</strong></div>
        {state !== "cleanup_pending" && state !== "inconsistent" && !recoveryPending && <div>
          <span>{L.introMoveSource}</span><strong>{L.introMoveKeep}</strong>
        </div>}
      </div>}
      {!sourceReview && plan && state !== "finished" && (
        <div style={{ marginTop: 10, borderTop: "1px solid var(--border)", paddingTop: 8 }}>
          {plan.ok ? (
            <div role={operation?.phase === "copying" ? undefined : "status"}>
              {L.migratePlanOk(plan.file_count)}
              {plan.root_permissions_pending && (
                <div style={{ ...css.muted, fontSize: 12, marginTop: 2 }}>{L.migrateRootPermissionsPending}</div>
              )}
              {plan.source_kb_capped && (
                <div style={{ ...css.muted, fontSize: 12, marginTop: 2 }}>{L.migratePlanEstimate}</div>
              )}
            </div>
          ) : (
            <div role="alert" style={{ color: "var(--danger-text)" }}>
              <div style={{ fontWeight: 600 }}>{L.migratePlanRefused}</div>
              {plan.rejections.map((r) => (
                <div key={r} style={{ ...css.muted, marginTop: 2 }}>{rejectionText(L, r)}</div>
              ))}
              {useOriginalName}
            </div>
          )}
        </div>
      )}

    </section>
  );
}
