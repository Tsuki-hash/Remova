import { space } from "../lib/spaceMeter";
import {useNativePathRules} from "./useRetainedPaths";
import {followOperation,vendorTerminal,unavailable,watching} from "../lib/cleanupObservation";
import { vendorChanged } from "../lib/pendingSources";
import { observeVendor, observedReport } from "../lib/uninstallFeedback";
import { beginReview, retainObservedReview } from "../lib/resultReview";
import { confirmVendor } from "../lib/vendorReview";
import { chosenItems, cleanupKindLabel, summarizeScanTotal } from "../lib/cleanupPlan";
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api, type FullCleanupOptions } from "../lib/api";
import type { CleanupItem, CleanupReport, FullCleanupReport, InstalledApp, ScanResult } from "../types";
import type { Strings } from "../i18n";
import { formatSize, t } from "../i18n";
import { useReadFailure } from "./useReadFailure";
import { diagnostic, publishDiagnostic } from "./useDiagnostic";
import { diagnosticReason, formatError, prettyAppName, sourceLabel } from "../lib/format";
import { startReportReview } from "../lib/rescanRounds";
import { captureConfirmIdle, requestConfirmEx } from "../lib/confirm";
import { isAppIgnored } from "../lib/ignoreApps";
import { toast } from "../lib/toast";
import {
  buildCleanupRiskBits,
  canSelectCleanup,
  leftoverReasonLine,
  formatRiskNote,
  isKeepItem,
  maxRiskOf,
  riskTierLabel,
} from "../lib/decision";
import { appKey, scanMatchesApp } from "../lib/appKey";
import { backendText, uninstallNeedsRestart } from "../lib/backendText";
import { applyExclusions, candidates, confirmAttempt, lastExecution, mergeAttempt, observation, type Session, type Intent } from "../lib/batchSession";
import { BeforeDispatch, selectedApps, installIdentity } from "../lib/batchSelection";
import { vendorDetail } from "../lib/batchOutcome";
import { runBatchCleanup } from "../lib/batchEngine";
import { cleanupAbortText, cleanupAccomplishedSomething, cleanupNothingText, cleanupOutcomeText } from "../lib/cleanupFeedback";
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
  claimVendor?: (app: InstalledApp) => () => boolean;
  setUninstallReview: (v: UninstallReview) => void;
  updateUninstallRescan: (v: UninstallReview) => void;
  setAiRisk: (v: string | null) => void;
  retirePreview?: () => void;
  setReport: (r: CleanupReport | FullCleanupReport | null, expected?: FullCleanupReport) => void;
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
  aiRecipient,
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
  aiRecipient?: import("../lib/modelTarget").NarrativeTarget | null;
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
  const runOfficial = !!selected && !scan?.forceOnly && useOfficial && !residualFromUninstall &&
    selected.source !== "Monitor" && selected.source !== "Orphan";
  const source: FullCleanupOptions["cleanup_source"] = selected?.source === "Monitor" ? "monitor"
    : selected?.source === "Orphan" ? "orphan"
    : scan?.forceOnly || (!useOfficial && !residualFromUninstall) ? "force" : "uninstall";
  const selectedIdentity = selected ? installIdentity(selected) : "";
  const selectionIdentity = JSON.stringify([...selectedPaths].sort());
  // A scan keeps its original target, even when a later inventory
  // points the same key at a different installation. Ignore size changes.
  const inventoryIdentity = useMemo(() => {
    if (!selected || selected.source === "Monitor" || selected.source === "Orphan") return null;
    const key = appKey(selected);
    const matches = apps.filter(app => appKey(app) === key);
    return matches.length === 1 ? installIdentity(matches[0]!) : matches.length;
  }, [selected, apps]);
  const intent = useMemo(() => ({ scan, selectedIdentity, inventoryIdentity, selectionIdentity, useOfficial,
    residualFromUninstall, uninstallReviewReceipt }),
  [scan, selectedIdentity, inventoryIdentity, selectionIdentity, useOfficial, residualFromUninstall, uninstallReviewReceipt]);
  const currentIntent = useRef<typeof intent | null>(null);
  useLayoutEffect(() => {
    currentIntent.current = intent;
    return () => { currentIntent.current = null; };
  }, [intent]);
  const {
    setMulti,
    setSelectedPaths,
    setScan,
    claimVendor,
    setUninstallReview,
    updateUninstallRescan,
    setAiRisk,
    setReport,
    retirePreview,
    setAiReportNote,
    setError,
  } = flow;
  const reportPreviewFailure = useReadFailure(setError);
  const [dryRunning, setDryRunning] = useState(false);
  const [cleaning, setCleaning] = useState(false);
  const [cleanupId, setCleanupId] = useState<number>();
  const [cancelRequestedId, setCancelRequestedId] = useState<number>();
  const [previewIntent, setPreviewIntent] = useState<typeof intent | null>(null);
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
  // Batch rows are observed on demand. An unresolved original operation
  // keeps its own reservation even if the active batch or page changes.
  const vendorReads=useRef(new Map<number,()=>void>());
  const expiredReads=useRef(new Set<number>());
  useLayoutEffect(()=>{
    const releases=vendorReads.current;
    return ()=>{for(const finish of releases.values()) finish(); releases.clear();};
  },[]);
  useLayoutEffect(()=>{
    const pending=new Set(sessions.flatMap(session=>session.rows.flatMap(row=>
      row.status==="unknown" && row.operationId!==undefined ? [row.operationId] : [])));
    const releases=vendorReads.current;
    for(const id of pending) {
      if(!releases.has(id) && !expiredReads.current.has(id)) releases.set(id,space.write());
    }
    for(const [id,finish] of releases) {
      if(!pending.has(id)){releases.delete(id);finish();}
    }
    for(const id of expiredReads.current) if(!pending.has(id)) expiredReads.current.delete(id);
  },[sessions]);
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
  // Hidden sessions can outlive both summary panels. Resolve the same
  // native aliases for pending rows even when neither panel is mounted.
  const observedLocations=useMemo(()=>sessions.flatMap(session=>session.rows.map(
    row=>row.app?.install_location ?? "")),[sessions]);
  const batchPaths=useMemo(()=>[...ignorePaths],[ignorePaths]);
  const {paths,pending,retry}=useNativePathRules(batchPaths,observedLocations);
  const visibility=useMemo(()=>({paths,pending,retry,source:ignorePaths,rows:batchResults}),
    [paths,pending,retry,ignorePaths,batchResults]);
  const batchIgnoreRules = useRef<{ publishers: readonly string[]; names: readonly string[]; paths:readonly string[] } | null>(null);
  useLayoutEffect(() => {
    batchIgnoreRules.current = { publishers: ignorePub, names: ignoreName, paths:visibility.paths };
    return () => { batchIgnoreRules.current = null; };
  }, [ignorePub, ignoreName, visibility.paths]);
  const canProcessBatchApp = useCallback((app: InstalledApp) => {
    const rules = batchIgnoreRules.current;
    return !!rules && !isAppIgnored(app, rules.publishers, rules.names,rules.paths);
  }, []);

  const releaseObservation=useCallback((id:number,terminal=false)=>{
    const end=vendorReads.current.get(id);
    if(!end)return;
    expiredReads.current.add(id);
    vendorReads.current.delete(id);
    end();
    if(terminal)vendorTerminal(id);
    else vendorChanged();
  },[]);

  // A hidden row has no controls. Keep the observation private and scoped
  // to its original operation, without opening a report or a retry.
  useLayoutEffect(()=>{
    const stop:Array<()=>void>=[];
    for(const session of sessions)for(const row of session.rows){
      const {app,operationId:id}=row;
      if(!app || !id || row.status!=="unknown" || expiredReads.current.has(id))continue;
      const hidden=row.restriction==="ignored" || isAppIgnored(app,ignorePub,ignoreName,
        visibility.pending ? ignorePaths : visibility.paths);
      if(!hidden)continue;
      stop.push(followOperation(id,()=>api.inspectCleanupRequest(id,app),state=>releaseObservation(id,state==="terminal")));
    }
    return ()=>stop.forEach(retire=>retire());
  },[sessions,ignoreName,ignorePub,ignorePaths,visibility.paths,visibility.pending,releaseObservation]);

  const backupEnabledRef = useRef(false);
  /** Invalidates an in-flight verify probe when a newer cleanup starts. */
  /** Only the latest dry-run may write its report. */
  const dryRunSeqRef = useRef(0);

  const invalidateReview = useCallback((error: unknown) => {
    if (!selected || uninstallReviewReceipt === undefined) return;
    const rescan = rescanFailure(error);
    if (!["expired", "installed", "unverified"].includes(rescan.phase)) return;
    updateUninstallRescan({ app: selected, receipt: uninstallReviewReceipt, rescan });
    setScan?.(null);
    setSelectedPaths?.(new Set());
  }, [selected, uninstallReviewReceipt, updateUninstallRescan, setScan, setSelectedPaths]);

  const runControlledCleanup = useCallback(async (
    app: InstalledApp, items: CleanupItem[], options: FullCleanupOptions, batch?: BatchControl, current?: () => boolean,
  ) => {
    const id = await api.beginCleanupOperation().catch(error => {
      if (batch) throw new BeforeDispatch(diagnosticReason(error));
      throw error;
    });
    activeWrite.current = { id, batch };
    if (!batch) {
      setCleanupId(id);
      setCancelRequestedId(undefined);
    }
    try {
      if (batch?.current) throw new BeforeDispatch("cleanup cancelled");
      if (current && !current()) throw new BeforeDispatch("selection changed");
      batch?.dispatch(app, id);
      const report = await api.fullCleanup(app, items, options, id);
      const isLatest = !options.skip_official_uninstall && (report.uninstall_ok || report.reboot_pending ||
        report.uninstall_status === "observing" || report.uninstall_message.startsWith("vendor:") ||
        uninstallNeedsRestart(report.uninstall_message)) ? claimVendor?.(app) : undefined;
      if (!options.skip_official_uninstall) vendorChanged();
      beginReview(report);
      return { report, id, isLatest };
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
  }, [claimVendor]);

  const dryRun = useCallback(async () => {
    if (!scan || !selected) return;
 // Never overlap dry-run with another busy cleanup/uninstall.
    if (busyRef.current) return;
    busyRef.current = true;
    const items = chosenItems(scan.items, selectedPaths);
    const seq = ++dryRunSeqRef.current;
    // A failed or cancelled recheck must not resurrect the previous plan.
    // The reducer preserves completed reports and their recovery evidence.
    retirePreview?.();
    setDryRunning(true);
    try {
      const r = await api.dryRun(selected, items, {
        ...(scan.scope_revision !== undefined && { scope_revision: scan.scope_revision }),
        ...(uninstallReviewReceipt !== undefined && { uninstall_review: uninstallReviewReceipt }),
        cleanup_source: source,
      });
      if (seq !== dryRunSeqRef.current || currentIntent.current?.inventoryIdentity !== intent.inventoryIdentity) return;
      startReportReview(r, selected, source === "force", uninstallReviewReceipt);
      reportPreviewFailure(null);
      setPreviewIntent(intent);
      setReport(r);
      setAiReportNote(null);
    } catch (e) {
      if (seq !== dryRunSeqRef.current) return;
      invalidateReview(e);
      reportPreviewFailure(diagnostic(e, "cleanup"));
    } finally {
      if (seq === dryRunSeqRef.current) setDryRunning(false);
      busyRef.current = false;
    }
  }, [
    scan,
    selected,
    selectedPaths,
    uninstallReviewReceipt,
    source,
    intent,
    reportPreviewFailure,
    retirePreview,
    setReport,
    setAiReportNote,
    busyRef,
    invalidateReview,
  ]);

  const execReal = useCallback(async (items: CleanupItem[], current: () => boolean, vendorReview?: string) => {
    if (!scan || !selected || !items.length || !current()) {
      busyRef.current = false;
      return;
    }
    setCleaning(true);
    let afterCleanup: { app: InstalledApp; report: FullCleanupReport } | null = null;
    try {
      const {report: r, id, isLatest} = await runControlledCleanup(selected, items, {
        dry_run: false,
        ...(scan.scope_revision !== undefined && { scope_revision: scan.scope_revision }),
        ...(uninstallReviewReceipt !== undefined && { uninstall_review: uninstallReviewReceipt }),
 // Residual cleanup after official uninstall never re-runs official uninstaller.
 // Normal analysis runs official uninstall unless advanced direct cleanup is selected.
        skip_official_uninstall: !runOfficial,
        ...(vendorReview && { vendor_review: vendorReview }),
        backup_enabled: backupEnabledRef.current,
        // the user can decline a restore point; the backend still
        // owns the decision when this is absent.
        restore_point: loadRestorePointPref(),
        cleanup_source: source,
      }, undefined, current);
      startReportReview(r, selected, source === "force", r.uninstall_review ?? uninstallReviewReceipt);
      setReport(r);
      if (runOfficial && (r.uninstall_status === "observing" || r.uninstall_message.startsWith("vendor:"))) {
        // Publish the initial result before the very first inspection, which
        // can already be terminal. Never reuse the pre-uninstall selection.
        setSelectedPaths?.(new Set());
        setScan?.(null);
        setAiReportNote(null);
        toast.info(backendText(r.uninstall_message));
        if(watching(r.uninstall_message,r.uninstall_status)) observeVendor(selected, id, late => {
          const completed = uninstallReviewFromResult(selected, {
            ok: late.ok, message: late.message, reboot: late.reboot_initiated, receipt: late.uninstall_review,
          });
          const updated = observedReport(r, late, completed?.receipt);
          retainObservedReview(r, updated);
          startReportReview(updated, selected, false, completed?.receipt);
          setReport(updated, r);
          if (completed && isLatest?.() !== false) setUninstallReview(completed);
          void refreshApps();
        }, () => {
          const unknown: FullCleanupReport = {...r, uninstall_status:"unknown", uninstall_message:"vendor:wait",
            uninstall_ok:false, uninstall_review:undefined};
          startReportReview(unknown, selected);
          setReport(unknown, r);
        });
        void refreshApps();
        return;
      }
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
        const {uninstall_message, errors, reboot_gate_persisted, review_record_failed} = r;
        const msg = publishDiagnostic(setError, () => {
          const labels = t();
          return [cleanupAbortText({uninstall_message, errors}, labels),
            reboot_gate_persisted === false && labels.rebootGateNotPersisted,
            review_record_failed && labels.pendingReviewSaveFailed].filter(Boolean).join(" ");
        });
        // A 1641/pending report is not a failure: the uninstaller succeeded and
        // deletion was postponed until the restart. Do not style it as one.
        if (r.reboot_pending) toast.info(msg);
        else toast.error(msg);
        setAiReportNote(null);
        void refreshApps();
        return;
      }
      setAiReportNote(null);
      setSelectedPaths?.(new Set());
      setScan?.(null);
      if (r.failed > 0) {
        toast.error(t().batchDetail(r.deleted, r.failed));
      } else if (!cleanupAccomplishedSomething(r)) {
        // `failed === 0` here used to mean "success". A selection the keep
        // rules refused every row of also has `failed === 0`, and it was
        // reported as a green "成功 0 · 失败 0".
        toast.error(cleanupNothingText(r, t()));
      } else {
        toast.success(cleanupOutcomeText(r, t()));
      }
      if (!review && uninstallReviewReceipt !== undefined) {
        updateUninstallRescan({ app: selected, receipt: uninstallReviewReceipt, rescan: { phase: "not_started" } });
      }
      if (r.uninstall_ok && selected) {
        afterCleanup = { app: selected, report: r };
      }
      void refreshApps();
    } catch (e) {
      if (e instanceof BeforeDispatch) { toast.info(t().cleanupSelectionChanged); return; }
      invalidateReview(e);
      toast.error(publishDiagnostic(setError, diagnostic(e, "cleanup")));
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
    refreshApps,
    runOfficial,
    source,
    uninstallReviewReceipt,
    setSelectedPaths,
    setScan,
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
  }, [intent, aiEnabled, aiRecipient, aiRevision, setAiRisk, checkAiTarget]);

  const runAiRisk = useCallback(async () => {
    if (!aiEnabled || !aiRecipient || !selected || !scan || riskRequest.current || busyRef.current || currentIntent.current !== intent) return;
    const picked = chosenItems(scan.items, selectedPaths);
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
      }, selected, aiRecipient, selected.source === "Monitor" ? {
        scopeRevision: scan.scope_revision,
        selection: picked.map(item => [item.kind,item.path]),
      } : undefined);
      if (riskRequest.current !== id || (checkAiTarget && !await checkAiTarget(selected)) || riskRequest.current !== id) return;
      setAiRisk(brief || null);
      if (!brief) toast.info(t().aiRiskBriefFailed);
    } catch {
      if (riskRequest.current === id) {
        setAiRisk(null);
        toast.info(t().aiRiskBriefFailed);
      }
    } finally {
      if (riskRequest.current === id) {
        riskRequest.current = null;
        setRiskBusy(false);
      }
    }
  }, [aiEnabled, aiRecipient, selected, scan, selectedPaths, intent, busyRef, residualFromUninstall, setAiRisk, checkAiTarget]);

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
    const picked = chosenItems(scan.items, selectedPaths);
    const n = picked.length;
    if (n === 0) {
    // Return to selection when no cleanup targets remain.
      toast.info(L.selectRowHint);
      busyRef.current = false;
      return;
    }
    const direct = source === "force";
    const risk = riskTierLabel(maxRiskOf(picked), L);
    const size = summarizeScanTotal(picked);
    const estimate = size.knownKb ? (size.unknown || picked.some(item => item.size_capped) ? "≥ " : "") + formatSize(size.knownKb) : "";
    const name = prettyAppName(selected.name, selected.source);
    let message = [
      name,
      direct && L.forceCleanHint,
      [direct ? L.confirmForceRiskPrefix(risk) : L.riskTierPrefix(risk), estimate].filter(Boolean).join(" · "),
      L.cleanupConfirmOptionalBackup(n, runOfficial),
    ].filter(Boolean).join("\n");
    // Keep all risk warnings visible even with a collapsed target list.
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
    const targets = () => {
      const labels=t();
      return picked.map(item => cleanupKindLabel(item, labels) + " · " + item.path);
    };
    const highRiskCount = picked.filter(isKeepItem).length;
    const { ok, checked } = await requestConfirmEx({
      title: direct ? L.forceClean : L.cleanup,
      targets:targets(),
      targetContext: [name, selected.version, sourceLabel(selected.source,L), selected.install_location,
        selected.registry_key].filter(Boolean).join(" · "),
      retained: scan.items.filter(item => !canSelectCleanup(item))
        .map(item => leftoverReasonLine(item,L) + " · " + item.path),
      message,
      confirmLabel: runOfficial ? L.uninstallAndCleanup : L.confirmCleanupCount(n),
      holdMs: highRiskCount || direct ? undefined : 0,
      holdLabel: highRiskCount ? L.holdToConfirmCleanupCount(highRiskCount) : undefined,
      danger: true,
      checkbox: { label: L.confirmBackupBeforeCleanup, defaultChecked: false, status: L.cleanupBackupStatus },
    });
    if (!stillCurrent()) {
      toast.info(t().cleanupSelectionChanged);
      return;
    }
    if (!ok) {
      busyRef.current = false;
      return;
    }
    const vendorReview = runOfficial && selected ? await confirmVendor(selected, checked, undefined, stillCurrent, targets) : undefined;
    if (!stillCurrent() || (runOfficial && !vendorReview)) return;
    backupEnabledRef.current = checked;
    transferred = true;
    await execReal(picked, stillCurrent, vendorReview);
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
    source,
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
    setBatchCurrent("");
    try {
      const approved = await confirmAttempt(targets, intent, original, canProcessBatchApp, valid, exclusions => {
        // Preflight can be the last event: no queue, cancellation or a new
        // confirmation. Record only the actual checks, never a user draft.
        if (!original) return;
        setSessions(all => all.map(session => session.id === original.id
          ? {...session, rows:applyExclusions(session.rows, exclusions)} : session));
      });
      if (!approved || !valid()) return;
      dispatched = true;
      preflight.current = null;
      setChecking(false);
      const {queue, stamps, handoffs, receipts, account, backup, stop, excluded} = approved;
      const attempt = ++sequence.current;
      const id = original?.id ?? attempt;
      currentId.current = id;
      const ids = new Map<string,number>();
      const control: BatchControl = {id: Symbol(), current: false, dispatch: (app, operation) => {
        ids.set(installIdentity(app), operation);
      }};
      const save = (results: BatchItemResult[]) => {
        if (activeBatch.current !== control) return;
        setSessions(all => {
          const latest = all.find(x => x.id === id)?.rows ?? ledger;
          const rows = mergeAttempt(applyExclusions(latest,excluded,attempt,intent), queue, results, attempt).map(row => {
            const operationId = row.app && ids.get(installIdentity(row.app));
            const stamp = row.app && stamps.get(installIdentity(row.app));
            const next = stamp ? { ...row, stamp } : row;
            if (row.report?.uninstall_message===unavailable) return {...next,operationId:undefined};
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
            const stamp = handoffs.get(installIdentity(app));
            if (!options.skip_official_uninstall && !stamp) throw new BeforeDispatch("batch:item_changed");
            return runControlledCleanup(app, items, stamp ? {...options, batch_stamp:stamp} : options, control)
              .then(({report}) => report);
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
        toast.error(publishDiagnostic(setError, diagnostic(error, "cleanup")));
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
        if (!accepted && activeWrite.current === write) toast.info(t().cleanupCancelTooLate);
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
      ids: sessions.map(x => x.id), current: currentBatch?.id, visibility,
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
          if (next === row) toast.info(t().batchPending);
          else {
            terminal = true;
            vendorTerminal(row.operationId);
            update(row, next);
          }
        } catch (err) {
          if (current()) {
            if ((err instanceof Error ? err.message : err)==="batch:expired") {
              releaseObservation(row.operationId);
            }
            toast.error(formatError(err, "cleanup"));
          }
        } finally {
          if (!terminal) observations.current.delete(row);
        }
      },
      single: async (row, launch) => {
        if (!row.app || row.readOnly || !["not_run","review"].includes(row.status) || busyRef.current || starting.current) return;
        starting.current = true;
        try {
          const idle=captureConfirmIdle();
          const fresh = await api.prepareBatch([{app: row.app}]);
          if (!idle()) return;
          if (fresh.account !== currentBatch?.account || fresh.states[0] !== "ready" || !row.stamp || row.stamp !== fresh.stamps[0] || !canProcessBatchApp(row.app)) {
            toast.info(t().reviewIdentity);
            return;
          }
          let operationId: number | undefined;
          const result = await launch(row.app, id => { operationId = id; }, row.stamp);
          if (!result) return;
          const reboot = result.reboot_initiated || uninstallNeedsRestart(result.message);
          const unknown = result.message.startsWith("vendor:");
          update(row, { ...row, attempt: ++sequence.current, dispatched: true,
            operationId: result.message===unavailable?undefined:operationId,
            previous: lastExecution(row), report: undefined,
            status: reboot ? "reboot" : unknown ? "unknown" : result.ok ? "ok" : "failed",
            ...vendorDetail(result.message), officialDone: result.ok, uninstallReview: reboot ? undefined : result.uninstall_review,
            readOnly: unknown, reviewRecordFailed: result.review_record_failed || row.reviewRecordFailed,
            gateSaveFailed: result.reboot_gate_persisted === false || row.gateSaveFailed });
          setMulti(old => {const next=new Set(old); next.delete(row.key); return next;});
        } catch (err) { toast.error(formatError(err, "cleanup")); }
        finally { starting.current = false; setShowBatchSummary(true); }
      },
    };
  }, [sessions, currentBatch, busyRef, startBatch, canProcessBatchApp, releaseObservation, setMulti, visibility]);

  return {
    dryRunning,
    cleaning,
    canCancelCleanup: cleanupId !== undefined && cancelRequestedId !== cleanupId,
    previewStale: previewIntent !== null && previewIntent !== intent,
    batching: batching || checking,
    batchStarting: starting,
    batchIndex,
    batchTotal,
    batchCurrent: checking ? L.batchChecking : batchCurrent,
    batchResults,
    showBatchSummary,
    setShowBatchSummary,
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
