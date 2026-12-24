import { confirmVendor } from "../lib/vendorReview";
import { cleanupItemKey } from "../lib/cleanupPlan";
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api, type FullCleanupOptions } from "../lib/api";
import type { CleanupItem, CleanupReport, FullCleanupReport, InstalledApp, ScanResult } from "../types";
import type { Strings } from "../i18n";
import { t } from "../i18n";
import { formatError, prettyAppName, sourceLabel } from "../lib/format";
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
import { selectedApps, installIdentity } from "../lib/batchSelection";
import { runBatchCleanup } from "../lib/batchEngine";
import { cleanupAbortText, cleanupAccomplishedSomething, cleanupFeedback, cleanupNothingText, cleanupOutcomeText } from "../lib/cleanupFeedback";
import type { BatchItemResult } from "../components/BatchPanels";
import { loadRestorePointPref } from "../lib/restorePointPref";
import { rescanFailure, uninstallReviewFromResult, type UninstallReview } from "../lib/uninstallReview";

type BatchControl = { id: symbol; current: boolean };
const NO_IGNORE_RULES: readonly string[] = [];

function batchTargetNames(apps: InstalledApp[], L: Strings) {
  const names = apps.map(app => prettyAppName(app.name, app.source));
  const counts = new Map<string, number>();
  for (const name of names) counts.set(name, (counts.get(name) ?? 0) + 1);
  return apps.map((app, i) => {
    const name = names[i]!;
    const label = counts.get(name) === 1 ? name : [
      name, app.version, sourceLabel(app.source, L), app.install_location || app.registry_key,
    ].filter(Boolean).join(" · ");
    return label.replace(/[\r\n\t\u2028\u2029]/g, " ");
  });
}

/** Grouped cleanup setters. */
export type CleanupFlowSetters = {
  setSelectedPaths?: (paths: Set<string>) => void;
  setScan?: (scan: ScanResult | null) => void;
  setMulti: (updater: Set<string> | ((m: Set<string>) => Set<string>)) => void;
  setUninstallReview: (v: UninstallReview) => void;
  updateUninstallRescan: (v: UninstallReview) => void;
  setAiRisk: (v: string | null) => void;
  setReport: (r: CleanupReport | FullCleanupReport | null) => void;
  setVerifyRows: (rows: { path: string; kind: string; still_there: boolean }[] | null) => void;
  setAiReportNote: (v: string | null) => void;
  setError: (e: string | null) => void;
};

/** Force-clean / dry-run / real cleanup / beginner batch handlers. */
export function useCleanupHandlers({
  L,
  selected: listSelected,
  scanTarget = listSelected,
  currentReport,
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
  ignorePub = NO_IGNORE_RULES,
  ignoreName = NO_IGNORE_RULES,
  flow,
  refreshApps,
  onAfterCleanup,
  busyRef,
}: {
  L: Strings;
  selected: InstalledApp | null;
  scanTarget?: InstalledApp | null;
  currentReport?: { current: CleanupReport | FullCleanupReport | null };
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
  ignorePub?: readonly string[];
  ignoreName?: readonly string[];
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
    setVerifyRows,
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
  const [batchResults, setBatchResults] = useState<BatchItemResult[]>([]);
  const [showBatchSummary, setShowBatchSummary] = useState(false);
  const [batchId, setBatchId] = useState<symbol | null>(null);
  const activeBatch = useRef<BatchControl | null>(null);
  const activeWrite = useRef<{ id: number; batch?: BatchControl; cancelRequested?: boolean } | null>(null);
  const batchView = useRef({ apps, filtered, multi, listUpdating });
  useLayoutEffect(() => {
    batchView.current = { apps, filtered, multi, listUpdating };
  }, [apps, filtered, multi, listUpdating]);
  const batchQueueRef = useRef<InstalledApp[]>([]);
  const batchIgnoreRules = useRef<{ publishers: readonly string[]; names: readonly string[] } | null>(null);
  useLayoutEffect(() => {
    batchIgnoreRules.current = { publishers: ignorePub, names: ignoreName };
    return () => { batchIgnoreRules.current = null; };
  }, [ignorePub, ignoreName]);
  const canProcessBatchApp = useCallback((app: InstalledApp) => {
    const rules = batchIgnoreRules.current;
    return !!rules && !isAppIgnored(app, rules.publishers, rules.names);
  }, []);

  const backupEnabledRef = useRef(false);
  /** Invalidates an in-flight verify probe when a newer cleanup starts. */
  const verifySeqRef = useRef(0);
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
    const id = await api.beginCleanupOperation();
    activeWrite.current = { id, batch };
    if (!batch) {
      setCleanupId(id);
      setCancelRequestedId(undefined);
    }
    try {
      if (batch?.current) throw new Error("cleanup cancelled");
      return await api.fullCleanup(app, items, options, id);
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
        if (report.aborted) {
          const message = cleanupAbortText(report, L);
          toast.error(message);
          setError(message);
          setReport(report);
          setVerifyRows(null);
          setAiReportNote(null);
          return;
        }
        cleanupFeedback(report, L, undefined, `${L.forceClean}: ${prettyAppName(target.name, target.source)} · `);
        setReport(report);
 // a new report must never inherit the previous cleanup's
 // post-cleanup verify list or AI narrative.
        setVerifyRows(null);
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
    [listSelected, forceBusy, L, refreshApps, setError, setReport, busyRef, setVerifyRows, setAiReportNote],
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
      setVerifyRows(null);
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
    setVerifyRows,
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
    verifySeqRef.current += 1;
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
        const msg = cleanupAbortText(r, L);
        // A 1641/pending report is not a failure: the uninstaller succeeded and
        // deletion was postponed until the restart. Do not style it as one.
        if (r.reboot_pending) toast.info(msg);
        else toast.error(msg);
        setError(msg);
        setVerifyRows(null);
        setAiReportNote(null);
        void refreshApps();
        return;
      }
      setAiReportNote(null);
      setVerifyRows(null);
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
 // Re-check cleaned paths
      const vseq = ++verifySeqRef.current;
      void api
        .verifyLeftovers(items)
        .then((rows) => {
          if (vseq === verifySeqRef.current && (!currentReport || currentReport.current === r)) setVerifyRows(rows);
        })
        .catch(() => {});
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
    setVerifyRows,
    setUninstallReview,
    updateUninstallRescan,
    setError,
    busyRef,
    currentReport,
    runControlledCleanup,
    invalidateReview,
  ]);

  const riskRequest = useRef<symbol | null>(null);
  const [riskBusy, setRiskBusy] = useState(false);
  useLayoutEffect(() => {
    setRiskBusy(false);
    setAiRisk(null);
    return () => { riskRequest.current = null; };
  }, [intent, aiEnabled, aiRevision, setAiRisk]);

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
      });
      if (riskRequest.current !== id) return;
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
  }, [aiEnabled, selected, scan, selectedPaths, intent, busyRef, residualFromUninstall, setAiRisk, L]);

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
 // FE-N3 / never confirm an empty cleanup set — say "select rows", not "cleanup".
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
    const vendorReview = runOfficial && selected ? await confirmVendor(selected, checked, undefined, stillCurrent) : undefined;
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

  const startBatch = useCallback(
    async (queueOverride?: InstalledApp[], reviewReceipts: ReadonlyMap<string, number> = new Map(), includeOutside = false) => {
      const selection = () => {
        const view = batchView.current;
        const rows = selectedApps(view.apps, view.filtered, view.multi);
        return includeOutside ? rows.all : rows.current;
      };
      if (batchView.current.listUpdating) { toast.info(L.cleanupSelectionChanged); return; }
      let queue = (queueOverride ?? selection()).filter(canProcessBatchApp);
      if (!queue.length) {
        toast.info(L.selectRowHint);
        return;
      }
      if (busyRef.current || batching) return;
      let backup = false;
      while (queue.length) {
        const { ok, checked } = await requestConfirmEx({
          title: L.batchUninstall,
          message: [
            L.batchConfirm(queue.length, queue.some(app => !reviewReceipts.has(appKey(app)))),
            ...batchTargetNames(queue, L).map(name => `• ${name}`),
          ].join("\n"),
          confirmLabel: L.batchUninstall,
          danger: true,
          checkbox: { label: L.confirmBackupBeforeCleanup, defaultChecked: backup, status: L.cleanupBackupStatus },
        });
        if (!ok || busyRef.current) return;
        backup = checked;
        const stillEligible = queue.filter(canProcessBatchApp);
        const live = queueOverride ? stillEligible : selection().filter(canProcessBatchApp);
        if (batchView.current.listUpdating || live.length !== stillEligible.length ||
          live.some((app, index) => installIdentity(app) !== installIdentity(stillEligible[index]!))) {
          toast.info(L.cleanupSelectionChanged);
          return;
        }
        if (stillEligible.length === queue.length) break;
        queue = stillEligible;
        toast.info(L.backendAppIgnored);
      }
      if (!queue.length) return;
      setBatchTotal(queue.length);
      batchQueueRef.current = queue;
      const control = { id: Symbol(), current: false };
      activeBatch.current = control;
      setBatchId(control.id);
      try {
        busyRef.current = true;
        await runBatchCleanup(
          queue,
          batchUseOfficial,
          appKey,
          {
            onIndex: setBatchIndex,
            onCurrent: setBatchCurrent,
            onResults: setBatchResults,
            onShowSummary: setShowBatchSummary,
            onSetBatching: setBatching,
            onDoneKeys: (keys) => {
 // remove finished keys without clearing failed multi selections.
              setMulti((m) => {
                const okSet = new Set(keys);
                const n = new Set(m);
                for (const k of okSet) n.delete(k);
                return n;
              });
            },
            cancelRef: control,
            canProcessApp: canProcessBatchApp,
            runCleanup: (app, items, options) => runControlledCleanup(app, items, options, control),
          },
          backup,
          reviewReceipts,
          true,
        );
 // List must reflect uninstalled apps immediately.
        await refreshApps();
      } catch (e) {
        setError(formatError(e, "cleanup"));
      } finally {
        activeBatch.current = null;
        setBatchId(null);
        busyRef.current = false;
      }
    },
    [L, setMulti, setError, busyRef, batchUseOfficial, batching, refreshApps, runControlledCleanup, canProcessBatchApp],
  );

  const batchCleanup = useCallback((includeOutside = false) =>
    startBatch(undefined, undefined, includeOutside), [startBatch]);

  const cancelBatch = useCallback(() => {
    const batch = activeBatch.current;
    if (!batch || batch.id !== batchId) return;
    batch.current = true;
    const write = activeWrite.current;
    if (write?.batch === batch) void api.cancelCleanup(write.id).catch(() => {});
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

  const retryFailedBatch = useCallback(() => {
    const failed = batchResults.filter((r) => r.status === "failed");
    if (!failed.length) return;
    const keys = new Set(failed.filter(r => !r.officialDone || r.uninstallReview !== undefined).map(r => r.key));
    if (!keys.size) {
      toast.info(L.uninstallReviewExpired);
      return;
    }
    const queue = batchQueueRef.current.filter(a => keys.has(appKey(a)));
    const receipts = new Map(failed.flatMap(r => r.uninstallReview === undefined ? [] : [[r.key, r.uninstallReview] as const]));
    void startBatch(queue, receipts).catch(e => setError(formatError(e, "cleanup")));
  }, [batchResults, startBatch, setError, L]);

  return {
    forceBusy,
    dryRunning,
    cleaning,
    canCancelCleanup: cleanupId !== undefined && cancelRequestedId !== cleanupId,
    previewStale: previewSelection !== null && (previewSelection.scan !== scan || previewSelection.keys !== selectedPaths),
    batching,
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
  };
}
