import { installIdentity } from "../lib/batchSelection";
import { vendorOptions } from "../lib/vendorReview";
import { exportFirst } from "../lib/saveCopy";
import { cleanupItemKey } from "../lib/cleanupPlan";
import { useCallback, useEffect, useLayoutEffect, useRef } from "react";
import { api } from "../lib/api";
import type { CleanupReport, FullCleanupReport, InstalledApp, OfficialUninstallResult, ScanResult } from "../types";
import { t } from "../i18n";
import { diagnostic, publishDiagnostic } from "./useDiagnostic";
import { vendorChanged } from "../lib/pendingSources";
import { notifyUninstall, observeVendor } from "../lib/uninstallFeedback";
import { uninstallNeedsRestart } from "../lib/backendText";
import { captureConfirmIdle, getConfirmChecked, requestConfirm, requestConfirmEx } from "../lib/confirm";
import { toast } from "../lib/toast";
import { defaultSelectable } from "../lib/decision";
import { appKey, scanMatchesApp } from "../lib/appKey";
import { loadRescanAfterUninstall, saveRescanAfterUninstall } from "../lib/rescanPref";
import { recordReviewRound, type ReviewSession } from "../lib/rescanRounds";
import type { ConvergenceRound } from "../lib/residueConvergence";
import type { IgnoreSuggestion } from "../types";
import type { UninstallStage } from "../components/UninstallStageBar";
import { useAssociationScan, scanCancelled } from "./useAssociationScan";
import { rescanFailure, uninstallReviewFromResult, type UninstallReview } from "../lib/uninstallReview";

export type AnalyzeOptions = {
  force?: boolean;
  fromUninstall?: boolean;
  uninstallReview?: number;
  afterCleanup?: boolean;
  keepReport?: boolean;
  reviewSession?: ReviewSession;
};

/** Grouped setters for the analyze/uninstall flow (fewer flat parameters). */
export type AnalyzeFlowSetters = {
  setSelected: (a: InstalledApp | null) => void;
  setScanning: (v: boolean) => void;
  setScan: (r: ScanResult | null, target?: InstalledApp, reviewReceipt?: number) => void;
  setReport: (r: CleanupReport | FullCleanupReport | null) => void;
  setAiNotes: (m: Record<string, string>) => void;
  setAiRisk: (v: string | null) => void;
  setIgnoreSuggestions: (s: IgnoreSuggestion[]) => void;
  setSelectedPaths: (s: Set<string>) => void;
  setError: (e: string | null) => void;
  claimVendor?: (app: InstalledApp) => () => boolean;
  setUninstallReview: (v: UninstallReview) => void;
  updateUninstallRescan: (v: UninstallReview) => void;
  setUninstallingKey: (k: string | null) => void;
  setUninstallStage: (s: UninstallStage) => void;
  setEvidence: (v: string | null) => void;
};

/** A completed analysis may lose rows while its suggestions are in flight.
 * Publish only for the settled, visible result, including after a rules edit. */
export function useVisibleSuggestions(
  scan: ScanResult | null, publisher: string | undefined, setSuggestions: (items: IgnoreSuggestion[]) => void,
) {
  useLayoutEffect(() => {
    setSuggestions([]);
    if (!scan || !publisher) return;
    const paths = scan.items.filter(item => item.shared).map(item => item.path);
    if (!paths.length) return;
    let current = true;
    void api.suggestIgnoreRules(publisher, paths).then(items => {
      if (current) setSuggestions(items ?? []);
    }, () => {
      // Optional advice is unavailable. Never restore a previous suggestion.
      if (current) setSuggestions([]);
    });
    return () => { current = false; };
  }, [scan, publisher, setSuggestions]);
}

/** Deep-analyze + official uninstall flow used by list rows and detail drawer. */
export function useAnalyzeFlow({
  apps,
  goNav,
  flow,
  refreshApps,
  busyRef,
}: {
  goNav: (n: "software") => void;
  apps?: InstalledApp[];
  flow: AnalyzeFlowSetters;
  refreshApps: () => Promise<void>;
  busyRef: { current: boolean };
}) {
  const {
    setSelected,
    setScanning,
    setScan,
    setReport,
    setAiNotes,
    setAiRisk,
    setIgnoreSuggestions,
    setSelectedPaths,
    setError,
    claimVendor,
    setUninstallReview,
    updateUninstallRescan,
    setUninstallingKey,
    setUninstallStage,
    setEvidence,
  } = flow;
  const analyzeSeqRef = useRef(0);
  const inventory = useRef(apps);
  useEffect(() => { inventory.current = apps; }, [apps]);
  const { run: runScan, runReadOnly, cancel: cancelScan, progress: scanProgress } = useAssociationScan();
  useEffect(() => () => { analyzeSeqRef.current++; }, []);
  // Only the holder of the foreground slot calls this. Official uninstall
  // keeps its slot through the nested scan and the installed-app refresh.
  const scanApp = useCallback(
    async (
      app: InstalledApp,
      opts?: AnalyzeOptions,
    ) => {
      const seq = ++analyzeSeqRef.current;
      goNav("software");
      const receipt = opts?.uninstallReview;
      const afterUninstall = receipt !== undefined;
      if (afterUninstall) updateUninstallRescan({ app, receipt, rescan: { phase: "scanning" } });
      const keepReport = Boolean(opts?.afterCleanup || opts?.keepReport);
      setSelected(app);
      setScanning(true);
      setScan(null);
      setSelectedPaths(new Set());
      setError(null);
      if (!keepReport) setReport(null);
      setAiNotes({});
      setAiRisk(null);
      setIgnoreSuggestions([]);
 // A new app's scan must not inherit the previous app's evidence bar.
      setEvidence(null);
      const t0 = performance.now();
      let reviewRound: ConvergenceRound = { items: [], complete: false };
      try {
        const r = await runScan(app, receipt);
        if (seq !== analyzeSeqRef.current) return false;
        // Preserve the reviewed action as well as the original installation.
        // A post-uninstall receipt still owns its separate residual-only flow.
        const force = (opts?.force || opts?.reviewSession?.forceOnly) && !afterUninstall;
        const bound = opts?.reviewSession?.target ?? (force ? app : undefined);
        const expected = bound && installIdentity(bound);
        const current = inventory.current?.find(row => appKey(row) === appKey(app));
        if (expected && (installIdentity(app) !== expected || (current && installIdentity(current) !== expected))) {
          if (afterUninstall) updateUninstallRescan({ app, receipt, rescan: {phase:"incomplete"} });
          publishDiagnostic(setError, () => t().batchItemChanged);
          return false;
        }
        if (force && (!scanMatchesApp(r, app) || (inventory.current && !current))) {
          publishDiagnostic(setError, () => t().batchItemChanged);
          return false;
        }
        setScan(force ? { ...r, forceOnly: true } : r, app, receipt);
        reviewRound = {
          items: r.items,
          omitted: r.degraded?.length ?? 0,
          complete: scanMatchesApp(r, app) && (r.degraded ?? []).length === 0,
        };
        if (afterUninstall) {
          updateUninstallRescan({ app, receipt, rescan: reviewRound.complete
            ? { phase: "complete", count: r.items.length } : { phase: "incomplete" } });
        }
        setSelectedPaths(keepReport || force || opts?.fromUninstall ? new Set() : new Set(r.items.filter(defaultSelectable).map(cleanupItemKey)));
        setError(null);
        if (force && !r.items.length) toast.info(t().toastForceCleanEmpty);
        else toast.success(
          t().toastAnalyzeDone(((performance.now() - t0) / 1000).toFixed(1), r.items.length),
          { channel: "analyze-flow", ttl: 3000 },
        );
        return true;
      } catch (e) {
        if (seq !== analyzeSeqRef.current) return false;
        const cancelled = scanCancelled(e);
        if (afterUninstall) updateUninstallRescan({ app, receipt, rescan: rescanFailure(e) });
        if (cancelled) {
          setSelectedPaths(new Set());
          setError(null);
          toast.info(t().scanCancelledIncomplete, { channel: "analyze-flow" });
          return false;
        }
        toast.error(publishDiagnostic(setError, diagnostic(e, "analyze")), { channel: "analyze-flow" });
        return false;
      } finally {
        if (opts?.reviewSession) recordReviewRound(opts.reviewSession, reviewRound);
        if (seq === analyzeSeqRef.current) setScanning(false);
      }
    },
    [
      goNav,
      setSelected,
      setScanning,
      setScan,
      setReport,
      setAiNotes,
      setAiRisk,
      setIgnoreSuggestions,
      setSelectedPaths,
      setEvidence,
      setError,
      updateUninstallRescan,
      runScan,
    ],
  );

  const analyze = useCallback(async (app: InstalledApp, opts?: AnalyzeOptions) => {
    if (busyRef.current) {
      toast.info(t().taskBusy, { channel: "analyze-flow" });
      return false;
    }
    busyRef.current = true;
    try {
      return await scanApp(app, opts);
    } finally {
      busyRef.current = false;
    }
  }, [busyRef, scanApp]);

  const rememberUninstall = useCallback((app: InstalledApp, result: OfficialUninstallResult) => {
    if (!result.had_command) return;
    const review = uninstallReviewFromResult(app, {
      ok: result.ok, message: result.message, reboot: result.reboot_initiated, receipt: result.uninstall_review,
    });
    if (!review) return;
    setReport(null);
    setScan(null);
    setSelectedPaths(new Set());
    setUninstallReview(review);
  }, [setReport, setScan, setSelectedPaths, setUninstallReview]);

  const runVendor = useCallback(
    async (app: InstalledApp, deep: boolean, onDispatch?: (id: number) => void, originalStamp?: string, onApproved?: () => void, current: () => boolean = () => true) => {
      if (busyRef.current) return;
      busyRef.current = true;
      setUninstallingKey(appKey(app));
      let dispatched = false;
      let outcome: OfficialUninstallResult | undefined;
      try {
        const inspect = (stamp?: string) => runReadOnly(id => api.reviewBeforeUninstall(app, id, stamp), value => value.locations.length);
        let idle=captureConfirmIdle();
        let review = await inspect(originalStamp);
        const stamp = originalStamp ?? review.stamp;
        let checked = loadRescanAfterUninstall();
        for (;;) {
          if (!current() || !idle()) return;
          const strings = t();
          if (!review.id || (stamp && review.stamp !== stamp)) throw new Error("personal:identity");
          let exporting = false;
          const options = vendorOptions(app, review, false, undefined, () => { if (deep) checked=getConfirmChecked(); exporting = true; });
          const choice = deep ? await requestConfirmEx({
            ...options, checkbox: { label: strings.uninstallRescanAfter, defaultChecked: checked },
          }) : { ok: await requestConfirm(options), checked };
          if (!current()) return;
          if (exporting) {
            if (!await exportFirst(app, {vendorReview:review.id}, current) || !current()) return;
            if (!stamp) throw new Error("personal:identity");
            idle=captureConfirmIdle();
            review = await inspect(stamp);
            continue;
          }
          if (!choice.ok) return;
          checked = choice.checked;
          break;
        }
        onApproved?.();
        if (deep) saveRescanAfterUninstall(checked);
        setSelected(app);
        setScan(null);
        setSelectedPaths(new Set());
        setUninstallStage("official");
        // Only reserve after confirmation. A batch row needs its own ID even
        // when it has never run or the previous attempt paused for review.
        const operationId = onDispatch ? await api.beginCleanupOperation() : undefined;
        if (operationId !== undefined) onDispatch?.(operationId);
        dispatched = true;
        const r = operationId === undefined
          ? await api.officialUninstall(app, review.id)
          : await api.officialUninstall(app, review.id, operationId);
        // A reservation rejected by native code never took over the
        // earlier vendor process or its eventual review receipt.
        const isLatest = r.had_command && (r.ok || r.message.startsWith("vendor:") ||
          r.reboot_initiated || uninstallNeedsRestart(r.message)) ? claimVendor?.(app) : undefined;
        outcome = r;
        vendorChanged();
        setUninstallStage("idle");
        notifyUninstall(r);
        rememberUninstall(app, r);
        observeVendor(app, r.operation_id, late => {
          const completed = uninstallReviewFromResult(app, {
            ok: late.ok, message: late.message, reboot: late.reboot_initiated, receipt: late.uninstall_review,
          });
          if (completed && isLatest?.() !== false) setUninstallReview(completed);
          void refreshApps();
        });
        const rebootPending = Boolean(r.reboot_initiated || uninstallNeedsRestart(r.message));
        if (r.had_command && r.ok && checked && !rebootPending && r.uninstall_review !== undefined) {
          await scanApp(app, { uninstallReview: r.uninstall_review });
        }
        await refreshApps();
        return r;
      } catch (e) {
        if (!dispatched && !current()) return;
        if (!scanCancelled(e)) {
          toast.error(publishDiagnostic(setError, diagnostic(e, "cleanup")), { channel: "analyze-flow" });
        }
        if (dispatched) return outcome ?? {ok:false,had_command:true,message:"vendor:wait"};
      } finally {
        setUninstallStage("idle");
        busyRef.current = false;
        setUninstallingKey(null);
      }
    },
    [scanApp, refreshApps, setSelected, setScan, setSelectedPaths, rememberUninstall, claimVendor, setUninstallReview,
      runReadOnly, setUninstallingKey, setUninstallStage, setError, busyRef],
  );
  const startUninstall = useCallback((app: InstalledApp, onDispatch?: (id: number) => void, originalStamp?: string, onApproved?: () => void, current?: () => boolean) =>
    runVendor(app, true, onDispatch, originalStamp, onApproved, current), [runVendor]);
  const openDeepFromDrawer = useCallback((app: InstalledApp) => { void startUninstall(app); }, [startUninstall]);
  const openOfficialOnly = useCallback((app: InstalledApp) => runVendor(app, false), [runVendor]);

  const openAnalyzeFromDrawer = useCallback(
    (app: InstalledApp) => {
      void analyze(app);
    },
    [analyze],
  );

  const selectApp = useCallback(
    (app: InstalledApp) => {
      if (busyRef.current) {
        toast.info(t().taskBusy, { channel: "analyze-flow" });
        return;
      }
      setSelected(app);
      // A previous app's scan (and its selected paths) must not stay on screen
      // or be submitted for the newly selected app.
      setScan(null);
      setSelectedPaths(new Set());
    },
    [busyRef, setSelected, setScan, setSelectedPaths],
  );

  return {
    analyze,
    cancelScan,
    scanProgress,
    startUninstall,
    openDeepFromDrawer,
    openOfficialOnly,
    openAnalyzeFromDrawer,
    selectApp,
  };
}
