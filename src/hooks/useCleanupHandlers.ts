import { beginReview } from "../lib/resultReview";
import { confirmVendor } from "../lib/vendorReview";
import { cleanupItemKey, cleanupKindLabel } from "../lib/cleanupPlan";
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api, type FullCleanupOptions } from "../lib/api";
import type { CleanupItem, CleanupReport, FullCleanupReport, InstalledApp, ScanResult } from "../types";
import type { Strings } from "../i18n";
import { t } from "../i18n";
import { formatError, prettyAppName } from "../lib/format";
import { startReportReview } from "../lib/rescanRounds";
import { requestConfirmEx } from "../lib/confirm";
import { isAppIgnored } from "../lib/ignoreApps";
import { toast } from "../lib/toast";
import {
  buildCleanupRiskBits,
  defaultSelectable,
  formatRiskNote,
  isKeepItem,
  maxRiskOf,
  riskTierLabel,
} from "../lib/decision";
import { appKey, scanMatchesApp } from "../lib/appKey";
import { backendText, uninstallNeedsRestart } from "../lib/backendText";
import { candidates, confirmAttempt, lastExecution, mergeAttempt, observation, type Session, type Intent } from "../lib/batchSession";
import { BeforeDispatch, selectedApps, installIdentity } from "../lib/batchSelection";
import { runBatchCleanup } from "../lib/batchEngine";
import { cleanupAbortText, cleanupAccomplishedSomething, cleanupFeedback, cleanupNothingText, cleanupOutcomeText } from "../lib/cleanupFeedback";
import type { BatchActions, BatchItemResult } from "../components/BatchPanels";
import { loadRestorePointPref } from "../lib/restorePointPref";
import { rescanFailure, uninstallReviewFromResult, type UninstallReview } from "../lib/uninstallReview";

type BatchControl = { id: symbol; current: boolean; dispatch: (app: InstalledApp, id: number) => void };
const EMPTY_RESULTS: BatchItemResult[] = [];
const NO_IGNORE_RULES: readonly string[] = [];

/** Grouped cleanup setters. */
export type CleanupFlowSetters = {
  setSelectedPaths?: (paths: Set<string>) => void;
  setScan?: (scan: ScanResult | null) => void;
  setMulti: (updater: Set<string> | ((m: Set<string>) => Set<string>)) => void;
  setUninstallReview: (v: UninstallReview) => void;
  updateUninstallRescan: (v: UninstallReview) => void;
  setAiRisk: (v: string | null) => void;
  setReport: (r: CleanupReport | FullCleanupReport | null) => void;
  setAiReportNote: (v: string | null) => void;
  setError: (e: string | null) => void;
};

/** Force-clean / dry-run / real cleanup / beginner batch handlers. */
export function useCleanupHandlers({
  L,
  selected: listSelected,
  scanTarget = listSelected,
  scan,
  selectedPaths,
  residualFromUninstall,
  uninstallReviewReceipt,
  useOfficial,
  aiEnabled,
  aiRevision = "",
  aiRisk,
  apps,
  filtered = apps,
  listUpdating = false,
  multi,
  checkAiTarget,
  ignorePub = NO_IGNORE_RULES,
  ignoreName = NO_IGNORE_RULES,
  ignorePaths = NO_IGNORE_RULES,
  flow,
  refreshApps,
  onAfterCleanup,
  busyRef,
}: {
  L: Strings;
  selected: InstalledApp | null;
  scanTarget?: InstalledApp | null;
  scan: ScanResult | null;
  selectedPaths: Set<string>;
  residualFromUninstall: boolean;
  uninstallReviewReceipt?: number;
  useOfficial: boolean;
  aiEnabled: boolean;
  aiRevision?: string;
  aiRisk?: string | null;
  apps: InstalledApp[];
  filtered?: InstalledApp[];
  listUpdating?: boolean;
  multi: Set<string>;
  checkAiTarget?: (app:InstalledApp) => Promise<boolean>;
  ignorePub?: readonly string[];
  ignoreName?: readonly string[];
  ignorePaths?: readonly string[];
  flow: CleanupFlowSetters;
  refreshApps: () => Promise<void>;
  /** auto re-analyze after successful official uninstall + cleanup. */
  onAfterCleanup?: (app: InstalledApp, report: FullCleanupReport) => void;
  busyRef: { current: boolean };
}) {
  const selected = scan && scanTarget && scanMatchesApp(scan, scanTarget) ? scanTarget : null;
  const runOfficial = !!selected && useOfficial && !residualFromUninstall &&
    selected.source !== "Monitor" && selected.source !== "Orphan";
  const selectedIdentity = selected ? JSON.stringify([appKey(selected), selected.version, selected.install_location]) : "";
  const selectionIdentity = JSON.stringify([...selectedPaths].sort());
  const intent = useMemo(() => ({ scan, selectedIdentity, selectionIdentity, useOfficial,
    residualFromUninstall, uninstallReviewReceipt }),
  [scan, selectedIdentity, selectionIdentity, useOfficial, residualFromUninstall, uninstallReviewReceipt]);
  const currentIntent = useRef<typeof intent | null>(null);
  useLayoutEffect(() => {
    currentIntent.current = intent;
    return () => { currentIntent.current = null; };
  }, [intent]);
  const {
    setMulti,
    setSelectedPaths,
    setScan,
    setUninstallReview,
    updateUninstallRescan,
    setAiRisk,
    setReport,
    setAiReportNote,
    setError,
  } = flow;
  const [forceBusy, setForceBusy] = useState(false);
  const [dryRunning, setDryRunning] = useState(false);
  const [cleaning, setCleaning] = useState(false);
  const [cleanupId, setCleanupId] = useState<number>();
  const [cancelRequestedId, setCancelRequestedId] = useState<number>();
  const [previewSelection, setPreviewSelection] = useState<{ scan: ScanResult; keys: Set<string> } | null>(null);
  /** Beginner batch path runs official uninstaller by default. */
  const batchUseOfficial = true;
  const [batching, setBatching] = useState(false);
  const [batchIndex, setBatchIndex] = useState(0);
  const [batchTotal, setBatchTotal] = useState(0);
  const [batchCurrent, setBatchCurrent] = useState("");
  const [sessions, setSessions] = useState<Session[]>([]);
  const sequence = useRef(0);
  const starting = useRef(false);
  const preflight = useRef<symbol | null>(null);
  const [checking, setChecking] = useState(false);
  useLayoutEffect(() => () => { preflight.current = null; }, []);
  const currentId = useRef<number>(0);
  const currentBatch = sessions[0];
  const activeSessions = useRef(sessions);
  const observations = useRef(new WeakSet<BatchItemResult>());
  useLayoutEffect(() => {
    activeSessions.current = sessions;
    return () => { activeSessions.current = []; };
  }, [sessions]);
  const batchResults = currentBatch?.rows ?? EMPTY_RESULTS;
  const [showBatchSummary, setShowBatchSummary] = useState(false);
  const [batchId, setBatchId] = useState<symbol | null>(null);
  const activeBatch = useRef<BatchControl | null>(null);
  const activeWrite = useRef<{ id: number; batch?: BatchControl; cancelRequested?: boolean } | null>(null);
  const batchView = useRef({ apps, filtered, multi, listUpdating });
  useLayoutEffect(() => {
    batchView.current = { apps, filtered, multi, listUpdating };
  }, [apps, filtered, multi, listUpdating]);
  const batchIgnoreRules = useRef<{ publishers: readonly string[]; names: readonly string[]; paths:readonly string[] } | null>(null);
  useLayoutEffect(() => {
    batchIgnoreRules.current = { publishers: ignorePub, names: ignoreName, paths:ignorePaths };
    return () => { batchIgnoreRules.current = null; };
  }, [ignorePub, ignoreName, ignorePaths]);
  const canProcessBatchApp = useCallback((app: InstalledApp) => {
    const rules = batchIgnoreRules.current;
    return !!rules && !isAppIgnored(app, rules.publishers, rules.names,rules.paths);
  }, []);

  const backupEnabledRef = useRef(false);
  /** Invalidates an in-flight verify probe when a newer cleanup starts. */
  /** Only the latest dry-run may write its report. */
  const dryRunSeqRef = useRef(0);
  /** Invalidates force-clean's internal analyze when a newer one starts. */
  const forceAnalyzeSeqRef = useRef(0);

  const invalidateReview = useCallback((error: unknown) => {
    if (!selected || uninstallReviewReceipt === undefined) return;
    const rescan = rescanFailure(error);
    if (!["expired", "installed", "unverified"].includes(rescan.phase)) return;
    updateUninstallRescan({ app: selected, receipt: uninstallReviewReceipt, rescan });
    setScan?.(null);
    setSelectedPaths?.(new Set());
  }, [selected, uninstallReviewReceipt, updateUninstallRescan, setScan, setSelectedPaths]);

  const runControlledCleanup = useCallback(async (
    app: InstalledApp, items: CleanupItem[], options: FullCleanupOptions, batch?: BatchControl,
  ) => {
    const id = await api.beginCleanupOperation().catch(error => {
      if (batch) throw new BeforeDispatch(formatError(error, "cleanup"));
      throw error;
    });
    activeWrite.current = { id, batch };
    if (!batch) {
      setCleanupId(id);
      setCancelRequestedId(undefined);
    }
    try {
      if (batch?.current) throw new BeforeDispatch("cleanup cancelled");
      batch?.dispatch(app, id);
      const report = await api.fullCleanup(app, items, options, id);
      beginReview(report);
      return report;
    } catch (error) {
      // A failed invocation may have left the reservation unclaimed.
      void api.cancelCleanup(id).catch(() => {});
      throw error;
    } finally {
      if (activeWrite.current?.id === id) {
        activeWrite.current = null;
        if (!batch) setCleanupId(undefined);
      }
    }
  }, []);

  const forceClean = useCallback(
    async (appOverride?: InstalledApp) => {
      const target = appOverride ?? listSelected;
      if (!target || forceBusy || busyRef.current) return;
      setForceBusy(true);
      busyRef.current = true;
      const aseq = ++forceAnalyzeSeqRef.current;
      let scanId: number | undefined;
      try {
        // Use a real scan task: the registry caches are only reused inside one,
        // and the task is what makes the walk cancellable and reportable.
        scanId = await api.beginAssociationScan();
        const r = await api.analyze(target, scanId);
 // A newer force-clean/analyze started while this one was in flight.
        if (aseq !== forceAnalyzeSeqRef.current) return;
        const items = r.items.filter(defaultSelectable);
        if (!items.length) {
          toast.info(L.toastForceCleanEmpty);
          return;
        }
        const forceRiskNote = formatRiskNote(buildCleanupRiskBits(items, L), L.riskNoteTitle);
        const { ok, checked } = await requestConfirmEx({
          title: L.forceClean,
          message: `${prettyAppName(target.name, target.source)}\n${L.confirmForceRiskPrefix(riskTierLabel(maxRiskOf(items), L))}${forceRiskNote}\n${L.forceCleanHint}`,
          confirmLabel: L.forceClean,
          danger: true,
          checkbox: { label: L.confirmBackupBeforeCleanup, defaultChecked: false, status: L.cleanupBackupStatus },
        });
        if (!ok) return;
        const report = await api.fullCleanup(target, items, {
          dry_run: false,
          skip_official_uninstall: true,
          backup_enabled: checked,
          ...(r.scope_revision !== undefined && { scope_revision: r.scope_revision }),
        // the user can decline a restore point; the backend still
        // owns the decision when this is absent.
        restore_point: loadRestorePointPref(),
          cleanup_source:
            target.source === "Orphan" || target.source === "Monitor"
              ? (target.source.toLowerCase() as "orphan" | "monitor")
              : "force",
        });
        startReportReview(report, target);
        if (report.aborted) {
          const message = cleanupAbortText(report, L);
          toast.error(message);
          setError(message);
          setReport(report);
          setAiReportNote(null);
          return;
        }
        cleanupFeedback(report, L, undefined, `${L.forceClean}: ${prettyAppName(target.name, target.source)} · `);
        setReport(report);
 // a new report must never inherit the previous cleanup's
 // post-cleanup verify list or AI narrative.
        setAiReportNote(null);
        void refreshApps();
      } catch (e) {
        if (scanId !== undefined) void api.cancelAssociationScan(scanId).catch(() => {});
        setError(formatError(e, "cleanup"));
        toast.error(formatError(e, "cleanup"));
      } finally {
        busyRef.current = false;
        setForceBusy(false);
      }
    },
    [listSelected, forceBusy, L, refreshApps, setError, setReport, busyRef, setAiReportNote],
  );

  const dryRun = useCallback(async () => {
    if (!scan || !selected) return;
 // Never overlap dry-run with another busy cleanup/uninstall.
    if (busyRef.current) return;
    busyRef.current = true;
    const items = scan.items.filter((it) => selectedPaths.has(cleanupItemKey(it)));
    const seq = ++dryRunSeqRef.current;
    setDryRunning(true);
    try {
      const r = await api.dryRun(selected, items, {
        ...(scan.scope_revision !== undefined && { scope_revision: scan.scope_revision }),
        ...(uninstallReviewReceipt !== undefined && { uninstall_review: uninstallReviewReceipt }),
        cleanup_source:
          selected.source === "Monitor"
            ? "monitor"
            : selected.source === "Orphan"
              ? "orphan"
              : "uninstall",
      });
      if (seq !== dryRunSeqRef.current) return;
      setPreviewSelection({ scan, keys: selectedPaths });
      setReport(r);
      setAiReportNote(null);
    } catch (e) {
      if (seq !== dryRunSeqRef.current) return;
      invalidateReview(e);
      setError(formatError(e, "cleanup"));
    } finally {
      if (seq === dryRunSeqRef.current) setDryRunning(false);
      busyRef.current = false;
    }
  }, [
    scan,
    selected,
    selectedPaths,
    uninstallReviewReceipt,
    setReport,
    setAiReportNote,
    setError,
    busyRef,
    invalidateReview,
  ]);

  const execReal = useCallback(async (opts?: { slotHeld?: boolean; vendorReview?: string }) => {
    if (!scan || !selected) {
      if (opts?.slotHeld) busyRef.current = false;
      return;
    }
    if (opts?.slotHeld) {
 // Caller already owns busyRef (confirm pipeline).
    } else if (busyRef.current) {
      return;
    } else {
      busyRef.current = true;
    }
    const items = scan.items.filter((it) => selectedPaths.has(cleanupItemKey(it)));
    setCleaning(true);
    let afterCleanup: { app: InstalledApp; report: FullCleanupReport } | null = null;
    try {
      const r = await runControlledCleanup(selected, items, {
        dry_run: false,
        ...(scan.scope_revision !== undefined && { scope_revision: scan.scope_revision }),
        ...(uninstallReviewReceipt !== undefined && { uninstall_review: uninstallReviewReceipt }),
 // Residual cleanup after official uninstall never re-runs official uninstaller.
 // Normal analysis runs official uninstall unless advanced direct cleanup is selected.
        skip_official_uninstall: !runOfficial,
        ...(opts?.vendorReview && { vendor_review: opts.vendorReview }),
        backup_enabled: backupEnabledRef.current,
        // the user can decline a restore point; the backend still
        // owns the decision when this is absent.
        restore_point: loadRestorePointPref(),
        cleanup_source:
          selected.source === "Monitor"
            ? "monitor"
            : selected.source === "Orphan"
              ? "orphan"
              : !useOfficial && !residualFromUninstall ? "force" : "uninstall",
      });
      startReportReview(r, selected);
      setReport(r);
      const review = runOfficial && uninstallReviewFromResult(selected, {
        ok: r.uninstall_ok, message: r.uninstall_message, reboot: r.reboot_pending, receipt: r.uninstall_review,
      });
      if (review) setUninstallReview(review);
      if (runOfficial && r.uninstall_ok) {
        setSelectedPaths?.(new Set());
        setScan?.(null);
      }
      if (r.aborted) {
        invalidateReview(r.uninstall_message);
        const msg = [cleanupAbortText(r, L), r.reboot_gate_persisted === false && L.rebootGateNotPersisted,
          r.review_record_failed && L.pendingReviewSaveFailed].filter(Boolean).join(" ");
        // A 1641/pending report is not a failure: the uninstaller succeeded and
        // deletion was postponed until the restart. Do not style it as one.
        if (r.reboot_pending) toast.info(msg);
        else toast.error(msg);
        setError(msg);
        setAiReportNote(null);
        void refreshApps();
        return;
      }
      setAiReportNote(null);
      setSelectedPaths?.(new Set());
      setScan?.(null);
      if (r.failed > 0) {
        toast.error(L.batchDetail(r.deleted, r.failed));
      } else if (!cleanupAccomplishedSomething(r)) {
        // `failed === 0` here used to mean "success". A selection the keep
        // rules refused every row of also has `failed === 0`, and it was
        // reported as a green "成功 0 · 失败 0".
        toast.error(cleanupNothingText(r, L));
      } else {
        toast.success(cleanupOutcomeText(r, L));
      }
      if (!review && uninstallReviewReceipt !== undefined) {
        updateUninstallRescan({ app: selected, receipt: uninstallReviewReceipt, rescan: { phase: "not_started" } });
      }
      if (r.uninstall_ok && selected) {
        afterCleanup = { app: selected, report: r };
      }
      void refreshApps();
    } catch (e) {
      invalidateReview(e);
      setError(formatError(e, "cleanup"));
      toast.error(formatError(e, "cleanup"));
    } finally {
      backupEnabledRef.current = false;
      busyRef.current = false;
      setCleaning(false);
    }
    // Start the post-cleanup rescan only after the cleanup released busyRef;
    // otherwise the nested analyze inherits an external hold while the ref is
    // already free, letting another destructive action start mid-scan.
    if (afterCleanup) onAfterCleanup?.(afterCleanup.app, afterCleanup.report);
  }, [
    scan,
    selected,
    selectedPaths,
    refreshApps,
    runOfficial,
    useOfficial,
    uninstallReviewReceipt,
    setSelectedPaths,
    setScan,
    residualFromUninstall,
    L,
    onAfterCleanup,
    setReport,
    setAiReportNote,
    setUninstallReview,
    updateUninstallRescan,
    setError,
    busyRef,
    runControlledCleanup,
    invalidateReview,
  ]);

  const riskRequest = useRef<symbol | null>(null);
  const [riskBusy, setRiskBusy] = useState(false);
  useLayoutEffect(() => {
    setRiskBusy(false);
    setAiRisk(null);
    return () => { riskRequest.current = null; };
  }, [intent, aiEnabled, aiRevision, setAiRisk, checkAiTarget]);

  const runAiRisk = useCallback(async () => {
    if (!aiEnabled || !selected || !scan || riskRequest.current || busyRef.current || currentIntent.current !== intent) return;
    const picked = scan.items.filter(it => selectedPaths.has(cleanupItemKey(it)));
    if (!picked.length) return;
    const id = Symbol();
    riskRequest.current = id;
    setRiskBusy(true);
    try {
      const kinds: Record<string, number> = {};
      for (const it of picked) {
        kinds[it.kind] = (kinds[it.kind] || 0) + 1;
      }
      if (checkAiTarget && (!await checkAiTarget(selected) || riskRequest.current !== id)) return;
      const brief = await api.aiRiskBrief({
        appName: selected.name,
        publisher: selected.publisher || "",
        action: residualFromUninstall ? "residual_cleanup" : "cleanup",
        itemCount: picked.length,
        kindCounts: kinds,
        hasService: picked.some((it) => it.kind.toLowerCase().includes("service")),
        hasRunKey: picked.some(
          (it) =>
            it.path.toLowerCase().includes("\\run") || it.kind.toLowerCase().includes("run"),
        ),
        hasSharedHint: picked.some((it) => it.shared),
      }, selected, selected.source === "Monitor" ? {
        scopeRevision: scan.scope_revision,
        selection: picked.map(item => [item.kind,item.path]),
      } : undefined);
      if (riskRequest.current !== id || (checkAiTarget && !await checkAiTarget(selected)) || riskRequest.current !== id) return;
      setAiRisk(brief || null);
      if (!brief) toast.info(L.aiRiskBriefFailed);
    } catch {
      if (riskRequest.current === id) {
        setAiRisk(null);
        toast.info(L.aiRiskBriefFailed);
      }
    } finally {
      if (riskRequest.current === id) {
        riskRequest.current = null;
        setRiskBusy(false);
      }
    }
  }, [aiEnabled, selected, scan, selectedPaths, intent, busyRef, residualFromUninstall, setAiRisk, L, checkAiTarget]);

  /** Confirm vault + compressed key risks (full narrative lives in scan conclusion). */
  const handleCleanupConfirm = useCallback(async () => {
    if (!scan || !selected) return;
    if (busyRef.current) {
      toast.info(L.taskBusy);
      return;
    }
    // A pending optional brief never holds the write lock.
    busyRef.current = true;
    const stillCurrent = () => currentIntent.current === intent;
    let transferred = false;
    try {
    const picked = scan.items.filter((it) => selectedPaths.has(cleanupItemKey(it)));
    const n = picked.length;
    if (n === 0) {
    // Return to selection when no cleanup targets remain.
      toast.info(L.selectRowHint);
      busyRef.current = false;
      return;
    }
    let message = `${L.riskTierPrefix(riskTierLabel(maxRiskOf(picked), L))}\n${L.cleanupConfirmOptionalBackup(
      n,
      runOfficial,
    )}`;
 // Never truncate: high-risk must stay visible.
    message = `${message}${formatRiskNote(buildCleanupRiskBits(picked, L), L.riskNoteTitle)}`;
    if (picked.some((it) => /\\common files\\/i.test(it.path))) {
      message = `${message}\n\n${L.confirmCommonFilesHint}`;
    }
    if (picked.some(item => item.kind === "path")) {
      const counts = new Map<string,number>();
      for (const item of picked) {
        const label = cleanupKindLabel(item, L);
        counts.set(label, (counts.get(label) ?? 0) + 1);
      }
      message += "\n\n" + Array.from(counts, ([label, count]) => label + " × " + count).join("\n");
    }
    if (aiEnabled && selected && aiRisk) {
      message = `${message}\n\n${L.aiRiskTitle}: ${aiRisk.slice(0, 160)}`;
    }
    if (!stillCurrent()) return;
    const highRiskCount = picked.filter(isKeepItem).length;
    const { ok, checked } = await requestConfirmEx({
      title: L.cleanup,
      message,
      confirmLabel: runOfficial ? L.uninstallAndCleanup : L.confirmCleanupCount(n),
      holdMs: highRiskCount ? undefined : 0,
      holdLabel: highRiskCount ? L.holdToConfirmCleanupCount(highRiskCount) : undefined,
      danger: true,
      checkbox: { label: L.confirmBackupBeforeCleanup, defaultChecked: false, status: L.cleanupBackupStatus },
    });
    if (!stillCurrent()) {
      toast.info(L.cleanupSelectionChanged);
      return;
    }
    if (!ok) {
      busyRef.current = false;
      return;
    }
    const vendorReview = runOfficial && selected ? await confirmVendor(selected, checked, undefined, stillCurrent, n) : undefined;
    if (!stillCurrent() || (runOfficial && !vendorReview)) return;
    backupEnabledRef.current = checked;
    transferred = true;
    await execReal({ slotHeld: true, vendorReview });
    } catch (error) {
      toast.error(formatError(error, "cleanup"));
      busyRef.current = false;
    } finally {
      if (!transferred) busyRef.current = false;
    }
  }, [
    scan,
    selected,
    selectedPaths,
    runOfficial,
    aiEnabled,
    aiRisk,
    L,
    execReal,
    busyRef,
    intent,
  ]);

  const startBatch = useCallback(async (intent: Intent, includeOutside = false) => {
    if (busyRef.current || starting.current || batching) return;
    const original = intent === "new" ? undefined : currentBatch;
    const selection = () => {
      const view = batchView.current;
      const rows = selectedApps(view.apps, view.filtered, view.multi);
      return (includeOutside ? rows.all : rows.current).filter(canProcessBatchApp);
    };
    const ledger: BatchItemResult[] = original?.rows ?? selection().map((app, i) => ({
      key: appKey(app), app, number: i + 1, name: app.name, status: "not_run", detail: "",
    }));
    const targets = candidates(ledger, intent).filter(target => canProcessBatchApp(target.app));
    if (!targets.length) { toast.info(intent === "new" ? L.selectRowHint : L.batchNone); return; }
    const ticket = Symbol();
    const valid = () => {
      if (preflight.current !== ticket || busyRef.current || batchView.current.listUpdating) return false;
      if (original) return currentId.current === original.id;
      const expected = targets.filter(x => canProcessBatchApp(x.app));
      const live = selection();
      return live.length === expected.length && live.every((app, i) => installIdentity(app) === installIdentity(expected[i]!.app));
    };
    starting.current = true;
    let dispatched = false;
    preflight.current = ticket;
    setChecking(true);
    setBatchIndex(0);
    setBatchTotal(targets.length);
    setBatchCurrent(L.batchChecking);
    try {
      const approved = await confirmAttempt(targets, intent, original, canProcessBatchApp, valid);
      if (!approved || !valid()) return;
      dispatched = true;
      preflight.current = null;
      setChecking(false);
      const {queue, stamps, receipts, account, backup, stop, excluded} = approved;
      const attempt = ++sequence.current;
      const id = original?.id ?? attempt;
      currentId.current = id;
      const skips = new Map(excluded.map(x => [installIdentity(x.app), x]));
      const withExclusions = (latest: BatchItemResult[]) => latest.map(row => {
        const skip = row.app && skips.get(installIdentity(row.app));
        if (!skip) return row;
        return { ...row, name: skip.hidden ? L.backendAppIgnored : row.name, app: skip.hidden ? undefined : row.app,
          status: "skipped" as const, skipReason: "protected" as const, detail: skip.detail, attempt };
      });
      const ids = new Map<string,number>();
      const control: BatchControl = {id: Symbol(), current: false, dispatch: (app, operation) => {
        ids.set(installIdentity(app), operation);
      }};
      const save = (results: BatchItemResult[]) => {
        if (activeBatch.current !== control) return;
        setSessions(all => {
          const latest = all.find(x => x.id === id)?.rows ?? ledger;
          const rows = mergeAttempt(withExclusions(latest), queue, results, attempt).map(row => {
            const operationId = row.app && ids.get(installIdentity(row.app));
            const stamp = row.app && stamps.get(installIdentity(row.app));
            const next = stamp ? { ...row, stamp } : row;
            return operationId === undefined ? next : { ...next, operationId, dispatched: true };
          });
          return [{ id, account, backup, stop, rows }, ...all.filter(x => x.id !== id)];
        });
      };
      setBatchTotal(queue.length);
      activeBatch.current = control;
      setBatchId(control.id);
      busyRef.current = true;
      let published = false;
      try {
        await runBatchCleanup(queue, batchUseOfficial, appKey, {
          onIndex: setBatchIndex,
          onCurrent: setBatchCurrent,
          onResults: rows => { if (rows.length) { save(rows); published = true; } },
          onShowSummary: setShowBatchSummary,
          onSetBatching: setBatching,
          onDoneKeys: keys => setMulti(m => {
            const next = new Set(m);
            for (const key of keys) next.delete(key);
            return next;
          }),
          cancelRef: control,
          canProcessApp: canProcessBatchApp,
          runCleanup: (app, items, options) => {
            const stamp = stamps.get(installIdentity(app));
            if (!options.skip_official_uninstall && !stamp) throw new BeforeDispatch(L.batchItemChanged);
            return runControlledCleanup(app, items, stamp ? {...options, batch_stamp:stamp} : options, control);
          },
        }, backup, receipts, stop);
        await refreshApps();
      } finally {
        if (!published) { save([]); setShowBatchSummary(true); }
        activeBatch.current = null;
        setBatchId(null);
        busyRef.current = false;
      }
    } catch (error) {
      if (preflight.current === ticket || dispatched) {
        const message = formatError(error, "cleanup");
        toast.error(message);
        setError(message);
      }
    } finally {
      if (preflight.current === ticket || dispatched) {
        preflight.current = null;
        setChecking(false);
        starting.current = false;
      }
    }
  }, [L, currentBatch, setMulti, setError, busyRef, batchUseOfficial, batching, refreshApps, runControlledCleanup, canProcessBatchApp]);

  const batchCleanup = useCallback((includeOutside = false) => startBatch("new", includeOutside), [startBatch]);

  const cancelBatch = useCallback(() => {
    if (preflight.current) {
      preflight.current = null;
      setChecking(false);
      starting.current = false;
      toast.info(L.batchCancelled);
      return;
    }
    const batch = activeBatch.current;
    if (!batch || batch.id !== batchId) return;
    batch.current = true;
    const write = activeWrite.current;
    if (write?.batch === batch && !write.cancelRequested) {
      write.cancelRequested = true;
      void api.cancelCleanup(write.id).then(accepted => {
        if (!accepted && activeWrite.current === write) toast.info(L.cleanupCancelTooLate);
      }).catch(error => {
        if (activeWrite.current !== write || activeBatch.current !== batch) return;
        write.cancelRequested = false;
        toast.error(formatError(error, "cleanup"));
      });
    }
    toast.info(L.batchCancelHint);
  }, [L, batchId]);

  const cancelCleanup = useCallback(() => {
    const write = activeWrite.current;
    if (cleanupId === undefined || write?.id !== cleanupId || write.cancelRequested) return;
    write.cancelRequested = true;
    setCancelRequestedId(cleanupId);
    void api.cancelCleanup(cleanupId).then(accepted => {
      if (activeWrite.current !== write) return;
      toast.info(accepted ? t().cleanupCancelWaiting : t().cleanupCancelTooLate);
    }).catch(error => {
      if (activeWrite.current !== write) return;
      write.cancelRequested = false;
      setCancelRequestedId(undefined);
      toast.error(formatError(error, "cleanup"));
    });
  }, [cleanupId]);

  const retryFailedBatch = useCallback(() => { void startBatch("retry"); }, [startBatch]);
  const batchActions = useMemo<BatchActions>(() => {
    const update = (row: BatchItemResult, next: BatchItemResult) => {
      // Keep the generation and row identity captured at the time of dispatch.
      setSessions(all => all.map(session => session.id !== currentBatch?.id ? session : {
        ...session, rows: session.rows.map(old => old === row ? next : old),
      }));
    };
    return {
      ids: sessions.map(x => x.id), current: currentBatch?.id,
      choose: id => {
        if (busyRef.current || starting.current) return;
        currentId.current = id;
        setSessions(all => [...all.filter(x => x.id === id), ...all.filter(x => x.id !== id)]);
        setShowBatchSummary(true);
      },
      resume: () => { void startBatch("resume"); },
      check: async row => {
        if (!row.operationId || !row.app || row.status !== "unknown" || observations.current.has(row)) return;
        // The immutable row captures the attempt, operation and receipt. A
        // response to a retired attempt must do nothing, including no reads.
        const app = row.app;
        const current = () => activeSessions.current.some(session =>
          session.id === currentBatch?.id && session.rows.includes(row)) && canProcessBatchApp(app);
        if (!current()) return;
        observations.current.add(row);
        let terminal = false;
        try {
          const result = await api.inspectCleanupRequest(row.operationId, app);
          if (!current() || row.operationId !== result.operation_id) return;
          const next = observation(row, result.report, result.late);
          if (next === row) toast.info(L.batchPending);
          else {
            terminal = true;
            update(row, next);
          }
        } catch (err) {
          if (current()) toast.error(formatError(err, "cleanup"));
        } finally {
          if (!terminal) observations.current.delete(row);
        }
      },
      single: async (row, launch) => {
        if (!row.app || row.readOnly || !["not_run","review"].includes(row.status) || busyRef.current || starting.current) return;
        starting.current = true;
        try {
          const fresh = await api.prepareBatch([{app: row.app}]);
          if (fresh.account !== currentBatch?.account || fresh.states[0] !== "ready" || (row.stamp && row.stamp !== fresh.stamps[0]) || !canProcessBatchApp(row.app)) {
            toast.info(L.reviewIdentity);
            return;
          }
          let operationId: number | undefined;
          const result = await launch(row.app, id => { operationId = id; });
          if (!result) return;
          const reboot = result.reboot_initiated || uninstallNeedsRestart(result.message);
          const unknown = result.message.startsWith("vendor:");
          update(row, { ...row, attempt: ++sequence.current, dispatched: true, operationId,
            previous: lastExecution(row), report: undefined,
            status: reboot ? "reboot" : unknown ? "unknown" : result.ok ? "ok" : "failed",
            detail: backendText(result.message), officialDone: result.ok, uninstallReview: reboot ? undefined : result.uninstall_review,
            readOnly: unknown, reviewRecordFailed: result.review_record_failed || row.reviewRecordFailed,
            gateSaveFailed: result.reboot_gate_persisted === false || row.gateSaveFailed });
          setMulti(old => {const next=new Set(old); next.delete(row.key); return next;});
        } catch (err) { toast.error(formatError(err, "cleanup")); }
        finally { starting.current = false; setShowBatchSummary(true); }
      },
    };
  }, [sessions, currentBatch, busyRef, startBatch, L, canProcessBatchApp, setMulti]);

  return {
    forceBusy,
    dryRunning,
    cleaning,
    canCancelCleanup: cleanupId !== undefined && cancelRequestedId !== cleanupId,
    previewStale: previewSelection !== null && (previewSelection.scan !== scan || previewSelection.keys !== selectedPaths),
    batching: batching || checking,
    batchStarting: starting,
    batchIndex,
    batchTotal,
    batchCurrent,
    batchResults,
    showBatchSummary,
    setShowBatchSummary,
    forceClean,
    dryRun,
    handleCleanupConfirm,
    riskBusy,
    runAiRisk,
    batchCleanup,
    cancelBatch,
    cancelCleanup,
    retryFailedBatch,
    batchActions,
  };
}
