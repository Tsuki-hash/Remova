import { diagnostic, publishDiagnostic, useDiagnostic } from "./useDiagnostic";
import { useMemberCopy } from "./useMemberCopy";
import { useReadFailure } from "./useReadFailure";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api, type IgnoreLists } from "../lib/api";
import { currentPendingScope, usePendingScope } from "../lib/pendingSources";
import { readBackups } from "../lib/activityReads";
import { diagnosticReason, formatError } from "../lib/format";
import { requestConfirm } from "../lib/confirm";
import { toast } from "../lib/toast";
import { t, type Strings } from "../i18n";
import type { RestorePreview } from "../lib/api";
import { backupDeleteExpectation, canPreviewBackup, type BackupSession } from "../lib/backupSession";
import { isNamedStreamRefusal } from "../lib/backendText";

const restoreResultPrefixes = [
  ["restored PATH entry ", "restoreDone", true],
  ["restored PATH scope: ", "restoreDone", true],
  ["restored ", "restoreDone", true],
  ["imported ", "restoreDone", true],
  ["PATH entry already present: ", "restoreAlreadyPresent", true],
  ["PATH scope already matches backup: ", "restoreAlreadyPresent", true],
  ["skipped changed PATH scope: ", "restorePathScopeChanged", false],
  ["PATH restore failed for ", "restorePathFailed", false],
  ["PATH scope restore failed for ", "restorePathScopeFailed", false],
  ["registry import failed ", "restoreImportFailed", false],
  ["restore directory may be incomplete: ", "restoreDirectoryIncomplete", false],
  ["restore directory interrupted: ", "restoreDirectoryInterrupted", false],
  ["restore directory kept conflicts: ", "restoreDirectoryConflicts", false],
  ["restore could not read targets: ", "restoreTargetsUnreadable", false],
  ["automatic file restore unavailable for target: ", "restoreManualFilesAtDestination", false],
  ["restore failed for ", "restoreFileFailed", false],
  ["skipped existing restore target: ", "restoreTargetOccupied", false],
  ["skipped backup entry with no recorded digest: ", "restoreSkippedNoDigest", false],
  ["skipped modified backup entry (digest mismatch): ", "restoreSkippedDigestMismatch", false],
  ["skipped backup directory too large to verify: ", "restoreSkippedVerificationLimit", false],
  ["skipped unrecorded backup file: ", "restoreSkippedUnrecordedFile", false],
  ["skipped unrecorded backup directory: ", "restoreSkippedUnrecordedDirectory", false],
  ["skipped backup directory with missing recorded file: ", "restoreSkippedIncompleteDirectory", false],
  ["skipped missing backup entry: ", "restoreSkippedMissingEntry", false],
  ["skipped protected restore target: ", "restoreSkippedProtectedTarget", false],
  ["skipped unsealed restore target: ", "restoreSkippedUnsealedTarget", false],
  ["skipped reparse backup entry: ", "restoreSkippedReparseEntry", false],
  ["skipped restore target without parent: ", "restoreSkippedUnsafeParent", false],
  ["skipped restore target without parent pins: ", "restoreSkippedUnsafeParent", false],
  ["skipped redirected restore target: ", "restoreSkippedRedirectedTarget", false],
  ["skipped reparse restore target: ", "restoreSkippedRedirectedTarget", false],
] as const;

const restoreStoppedBeforeChanges = new Set([
  "restore cancelled before any changes",
  "restore:cancelled",
  "cleanup cancelled",
]);

function describeRestoreResult(message: string, L: Strings) {
  if (restoreStoppedBeforeChanges.has(message)) return { text: L.restoreCancelledBeforeChanges, complete: false };
  const match = restoreResultPrefixes.find(([prefix]) => message.startsWith(prefix));
  if (match) {
    const [prefix, label, complete] = match;
    const summary = !complete && isNamedStreamRefusal(message) ? L.backendBackupNamedStreams : L[label];
    return { text: `${summary}: ${message.slice(prefix.length)}`, complete };
  }
  switch (message) {
    case "skipped occupied registry target":
      return { text: L.restoreRegistryOccupied, complete: false };
    case "automatic file restore requires newer Windows":
      return { text: L.restoreManualFilesOnWindows, complete: false };
    case "restore cancelled":
      return { text: L.restoreFilesCancelled, complete: false };
    case "restore cancelled before remaining PATH entries":
      return { text: L.restorePathCancelled, complete: false };
    case "restore cancelled before remaining registry imports":
      return { text: L.restoreCancelled, complete: false };
    default:
      // Preserve diagnostics from other backend versions without counting them
      // as confirmed writes.
      return { text: message || L.restoreNoDetail, complete: false };
  }
}

export function useMoreRestore(onError: (msg: string) => void, rules?: IgnoreLists) {
  const scope = usePendingScope(rules);
  // undefined allows a default on first open. Empty means the user removed
  // the named session and must explicitly choose another.
  const requested = useRef<string | undefined>(undefined);
  const listGeneration = useRef(0);
  const listScope = useRef<string | null>(null);
  const listPending = useRef(false);
  const memberCopy=useMemberCopy();
  const [sessions, setSessions] = useState<BackupSession[]>([]);
  const [restorePick, setRestorePick] = useState("");
  const [restoreBusy, setRestoreBusy] = useState(false);
  const [restoreResult, setRestoreResult] = useState<(
    { name: string; messages: string[] } | { name: string; error: unknown }
  ) | null>(null);
  const [runningRestore, setRunningRestore] = useState<string | null>(null);
  const [cancelRequested, setCancelRequested] = useState(false);
  const [restoreLoading, setRestoreLoading] = useState(false);
  const [restoreArea, setRestoreArea] = useState<"records" | "more" | null>(null);
  const openRestore = restoreArea !== null;
  const [previewVisible, setPreviewVisibility] = useState(false);
  const reportRead = useReadFailure(onError);
  const viewGeneration = useRef(0);
  const [restoreLoadError, setRestoreLoadError] = useDiagnostic();
  const [restorePreview, setRestorePreview] = useState<RestorePreview | null>(null);
  const [previewError, setPreviewError] = useDiagnostic();
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewTick, setPreviewTick] = useState(0);
  const operation = useRef(false);
  const activeRestore = useRef<{ id: string; cancelling: boolean } | null>(null);
  const previewSequence = useRef(0);
  const pendingConfirmation = useRef<{ id: string; cancelled: boolean; settled: boolean; owner: AbortController } | null>(null);

  const cancelPendingConfirmation = useCallback(() => {
    const pending = pendingConfirmation.current;
    if (!pending || pending.cancelled) return;
    pending.cancelled = true;
    pending.owner.abort();
    if (!pending.settled) void api.cancelRestorePreview(pending.id).catch(() => {});
  }, []);

  const closeRestore = useCallback(() => {
    if (operation.current) return;
    ++listGeneration.current;
    ++previewSequence.current;
    listPending.current = false;
    requested.current = undefined;
    listScope.current = null;
    reportRead(null);
    setRestoreArea(null);
    setRestoreLoading(false);
    setRestoreLoadError(null);
    setRestorePick("");
    setSessions([]);
  }, [reportRead, setRestoreLoadError]);

  const setPreviewVisible = useCallback((visible: boolean) => {
    if (!visible) {
      ++viewGeneration.current;
      cancelPendingConfirmation();
      if (listPending.current) closeRestore();
      else reportRead(null);
    }
    setPreviewVisibility(visible);
  }, [cancelPendingConfirmation, closeRestore, reportRead]);

  useEffect(() => cancelPendingConfirmation, [cancelPendingConfirmation]);

  useEffect(() => {
    const sequence = ++previewSequence.current;
    let current = true;
    setRestorePreview(null);
    setPreviewError(null);
    setPreviewLoading(!!restorePick && openRestore && previewVisible);
    if (restorePick && openRestore && previewVisible) {
      const id = crypto.randomUUID();
      let settled = false;
      void api.previewRestore(restorePick, id).then(preview => {
        if (current && sequence === previewSequence.current) setRestorePreview(preview);
        else if (preview.member_version) void api.closeBackupMembers(preview.member_version).catch(()=>{});
      }).catch(error => {
        if (current && sequence === previewSequence.current) setPreviewError(diagnostic(error));
      }).finally(() => {
        settled = true;
        if (current && sequence === previewSequence.current) setPreviewLoading(false);
      });
      return () => {
        current = false;
        if (!settled) void api.cancelRestorePreview(id).catch(() => {});
      };
    }
    return () => { current = false; };
  }, [restorePick, openRestore, previewVisible, previewTick, setPreviewError]);

  const version = restorePreview?.member_version;
  useEffect(() => () => {
    if (version) void api.closeBackupMembers(version).catch(()=>{});
  }, [version]);

  const loadRestore = useCallback(async (requestedName?: string, area: "records" | "more" = "more", refresh = false) => {
    if (operation.current) return;
    const generation = ++listGeneration.current;
    const current = () => generation === listGeneration.current;
    listPending.current = true;
    listScope.current = scope;
    requested.current = requestedName;
    ++previewSequence.current;
    setRestorePick("");
    setSessions([]);
    setRestoreArea(area);
    setRestoreLoading(true);
    setRestoreLoadError(null);
    try {
      const list = await readBackups(scope, refresh);
      if (!current()) return;
      const restorable = list.filter(canPreviewBackup);
      setSessions(list);
      if (requestedName && !restorable.some(session => session.name === requestedName)) {
        const missing = () => t().restoreSessionMissing;
        setRestoreLoadError(missing);
        reportRead(missing);
        return;
      }
      reportRead(null);
      setRestorePick(requestedName ?? restorable[0]?.name ?? "");
    } catch (e) {
      if (!current()) return;
      const message = diagnostic(e);
      setRestoreLoadError(message);
      reportRead(message);
    } finally {
      if (current()) {
        listPending.current = false;
        setRestoreLoading(false);
      }
    }
  }, [reportRead, scope, setRestoreLoadError]);

  useLayoutEffect(() => {
    // A cleanup can finish on another page while this list is open. Retire
    // both a settled list and a late reply, preserving the reviewed pick.
    if (!restoreArea || !previewVisible || restoreBusy || operation.current ||
        listScope.current === null || listScope.current === scope) return;
    void loadRestore(requested.current ?? (restorePick || undefined), restoreArea);
  }, [loadRestore, previewVisible, restoreArea, restoreBusy, restorePick, scope]);

  const reloadRestore = useCallback(() =>
    loadRestore(requested.current, restoreArea ?? "more", true), [loadRestore, restoreArea]);

  const deleteSession = useCallback(
    async (name: string) => {
      if (operation.current || listPending.current) return;
      const session = sessions.find(candidate => candidate.name === name);
      if (!session) return;
      const status = backupDeleteExpectation(session, restorePreview?.name === name);
      if (!status) return;
      const review = status === "unsealed" ? session.review_version
        : restorePreview?.name === name ? restorePreview.review_version : null;
      const changedList=()=>{
        const message=()=>t().restoreListChanged;
        // The rejected command also emits a pending-write revision. Retire
        // it with this list so it cannot erase the refusal by reloading.
        listScope.current=currentPendingScope(rules);
        setSessions([]);
        setRestorePick("");
        setRestoreLoadError(message);
        reportRead(message);
      };
      if (!review) {
        if(status==="unsealed")changedList();
        else publishDiagnostic(onError, diagnostic("restore:changed"));
        return;
      }
      operation.current = true;
      setRestoreBusy(true);
      const L = t();
      let deleted = false;
      const view = viewGeneration.current;
      try {
        const ok = await requestConfirm({
          title: L.deleteSession,
          message: L.deleteSessionConfirm(name),
          confirmLabel: L.deleteSession,
          danger: true,
        });
        if (!ok) return;
        await api.deleteBackupSession(name, status, review);
        deleted = true;
        const remaining = sessions.filter(session => session.name !== name);
        setSessions(remaining);
        const removedTarget = requested.current === name;
        if (removedTarget) requested.current = "";
        const fallback = removedTarget ? "" : remaining.find(canPreviewBackup)?.name ?? "";
        setRestorePick(cur => cur === name ? fallback : cur);
        // The native command published its revision before resolving. Join
        // that read, keeping any later write eligible for another reload.
        const afterDelete = currentPendingScope(rules);
        listScope.current = afterDelete;
        const list = await readBackups(afterDelete);
        const restorable = list.filter(canPreviewBackup);
        setSessions(list);
        reportRead(null);
        setRestoreLoadError(null);
        setRestorePick(cur => {
          return restorable.some(session => session.name === cur) ? cur : "";
        });
      } catch (e) {
        const error = diagnostic(e);
        if (!deleted && status==="unsealed" && diagnosticReason(e)==="restore:changed"){
          changedList();
        } else if (deleted) {
          // Preserve the reload action for this inventory, even if another
          // page now owns the global message. A failed write still surfaces.
          setRestoreLoadError(error);
          if (view === viewGeneration.current) reportRead(error);
        } else publishDiagnostic(onError, error);
      } finally {
        operation.current = false;
        setRestoreBusy(false);
      }
    },
    [onError, reportRead, restorePreview, rules, sessions, setRestoreLoadError],
  );

  const runRestore = useCallback(async () => {
    if (!restorePick || operation.current || listPending.current) return;
    operation.current = true;
    setRestoreBusy(true);
    const pending = { id: crypto.randomUUID(), cancelled: false, settled: false, owner: new AbortController() };
    pendingConfirmation.current = pending;
    try {
      // Invalidate any older preview still in flight for this same selection.
      ++previewSequence.current;
      setPreviewLoading(true);
      let preview: RestorePreview;
      try {
        preview = await api.previewRestore(restorePick, pending.id);
        if (preview.name !== restorePick || !preview.review_version) throw new Error("restore:changed");
      } catch (error) {
        if (pending.cancelled) return;
        // A failed pre-confirm preview owns its own surface (alert + retry);
        // the restore-result block must stay reserved for a confirmed run.
        setRestorePreview(null);
        setPreviewError(diagnostic(error));
        toast.error(formatError(error));
        return;
      } finally {
        pending.settled = true;
        if (!pending.cancelled) setPreviewLoading(false);
      }
      if (pending.cancelled) {
        if (preview.member_version) void api.closeBackupMembers(preview.member_version).catch(()=>{});
        return;
      }
      setRestorePreview(preview);
      setPreviewError(null);
      if (preview.manual_file_restore && !preview.registry && !preview.path_entries) return;
      // Both the scope and the language can change while the final preview is pending.
      const L = t();
      const manualHelp = preview.files_need_newer_windows ? L.restoreManualFilesOnWindows : L.restoreManualFiles;
      const scopes = preview.path_scopes?.map(scope => scope.toLowerCase());
      const automaticFiles = preview.manual_file_restore ? 0 : preview.files;
      const plan = automaticFiles || preview.registry || preview.path_entries
        ? L.restorePlan(restorePick, automaticFiles, preview.registry, preview.path_entries,
          scopes?.includes("user") ?? true, scopes?.includes("machine") ?? true)
        : L.restoreConfirm(restorePick);
      const fileDetails = preview.manual_file_restore
        ? [L.restoreManualCount(preview.files), manualHelp]
        : [preview.existing ? L.restoreConflict(preview.existing) : "",
          preview.resumable ? L.restoreResumable(preview.resumable) : "",
          preview.unavailable ? L.restoreUnavailable(preview.unavailable) : ""];
      const ok = await requestConfirm({
        signal: pending.owner.signal,
        title: L.restore,
        message: [plan, ...fileDetails].filter(Boolean).join("\n"),
        confirmLabel: L.restoreRun,
        danger: true,
      });
      if (!ok || pending.cancelled) return;
      pendingConfirmation.current = null;
      const id = crypto.randomUUID();
      activeRestore.current = { id, cancelling: false };
      setRestoreResult(null);
      setRunningRestore(restorePick);
      const messages = await api.restoreSessionByName(restorePick, id, preview.review_version);
      const locale = t();
      setRestoreResult({ name: restorePick, messages });
      if (messages.length && messages.every(msg => describeRestoreResult(msg, locale).complete)) {
        toast.success(locale.restoreDone);
      } else {
        toast.info(messages.length ? locale.restoreIncomplete : locale.restoreNoDetail);
      }
    } catch (e) {
      const raw = typeof e === "string" ? e : e instanceof Error ? e.message : "";
      if (restoreStoppedBeforeChanges.has(raw)) {
        setRestoreResult({ name: restorePick, messages: [raw] });
        toast.info(t().restoreCancelledBeforeChanges);
      } else {
        setRestoreResult({ name: restorePick, error: e });
        toast.error(formatError(e));
      }
    } finally {
      if (pendingConfirmation.current === pending) pendingConfirmation.current = null;
      if (activeRestore.current) setPreviewTick(v => v + 1);
      activeRestore.current = null;
      setRunningRestore(null);
      setCancelRequested(false);
      operation.current = false;
      setRestoreBusy(false);
    }
  }, [restorePick, setPreviewError]);

  const cancelRestore = useCallback(async () => {
    const current = activeRestore.current;
    if (!current || current.cancelling) return;
    current.cancelling = true;
    setCancelRequested(true);
    try {
      if (await api.cancelRestore(current.id)) return;
      if (activeRestore.current === current) toast.error(t().restoreCancelUnavailable);
    } catch (error) {
      if (activeRestore.current === current) toast.error(formatError(error));
    }
    if (activeRestore.current === current) {
      current.cancelling = false;
      setCancelRequested(false);
    }
  }, []);

  const selectRestore = useCallback((name: string) => {
    if (operation.current || listPending.current || !sessions.some(session => session.name === name && canPreviewBackup(session))) return;
    requested.current = name;
    reportRead(null);
    setRestoreLoadError(null);
    setRestorePick(name);
  }, [sessions, reportRead, setRestoreLoadError]);
  const retryPreview = useCallback(() => {
    if (!operation.current) setPreviewTick((v) => v + 1);
  }, []);

  const L = t();
  const restoreMsgs = useMemo(() => {
    if (!restoreResult) return [];
    if ("error" in restoreResult) return [formatError(restoreResult.error)];
    if (!restoreResult.messages.length) return [L.restoreNoDetail];
    return restoreResult.messages.map(msg => describeRestoreResult(msg, L).text);
  }, [L, restoreResult]);

  return {
    sessions,
    memberCopy,
    restoreLoading,
    restoreLoadError,
    restorePreview: restorePreview?.name === restorePick ? restorePreview : null,
    previewError,
    previewLoading,
    restorePick,
    setRestorePick: selectRestore,
    restoreBusy,
    restoreMsgs,
    restoreResultName: restoreResult?.name,
    runningRestore,
    cancelRequested,
    cancelRestore,
    openRestore,
    restoreArea,
    loadRestore,
    reloadRestore,
    deleteSession,
    runRestore,
    retryPreview,
    setPreviewVisible,
    closeRestore,
  };
}
