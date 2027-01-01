import { rememberPreference } from "./lib/optionalPreferences";
import { SearchBox } from "./components/ui/SearchBox";
import { api, type DiskUsage, type IgnoreLists } from "./lib/api";
import { useBackupSessionRequest } from "./lib/backupSessionNavigation";
import type { CleanupReport, FullCleanupReport, InstalledApp, InstalledAppsSnapshot, InventoryAnchor, LeftoverRequest } from "./types";
import { loadLang, currentLang, t } from "./i18n";
import { diagnostic, useDiagnostic } from "./hooks/useDiagnostic";
import { applyTheme, type NavId } from "./lib/theme";
import { OnboardingCard } from "./components/OnboardingCard";
import { useOnboarding } from "./hooks/useOnboarding";
import { navSubtitle, navTitle } from "./lib/appNav";
import { ToolGlyph } from "./components/ToolIcons";
import { Shell } from "./components/Shell";
import { BatchSummaryPanel } from "./components/BatchPanels";
import { BatchProgress } from "./components/BatchProgress";
import { TaskHome } from "./components/TaskHome";
import { PendingTasks } from "./components/PendingTasks";
import { ConfirmHost } from "./components/ui/ConfirmHost";
import { CloseChoiceHost } from "./components/ui/CloseChoiceHost";
import { ToastHost } from "./components/ui/ToastHost";
import { AppDetailPanel } from "./components/AppDetailPanel";
import type { FolderInspection } from "./components/DirectoryWorkspace";
import type { MorePageHandle, ToolboxRequest } from "./components/MorePage";
import type { LinkedBucketId } from "./lib/linkedItems";
import { useRetainedPaths } from "./hooks/useRetainedPaths";
import { visibleReport } from "./lib/reportVisibility";
import { filterInventory, ignoredPath, isAppIgnored, needsNativePath } from "./lib/ignoreApps";
import { appKey, scanMatchesApp } from "./lib/appKey";
import { blocksReadNavigation } from "./lib/nativeActivity";
import { getConfirm, requestConfirm } from "./lib/confirm";
import { useSizeEstimate } from "./hooks/useSizeEstimate";
import { useAppFilter } from "./hooks/useAppFilter";
import { usePendingAnalyze, useDragDropAnalyze } from "./hooks/useAppNavAssist";
import { useCleanupHandlers } from "./hooks/useCleanupHandlers";
import { useAnalyzeFlow, useVisibleSuggestions, type AnalyzeOptions } from "./hooks/useAnalyzeFlow";
import { ORPHAN_SCAN_STAGES, ScanProgressBar } from "./components/ScanProgressBar";
import { useAppBoot, useUpdateActions } from "./hooks/useAppBoot";
import { useAiPanelState } from "./hooks/useAiPanelState";
import { useSystemThemeFollow } from "./hooks/useSystemThemeFollow";
import { useShellState } from "./hooks/useShellState";
import { useListFilterChrome } from "./hooks/useListFilterChrome";
import { useResidualState } from "./hooks/useResidualState";
import { useScanUiState } from "./hooks/useScanUiState";
import { useAppCoreState } from "./hooks/useAppCoreState";
import { useMoreRestore } from "./hooks/useMoreRestore";
import { useAppChrome, useCheckupStats } from "./hooks/useAppChrome";
import { narrativeTarget, type NarrativeTarget } from "./lib/modelTarget";
import { useAiScanNarrative } from "./hooks/useAiScanNarrative";
import { ErrorBanner, PathCheckError } from "./components/StatusBanners";
import { ShellStatus, ShellFooter } from "./components/ShellChrome";
import { exportHtmlReport } from "./lib/exportHtmlReport";
import { loadRescanAfterUninstall } from "./lib/rescanPref";
import { reviewSessionFor, startReportReview } from "./lib/rescanRounds";
import { type CloseMode } from "./lib/closeMode";
import {
  useCallback,
  useDeferredValue,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  Suspense,
  lazy,
} from "react";
import { prettyAppName } from "./lib/format";
import { useSoftwareController } from "./hooks/useSoftwareController";

/** code-split heavy nav pages. */
const SoftwarePage = lazy(() =>
  import("./components/SoftwarePage").then((m) => ({ default: m.SoftwarePage })),
);
const ManageListPage = lazy(() =>
  import("./components/ManageListPage").then((m) => ({ default: m.ManageListPage })),
);
const MorePage = lazy(() => import("./components/MorePage").then((m) => ({ default: m.MorePage })));
const WindowInspector = lazy(() => import("./components/WindowInspector").then(m => ({ default: m.WindowInspector })));
const InventoryWorkspace = lazy(() => import("./components/InventoryWorkspace").then(m => ({ default: m.InventoryWorkspace })));
const DirectoryWorkspace = lazy(() =>
  import("./components/DirectoryWorkspace").then((module) => ({ default: module.DirectoryWorkspace })),
);
const OrphanPage = lazy(() =>
  import("./components/OrphanPage").then((m) => ({ default: m.OrphanPage })),
);

declare const __APP_VERSION__: string;

const emptyInventory: InstalledApp[] = [];
const blocksBatchControls = (page: NavId) => page !== "home" && page !== "software";

export default function App() {
  const requestedBackup = useBackupSessionRequest();
  const core = useAppCoreState();
  const {
    apps,
    loading,
    error,
    selected: rawSelected,
    multi,
    scan: rawScan,
    scanning,
    report: rawReport,
    lastReport: rawLastReport,
    useOfficial,
    admin,
    disk,
    uninstallingKey,
    ignorePub,
    ignoreName,
    ignorePaths,
 // reducer setters are individually stable; alias them so memo deps stay constant.
    setSelected: coreSetSelected,
    setMulti: coreSetMulti,
    setIgnoreLists: coreSetIgnoreLists,
    setUseOfficial: coreSetUseOfficial,
    setError: coreSetError,
    setReport: rawSetReport,
    toggleMulti: coreToggleMulti,
    closePreviewCore: coreClosePreview,
  } = core;
  const [drive, setDrive] = useState<DiskUsage | null>(null);
  const [focusTools, setFocusTools] = useState(0);
  const [filterRequested, setFilterRequested] = useState(false);
  const [batchRequested, setBatchRequested] = useState(false);
  const [showInspector, setShowInspector] = useState(false);
  const [showInventory, setShowInventory] = useState(false);
  const [anchor, setAnchor] = useState<InventoryAnchor>();
  const [trip, setTrip] = useState<{ request: LeftoverRequest; from: NavId; anchor?: InventoryAnchor; review?: string; dialog?: boolean; restoreOpener?: () => void }>();
  const [reviewReturn, setReviewReturn] = useState<{ reference: string; from: NavId; dialog: boolean; restoreOpener?: () => void }>();
  const [rawOrphanReport, setOrphanReport] = useState<FullCleanupReport | null>(null);
  const coreSetReport = useCallback((value: CleanupReport | FullCleanupReport | null, expected?: FullCleanupReport) => {
    if (value && "deleted" in value && !value.dry_run && !reviewSessionFor(value)) startReportReview(value);
    rawSetReport(value, expected);
  }, [rawSetReport]);

  const { q, setQ, sortCol, setSortCol, sortDesc, setSortDesc, category, setCategoryState } =
    useListFilterChrome();
  const {
    open: onboardingOpen,
    dismiss: dismissOnboarding,
    reopen: reopenOnboarding,
  } = useOnboarding();
  const [firstUninstallGuide, setFirstUninstallGuide] = useState(false);
  const shell = useShellState();
  const {
    theme,
    setTheme,
    nav,
    langVer,
    setLangVer,
    closeMode,
    updateInfo,
    setUpdateInfo,
    checkupOpen,
    checkupOrphanCount,
    checkupOrphanCompleteness,
    uninstallStage,
    setUninstallStage,
    showDetail,
    setCheckupOpen: shellSetCheckupOpen,
    actions: shellActions,
  } = shell;
  useLayoutEffect(() => {
    if (trip && nav !== "orphans") setTrip(undefined);
    if (!showInventory && anchor) setAnchor(undefined);
  }, [nav, trip, showInventory, anchor]);
  useEffect(() => {
    if (trip?.request.id) return () => { void api.closeLeftoverLocator(trip.request.id).catch(() => {}); };
  }, [trip]);
  const ignoreRules = useMemo(() => ({publishers: ignorePub, names: ignoreName, paths: ignorePaths}),
    [ignorePub, ignoreName, ignorePaths]);
  const restore = useMoreRestore(core.setError, ignoreRules);
  const [ruleStatus, setRuleStatus] = useState<"loading" | "ready" | "failed" | "retry">("loading");
  const historyRulesReady = ruleStatus === "ready";
  const savedRules = useRef(false);
  const refreshRecoveredInventory = useRef(false);
  // A successfully read or written snapshot supersedes the startup read.
  // Only recovery needs an extra inventory read when the rules are empty.
  const publishRules = useCallback((lists: IgnoreLists, initial = false) => {
    if (initial && savedRules.current) return;
    if (!initial && !savedRules.current) refreshRecoveredInventory.current = true;
    savedRules.current = true;
    if (!initial) {
      setAnchor(undefined);
      setReviewReturn(undefined);
      setTrip(current => current && { from: current.from, dialog: current.dialog, request: { source: current.request.source, id: "" } });
    }
    coreSetIgnoreLists(lists);
    setRuleStatus("ready");
  }, [coreSetIgnoreLists, setRuleStatus, setTrip, setAnchor, setReviewReturn]);
  useEffect(() => {
    if (ruleStatus !== "retry") return;
    let live = true;
    void api.loadIgnore().then(lists => {
      if (live && !savedRules.current) publishRules(lists);
    }).catch(() => {
      if (live && !savedRules.current) setRuleStatus("failed");
    });
    return () => { live = false; };
  }, [ruleStatus,publishRules]);
  const historyNames = historyRulesReady ? ignoreName : null;
  const [inventoryError, setInventoryError] = useDiagnostic();
  const setPageError = useCallback((message:string|null) => {
    if (message === null && !error) setInventoryError(null);
    coreSetError(message);
  }, [coreSetError,error,setInventoryError]);
  const setCloseMode = useCallback(
    (m: CloseMode) => {
      shellActions.persistCloseMode(m);
    },
    [shellActions],
  );

  // The safety card lives outside a single page: reopening it from More must
  // show it there rather than only setting hidden state. Scroll it into view on
  // every reopen (even when it was already open) so the click has feedback.
  const [safetyReopenTick, setSafetyReopenTick] = useState(0);
  const reopenSafety = useCallback(() => {
    reopenOnboarding();
    setSafetyReopenTick((n) => n + 1);
  }, [reopenOnboarding]);
  const safetyRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (onboardingOpen) {
      const reducedMotion = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
      safetyRef.current?.scrollIntoView?.({ block: "start", behavior: reducedMotion ? "auto" : "smooth" });
    }
  }, [onboardingOpen, safetyReopenTick]);

 // stable action bags for the software controller — the whole `core`/`shell` objects
 // change identity on every unrelated state update and would defeat SoftwarePage's memo.
  const coreActions = useMemo(
    () => ({
      setSelected: coreSetSelected,
      setMulti: coreSetMulti,
      setIgnoreLists: publishRules,
      setUseOfficial: coreSetUseOfficial,
      setError: setPageError,
      setReport: coreSetReport,
    }),
    [
      coreSetSelected,
      coreSetMulti,
      publishRules,
      coreSetUseOfficial,
      setPageError,
      coreSetReport,
    ],
  );
  const shellCheckup = useMemo(
    () => ({ setCheckupOpen: shellSetCheckupOpen }),
    [shellSetCheckupOpen],
  );

  const residual = useResidualState();
  const {
    selectedPaths,
    setSelectedPaths,
    evidence,
    setEvidence,
    ignoreSuggestions,
    monitoring,
    monitorDiff,
    uninstallReviews,
    actions: residualActions,
  } = residual;
  const {paths:retainedPaths, pending:checkingPaths, retry:retryPaths} = useRetainedPaths(
    ignorePaths, uninstallReviews, rawReport, rawLastReport, apps, core.scanTarget ?? rawSelected,
    rawScan, rawOrphanReport, rawSelected);
  const selected = rawSelected && !isAppIgnored(rawSelected,ignorePub,ignoreName,retainedPaths) ? rawSelected : null;
  const scan = useMemo(() => {
    if (!rawScan || !retainedPaths.length) return rawScan;
    if (core.scanTarget && isAppIgnored(core.scanTarget,ignorePub,ignoreName,retainedPaths)) return null;
    const items = rawScan.items.filter(item => !ignoredPath(item.path,retainedPaths));
    return items.length === rawScan.items.length ? rawScan : {...rawScan,items};
  }, [rawScan,core.scanTarget,ignorePub,ignoreName,retainedPaths]);
  // Retire withdrawn items, including their selection and any older approval.
  // Removing a rule later must never reactivate a previous scan.
  const filterScan = core.filterScan;
  const scope = core.scanScope;
  const heldScan = useRef<{generation: number; rules: string[]; failed: boolean} | null>(null);
  // A restricted scan keeps its mode and receipt, but never a selection
  // made against a larger scope. This includes synchronous rule changes.
  useLayoutEffect(() => {
    if (scope.narrowed) setSelectedPaths(new Set());
  }, [scope,setSelectedPaths]);
  useLayoutEffect(() => {
    const previous = heldScan.current;
    heldScan.current = null;
    if (!rawScan) return;
    if (previous?.generation === scope.generation && (previous.rules.length !== ignorePaths.length ||
        previous.rules.some((rule,i) => rule !== ignorePaths[i]))) {
      // A second rule change superseded the unfinished check. Its old
      // selection and preview must not be reinstated by a stale response.
      filterScan(rawScan, null);
      return;
    }
    if (scan === rawScan) return;
    if (checkingPaths || retryPaths) {
      // A later retry may restore visibility, never authorization. Retain
      // the input only for the new check, not a previous confirmation.
      if (!previous || previous.generation !== scope.generation || (retryPaths && !previous.failed)) {
        setSelectedPaths(new Set());
        if (rawReport?.dry_run) coreSetReport(null);
      }
      heldScan.current = {generation:scope.generation, rules:ignorePaths, failed:!!retryPaths};
      return;
    }
    filterScan(rawScan, scan);
  }, [checkingPaths,retryPaths,rawScan,scan,scope,filterScan,ignorePaths,setSelectedPaths,rawReport,coreSetReport]);
  useVisibleSuggestions(
    scan === rawScan && !checkingPaths && !retryPaths ? scan : null,
    core.scanTarget?.publisher, residualActions.setIgnoreSuggestions,
  );
  const ignoredLabel = t().backendAppIgnored;
  const { report, lastReport, orphanReport } = useMemo(() => {
    const args = [apps, core.scanTarget ?? rawSelected, ignorePub, ignoreName, retainedPaths, ignoredLabel] as const;
    return { report: visibleReport(rawReport, ...args), lastReport: visibleReport(rawLastReport, ...args),
      orphanReport: visibleReport(rawOrphanReport, ...args) };
  }, [apps, core.scanTarget, rawSelected, ignorePub, ignoreName, retainedPaths, ignoredLabel, rawReport, rawLastReport, rawOrphanReport]);
  const uninstallReviewReceipt = core.scanReviewReceipt;
  const residualFromUninstall = uninstallReviewReceipt !== undefined;

  const ai = useAiPanelState();
  const [aiConfigVersion, setAiConfigVersion] = useState(0);
  const {
    aiEnabled,
    setAiEnabled,
    aiBusy,
    setAiBusy,
    aiNotes,
    setAiNotes,
    aiRisk,
    setAiRisk,
    aiReportNote,
    setAiReportNote,
    aiReportBusy,
    setAiReportBusy,
    copilotList,
    setCopilotList,
    actions: aiActions,
  } = ai;
  const [aiRecipient, setAiRecipient] = useState<NarrativeTarget | null>(null);
  const savedModel = useRef(false);
  const installModel = useCallback((enabled: boolean, config: import("./types").AiConfigView) => {
    const recipient = enabled ? narrativeTarget(config) : null;
    setAiRecipient(recipient);
    setAiEnabled(!!recipient);
  }, [setAiEnabled]);
  const bootModel = useCallback((enabled: boolean, config: import("./types").AiConfigView) => {
    if (!savedModel.current) installModel(enabled, config);
  }, [installModel]);
  useEffect(() => {
    setAiReportNote(null);
  }, [report, setAiReportNote]);
  // Generated AI prose is in the language it was requested in. Switching the
  // UI language must not leave the previous language's notes on screen until
  // an unrelated rescan; clear them and let the next request regenerate.
  useEffect(() => {
    setAiNotes({});
    setAiRisk(null);
    setAiReportNote(null);
  }, [langVer, setAiNotes, setAiRisk, setAiReportNote]);

  const setCategory = useCallback(
    (id: "all" | "desktop" | "store" | "large" | "recent") => {
      setCategoryState(id);
      setCopilotList(null);
      rememberPreference("remova_cat", id);
    },
    [setCategoryState, setCopilotList],
  );
  const busyRef = useRef(false);
  const morePage = useRef<MorePageHandle>(null);
  const [toolRequest, setToolRequest] = useState<ToolboxRequest | null>(null);
  const pendingShortcut = useRef<HTMLButtonElement>(null);
  const [pendingOpen, setPendingOpen] = useState(false);
  useLayoutEffect(() => {
    if (reviewReturn && (reviewReturn.from !== nav || (reviewReturn.dialog && !pendingOpen))) {
      setReviewReturn(undefined);
    }
  }, [reviewReturn, nav, pendingOpen]);
  const handleToolRequest = useCallback((request: ToolboxRequest) => {
    setToolRequest(current => current === request ? null : current);
  }, []);
  const directoryCacheBusy = useRef(false);
  const [radarOpen, setRadarOpen] = useState(false);
  const [inspection, setInspection] = useState<FolderInspection | null>(null);
  const directoryOpen = radarOpen || inspection !== null;
  const analyzeRef = useRef<
    (
      app: InstalledApp,
      opts?: AnalyzeOptions,
    ) => Promise<boolean>
  >(() => Promise.resolve(false));
  const scanUiState = useScanUiState();
  const {
    kindFilter,
    setKindFilter,
    riskFilter,
    setRiskFilter,
    aiSummaryNote,
    setAiSummaryNote,
    actions: scanUi,
  } = scanUiState;

 // langVer forces t() after language switch (module dictionary is not reactive).
  const L = useMemo(() => {
    void langVer;
    return t();
  }, [langVer]);
  const deferredQ = useDeferredValue(q);

  const { estimating, sizeProgress, stopSizeEstimate, sizeOf, formatAppSize } =
    useSizeEstimate(apps, loading);

  const { filtered, sortBy, visibleApps, searchApps } = useAppFilter({
    apps,
    copilotList,
    deferredQ,
    category,
    sortCol,
    sortDesc,
    sizeOf,
    ignorePub,
    ignoreName,
    ignorePaths,
    setSortCol,
    setSortDesc,
  });

  const coreSetApps = core.setApps;
  const setInventoryLoading = core.setLoading;
  const checkAiTarget = useCallback(async (target: InstalledApp) => {
    if (!filterInventory([target], ignorePub, ignoreName,ignorePaths).length) return false;
    const rules = await api.loadIgnore();
    return filterInventory([target], rules.publishers, rules.names, rules.paths).length === 1;
  }, [ignorePub, ignoreName, ignorePaths]);
  const [inventoryIncomplete, setInventoryIncomplete] = useState(false);
  const inventoryCount = loading || inventoryIncomplete ? undefined : visibleApps.length;
  const setInventory = useCallback((inventory: InstalledAppsSnapshot) => {
    setInventoryError(null);
    setInventoryIncomplete(inventory.completeness.status !== "complete");
    const excluded = new Set(inventory.sample_exclusions);
    coreSetApps(inventory.sample_exclusions
      ? inventory.apps.map(app => ({ ...app, sampleBlocked: excluded.has(appKey(app)) }))
      : inventory.apps);
  }, [coreSetApps, setInventoryError]);
  const inventoryRequest = useRef(0);
  useEffect(() => () => { inventoryRequest.current++; }, []);
  const startInventoryRequest = useCallback(() => {
    const request = ++inventoryRequest.current;
    return () => request === inventoryRequest.current;
  }, []);
  const readInventory = useCallback(async () => {
    const isCurrent = startInventoryRequest();
    try {
      const inventory = await api.listApps();
      if (!isCurrent()) return;
      setInventory(inventory);
      return inventory;
    } catch (e) {
      if (isCurrent()) { setInventoryIncomplete(true); setInventoryError(diagnostic(e)); }
    } finally {
      if (isCurrent()) setInventoryLoading(false);
    }
  }, [startInventoryRequest, setInventory, setInventoryLoading, setInventoryError]);
  const refreshApps = useCallback(async () => { await readInventory(); }, [readInventory]);

  // Native inventory is already filtered. A less restrictive rule set can
  // restore rows that were never sent to this process.
  const lastRules = useRef(ignoreRules);
  useEffect(() => {
    const previous = lastRules.current;
    lastRules.current = ignoreRules;
    const recovered = historyRulesReady && refreshRecoveredInventory.current;
    if (recovered) refreshRecoveredInventory.current = false;
    if (previous === ignoreRules && !recovered) return;
    const relaxed = (before: string[], after: string[]) => before.some(rule => !after.includes(rule));
    const addedPaths = ignorePaths.filter(rule => !previous.paths.includes(rule));
    // Only native code can resolve short names and environment variables. Quarantine just
    // the rows needing that check until a fresh, filtered inventory arrives.
    const nativeRule = addedPaths.some(needsNativePath);
    const recheck = addedPaths.length > 0 && (nativeRule || apps.some(app => needsNativePath(app.install_location)));
    if (recheck) coreSetApps(apps.filter(app => !app.install_location || (!nativeRule && !needsNativePath(app.install_location))));
    if (recovered || recheck || relaxed(previous.names, ignoreName) || relaxed(previous.publishers, ignorePub) ||
        relaxed(previous.paths, ignorePaths)) {
      setInventoryIncomplete(true);
      void refreshApps();
    }
  }, [ignoreRules, historyRulesReady, ignoreName, ignorePub, ignorePaths, refreshApps, apps, coreSetApps]);

  const onAfterCleanup = useCallback(
    (app: InstalledApp, report: FullCleanupReport) => {
 // re-analyze after cleanup when user preference is on.
      if (!loadRescanAfterUninstall() || report.uninstall_review === undefined) return;
      void analyzeRef.current(app, {
        fromUninstall: true,
        uninstallReview: report.uninstall_review,
        afterCleanup: true,
        reviewSession: reviewSessionFor(report),
      });
    },
    [],
  );

 // performance fix: the grouped setter bags handed to the flow hooks were object
 // literals, so they had a new identity on every render. That propagated
 // through useCleanupHandlers / useAnalyzeFlow / useAppChrome into `doIgnoreApp`
 // → `listIgnoreApp`, so `SoftwarePage` (memo) could never bail out and every
 // visible `AppRow` re-rendered — about 6,900 avoidable row renders during the
 // startup size scan, and four full-list re-renders a second during the
 // checkup/monitor scans. Every value below is an individually stable
 // `useCallback`, so memoizing the bag is enough.
  const cleanupFlow = useMemo(
    () => ({
      setMulti: coreSetMulti,
      setSelectedPaths,
      setScan: core.setScan,
      claimVendor: residualActions.claimVendor,
      setUninstallReview: residualActions.setUninstallReview,
      updateUninstallRescan: residualActions.updateUninstallRescan,
      setAiRisk,
      setReport: coreSetReport,
      retirePreview: core.retirePreview,
      setAiReportNote,
      setError: core.setError,
    }),
    [
      coreSetMulti,
      setSelectedPaths,
      core.setScan,
      residualActions.claimVendor,
      residualActions.setUninstallReview,
      residualActions.updateUninstallRescan,
      setAiRisk,
      coreSetReport,
      core.retirePreview,
      setAiReportNote,
      core.setError,
    ],
  );
  const analyzeFlow = useMemo(
    () => ({
      setSelected: core.setSelected,
      setScanning: core.setScanning,
      setScan: core.setScan,
      setReport: coreSetReport,
      setAiNotes,
      setAiRisk,
      setIgnoreSuggestions: residualActions.setIgnoreSuggestions,
      setSelectedPaths,
      setError: core.setError,
      claimVendor: residualActions.claimVendor,
      setUninstallReview: residualActions.setUninstallReview,
      updateUninstallRescan: residualActions.updateUninstallRescan,
      setUninstallingKey: core.setUninstallingKey,
      setUninstallStage,
      setEvidence,
    }),
    [
      core.setSelected,
      core.setScanning,
      core.setScan,
      coreSetReport,
      setAiNotes,
      setAiRisk,
      residualActions.setIgnoreSuggestions,
      setSelectedPaths,
      core.setError,
      residualActions.claimVendor,
      residualActions.setUninstallReview,
      residualActions.updateUninstallRescan,
      core.setUninstallingKey,
      setUninstallStage,
      setEvidence,
    ],
  );
  const chromeFlow = useMemo(
    () => ({
      setIgnoreLists: publishRules,
      setError: core.setError,
      setScan: core.setScan,
      setSelected: core.setSelected,
    }),
    [publishRules, core.setError, core.setScan, core.setSelected],
  );
  const chromeResidual = useMemo(
    () => ({
      clearSelection: residualActions.clearSelection,
      setMonitoring: residualActions.setMonitoring,
      setMonitorDiff: residualActions.setMonitorDiff,
      monitorDiff,
      selectDefaultItems: residualActions.selectDefaultItems,
    }),
    [
      residualActions.clearSelection,
      residualActions.setMonitoring,
      residualActions.setMonitorDiff,
      residualActions.selectDefaultItems,
      monitorDiff,
    ],
  );

  const {
    dryRunning,
    cleaning,
    canCancelCleanup,
    previewStale,
    batching,
    batchStarting,
    batchIndex,
    batchTotal,
    batchCurrent,
    batchResults,
    batchActions,
    showBatchSummary,
    setShowBatchSummary,
    dryRun,
    handleCleanupConfirm,
    batchCleanup,
    riskBusy,
    runAiRisk,
    cancelBatch,
    cancelCleanup,
    retryFailedBatch,
  } = useCleanupHandlers({
    L,
    selected,
    scanTarget: scan ? core.scanTarget : null,
    scan,
    selectedPaths,
    residualFromUninstall,
    uninstallReviewReceipt,
    useOfficial,
    aiEnabled,
    aiRecipient,
    aiRisk,
    checkAiTarget,
    aiRevision: langVer + "/" + aiConfigVersion,
    apps,
    filtered,
    listUpdating: deferredQ !== q || loading || inventoryIncomplete,
    multi,
    ignorePub,
    ignoreName,
    ignorePaths,
    flow: cleanupFlow,
    refreshApps,
    onAfterCleanup,
    busyRef,
  });

  // Only pages which keep this batch cancellable can open during preflight
  // and execution. Also check the ref before the first render of the batch.
  const navigate = shellActions.goNav;
  const goNav = useCallback((next: NavId) => {
    if ((batching || batchStarting.current) && blocksBatchControls(next)) return;
    navigate(next);
  }, [batching, batchStarting, navigate]);
  useEffect(() => {
    if (requestedBackup) { setToolRequest(null); goNav("records"); }
  }, [requestedBackup, goNav]);

  const {
    analyze,
    cancelScan,
    scanProgress,
    startUninstall,
    openDeepFromDrawer,
    openOfficialOnly,
    openAnalyzeFromDrawer,
    selectApp,
  } = useAnalyzeFlow({
    apps,
    goNav,
    flow: analyzeFlow,
    refreshApps,
    busyRef,
  });

  useEffect(() => {
    analyzeRef.current = analyze;
  }, [analyze]);

  const checkup = useCheckupStats(visibleApps, sizeOf);
  const queryStats = useCheckupStats(searchApps === visibleApps ? emptyInventory : searchApps, sizeOf);
  const searchStats = searchApps === visibleApps ? checkup : queryStats;

 // Chrome/tool actions live in useAppChrome; AI narrative in useAiScanNarrative.
  const {
    checkupOrphanBusy,
    checkupScanProgress,
    cancelCheckupScan,
    monitorScanProgress,
    cancelMonitorScan,
    monitorRecovery,
    discardMonitorRecovery,
    elevate,
    openPathSafe,
    doIgnorePublisher,
    doIgnoreApp,
    toggleMonitor,
    monitorDiffToCleanup,
    checkupOrphanScan,
  } = useAppChrome({
    L,
    selected,
    monitoring,
    busyRef,
    goNav,
    flow: chromeFlow,
    residual: chromeResidual,
    setCheckupOrphanCount: shell.setCheckupOrphanCount,
    setCheckupOrphanCompleteness: shell.setCheckupOrphanCompleteness,
  });
  const monitorSnapshotBusy = monitorScanProgress?.status === "running" || monitorScanProgress?.status === "stopping";
  // Same defect as the bags above, one level down: an inline JSX element is an
  // object literal too, and `checkupScanStatus` is a `useSoftwareController`
  // dependency — so a fresh element each render re-rendered the whole page.
  const checkupScanStatus = useMemo(
    () => <ScanProgressBar progress={checkupScanProgress} onCancel={cancelCheckupScan} stages={ORPHAN_SCAN_STAGES} />,
    [checkupScanProgress, cancelCheckupScan],
  );

  const { runAiExplain, runAiReport, aiReportError, aiReportAvailable, aiExplainCount } = useAiScanNarrative({
    aiRecipient,
    ignorePaths,
    aiConfigVersion,
    checkAiTarget,
    apps,
    scan,
    selected: scan ? core.scanTarget ?? selected : selected,
    report,
    aiEnabled,
    aiBusy,
    aiReportBusy,
    langVer,
    setAiBusy,
    setAiNotes,
    setAiSummaryNote,
    setAiReportBusy,
    setAiReportNote,
    scanUi,
    aiActions,
  });

  const requestUpdate = useAppBoot({
    startInventoryRequest,
    setInventory,
    setLoading: core.setLoading,
    setError: (_, message) => setInventoryError(message),
    setAdmin: core.setAdmin,
    setAiEnabled: bootModel,
    setIgnoreLists: lists => publishRules(lists,true),
    onIgnoreFailure: () => { if (!savedRules.current) setRuleStatus("failed"); },
    setDisk: core.setDisk,
    home: nav === "home" || nav === "space",
    onDiskUsage: setDrive,
    onInventoryFailure: ()=>setInventoryIncomplete(true),
    setUpdateInfo,
    busyRef,
  });

  const { checkingUpdate, checkUpdate, updateOperationRef } = useUpdateActions(requestUpdate);

 // language loads once on mount; the theme effect only applies
 // the theme — switching themes must not rebuild every copy object.
  useEffect(() => {
    loadLang();
    setLangVer((v) => v + 1);
 // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  // Tray labels are native menu items created before the webview; rebuild them
  // when the saved/selected UI language changes.
  useEffect(() => {
    void api.setTrayLanguage(currentLang()).catch(() => {});
  }, [langVer]);
  useEffect(() => {
    applyTheme(theme);
  }, [theme]);
  useSystemThemeFollow(theme);

  useEffect(() => {
    const onBeforeUnload = (e: BeforeUnloadEvent) => {
      if (batching || dryRunning || cleaning) {
        e.preventDefault();
        e.returnValue = "";
      }
    };
    window.addEventListener("beforeunload", onBeforeUnload);
    return () => window.removeEventListener("beforeunload", onBeforeUnload);
  }, [batching, dryRunning, cleaning]);

  const workspaceBusy = scanning || batching || cleaning || dryRunning || uninstallingKey !== null;
  const taskNavigationBlocked = () => workspaceBusy || batchStarting.current || busyRef.current || Boolean(getConfirm());
  const activeReport = historyRulesReady && report && "report_id" in report && report.report_id &&
    report === lastReport && report.app_key && !report.dry_run ? {
      id:report.report_id,
      open:() => { if (!taskNavigationBlocked()) goNav("software"); },
    } : undefined;
  const dropBlocked = () => showInspector || showInventory || directoryCacheBusy.current || taskNavigationBlocked();

  usePendingAnalyze({
    blocked: showInspector || showInventory || directoryOpen || loading || scanning || batching || cleaning || dryRunning || uninstallingKey !== null,
    busyRef,
    apps:visibleApps,
    analyze,
    setQ,
  });
  useDragDropAnalyze({
    apps:visibleApps,
    preferFolder: directoryOpen,
    analyze: (a) => {
      if (!dropBlocked()) void analyze(a);
    },
    onUnmatched: path => {
      if (!dropBlocked()) {
        setInspection(current => ({ path, returnToRadar: current?.returnToRadar }));
      }
    },
  });

  const toggleMulti = useCallback(
    (key: string) => {
      coreToggleMulti(key);
    },
    [coreToggleMulti],
  );

  const closePreview = useCallback(() => {
    coreClosePreview();
    residualActions.clearIgnoreSuggestions();
    residualActions.clearSelection();
    setEvidence(null);
    scanUi.clearScanChrome();
    aiActions.clearAiScanState();
    aiActions.clearAiReport();
    setShowBatchSummary(false);
    void refreshApps();
  }, [
    refreshApps,
    residualActions,
    aiActions,
    scanUi,
    coreClosePreview,
    setEvidence,
    setShowBatchSummary,
  ]);

  useEffect(() => {
 // pendingBucket removed — closing the preview always resets the filter.
    if (!scan) setKindFilter(null);
 // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scan]);

  const drillDownBucket = useCallback(
    (bucket: LinkedBucketId) => {
 // same in-flight guard as listAnalyze (scanningRef mirrors analyzing).
      if (scanning) return;
      if (scan && selected && scanMatchesApp(scan, selected)) {
        setKindFilter(bucket);
      } else if (selected) {
 // no deferred bucket — analyze first; drill after results land.
        void analyze(selected);
      }
    },
    [scan, selected, analyze, setKindFilter, scanning],
  );

 // a scan in progress absorbs new row-analyze requests (one guard = `scanning`).
  const listStartUninstall = useCallback(
    (a: InstalledApp) => void startUninstall(a),
    [startUninstall],
  );
  const listAnalyze = useCallback(
    (a: InstalledApp, opts?: AnalyzeOptions) => void analyze(a, opts),
    [analyze],
  );
  const listForceClean = useCallback((a: InstalledApp) => void analyze(a, { force: true }), [analyze]);
  const listIgnoreApp = useCallback((a: InstalledApp) => void doIgnoreApp(a), [doIgnoreApp]);
  const listIgnorePublisher = useCallback(
    (a: InstalledApp) => void doIgnorePublisher(a),
    [doIgnorePublisher],
  );
  const detailOnClose = useCallback(() => {
    scanUi.clearKindFilter();
    coreSetSelected(null);
  }, [scanUi, coreSetSelected]);

  const selectNavigation = (next: NavId) => {
    if ((batching || batchStarting.current) && blocksBatchControls(next)) return;
    setToolRequest(null);
    setFilterRequested(false);
    setBatchRequested(false);
    if (next !== nav) {
      goNav(next);
      return;
    }
    if (batching || batchStarting.current) return;
    if (next === "more" || next === "space" || next === "records" || next === "settings") {
      morePage.current?.returnToRoot();
    } else if (next === "software" && !busyRef.current && !scanning && !getConfirm()) {
      if (scan || report) closePreview();
      if (selected) detailOnClose();
    }
  };

  const openHomeTool = (request: ToolboxRequest) => {
    if (taskNavigationBlocked()) return;
    setPendingOpen(false);
    setToolRequest(request);
    goNav(["history", "restore", "pending", "report"].includes(request.tool) ? "records"
      : request.tool === "monitor" ? "more" : request.tool === "ai" ? "settings" : "space");
  };
  const openRadar = () => {
    if (!taskNavigationBlocked()) setRadarOpen(true);
  };

  const openSoftware = (mode: "list" | "filter" | "batch", query?: string) => {
    if (taskNavigationBlocked()) return;
    if (scan || report) closePreview();
    if (selected) detailOnClose();
    if (query !== undefined) {
      setCategory("all");
      setQ(query);
    }
    setFilterRequested(mode === "filter");
    setBatchRequested(mode === "batch" && !batchResults.length);
    setShowBatchSummary(mode === "batch");
    goNav("software");
  };
  const startGuide = () => {
    if (taskNavigationBlocked()) return;
    if (scan || report) closePreview();
    if (selected) detailOnClose();
    if (!onboardingOpen) reopenSafety();
    setFirstUninstallGuide(true);
    goNav("software");
  };
  const openInspector = () => {
    if (!taskNavigationBlocked() && !blocksReadNavigation()) setShowInspector(true);
  };
  useEffect(() => {
    function findTools(event: KeyboardEvent) {
      if (event.defaultPrevented || event.repeat || event.isComposing || !event.ctrlKey ||
          event.altKey || event.shiftKey || event.key.toLowerCase() !== "k") return;
      event.preventDefault();
      if (workspaceBusy || busyRef.current || batchStarting.current || getConfirm() ||
          blocksReadNavigation() || document.querySelector('dialog[open], [aria-modal="true"]')) return;
      setToolRequest(null);
      setFocusTools(n => n + 1);
      goNav("more");
    }
    window.addEventListener("keydown", findTools);
    return () => window.removeEventListener("keydown", findTools);
  }, [workspaceBusy, batchStarting, goNav]);

  const detailPanel = useMemo(
    () =>
      selected ? (
        <AppDetailPanel
          labels={L}
          app={selected}
          sizeText={formatAppSize(selected)}
          uninstalling={uninstallingKey === appKey(selected)}
          scan={scan}
          onClose={detailOnClose}
          onDeepUninstall={openDeepFromDrawer}
          onAnalyze={openAnalyzeFromDrawer}
          onOfficialOnly={(app) => void openOfficialOnly(app)}
          onForceClean={listForceClean}
          onOpenPath={(p) => {
            void openPathSafe(p);
          }}
          onDrillDown={drillDownBucket}
        />
      ) : null,
    [
      L,
      selected,
      formatAppSize,
      uninstallingKey,
      scan,
      detailOnClose,
      openDeepFromDrawer,
      openAnalyzeFromDrawer,
      openOfficialOnly,
      listForceClean,
      openPathSafe,
      drillDownBucket,
    ],
  );

  const visibleReviews = useMemo(() => uninstallReviews.filter(review =>
    !isAppIgnored(review.app,ignorePub,ignoreName,retainedPaths)), [uninstallReviews,ignorePub,ignoreName,retainedPaths]);
  const openAiSettings = useCallback(() => {
    if (workspaceBusy || batchStarting.current || busyRef.current || getConfirm()) return;
    setToolRequest({ tool: "ai" });
    goNav("settings");
  }, [workspaceBusy, batchStarting, busyRef, goNav]);

  // Localize only the presentation. Cleanup, rule matching and receipt
  // checks retain the original app key, item list and scan generation.
  const softwareTarget = (target:InstalledApp|null) =>
    target?.source==="Monitor" ? {...target,name:prettyAppName(target.name,target.source)} : target;
  const softwareProps = useSoftwareController({
    openAiSettings,
    apps: visibleApps,
    inventory: apps,
    filtered,
    loading,
    q,
    category,
    sortCol,
    sortDesc,
    selected: softwareTarget(selected),
    scanTarget: softwareTarget(core.scanTarget),
    multi,
    uninstallingKey,
    sizeOf,
    sortBy,
    selectApp,
    toggleMulti,
    listStartUninstall,
    listAnalyze,
    listForceClean,
    listIgnoreApp,
    listIgnorePublisher,
    estimating,
    scanning,
    aiEnabled,
    aiRecipient, aiReportAvailable, aiReportError, aiExplainCount,
    uninstallStage,
    showDetail,
    scan: scan && core.scanTarget?.source==="Monitor" ? {...scan,app_name:L.monitorDiff} : scan,
    selectedPaths,
    evidence,
    setEvidence,
    setSelectedPaths,
    ignoreSuggestions,
    residualFromUninstall,
    ignoreRules,
    uninstallReviews: visibleReviews,
    scanReviewReceipt: uninstallReviewReceipt,
    useOfficial,
    aiBusy,
    aiRisk,
    setAiRisk,
    aiNotes,
    aiSummaryNote,
    dryRunning,
    cleaning,
    canCancelCleanup,
    batching,
    error: error ?? inventoryError,
    report: report?.dry_run && previewStale ? null : report,
    aiReportBusy,
    aiReportNote: aiReportAvailable ? aiReportNote : null,
    setAiReportBusy,
    setAiReportNote,
    checkup,
    checkupOpen,
    checkupOrphanCount,
    checkupOrphanCompleteness,
    checkupOrphanBusy,
    checkupScanStatus,
    batchIndex,
    batchTotal,
    batchCurrent,
    batchResults,
    batchActions,
    showBatchSummary,
    setShowBatchSummary,
    retryFailedBatch,
    batchLaunch: startUninstall,
    cancelBatch,
    cancelCleanup,
    kindFilter,
    setKindFilter,
    riskFilter,
    setRiskFilter,
    detailPanel,
    core: coreActions,
    residualActions,
    shell: shellCheckup,
    shellActions,
    setCategory,
    stopSizeEstimate,
    goNav,
    closePreview,
    dryRun,
    handleCleanupConfirm,
    runAiExplain,
    runAiReport,
    riskBusy,
    runAiRisk,
    checkupOrphanScan,
    batchCleanup,
    setQ,
    setCopilotList,
    setCategoryState,
    L,
  });

  const { reviewNavigation, dialogNavigation } = useMemo(() => {
    // The sidebar can open above any page, including an inline list.
    // Only the originating list may consume the return reference.
    const navigation = (dialog: boolean) => ({
      onLocate(id: string, review: string, restoreOpener?: () => void) {
        setTrip({ request: { id, source: "review" }, from: nav, review, dialog, restoreOpener });
        setPendingOpen(false);
        goNav("orphans");
      },
      restoreFallback: () => pendingShortcut.current?.focus(),
      restoreOpener: dialog ? reviewReturn?.restoreOpener : undefined,
      returnRef: reviewReturn?.dialog === dialog ? reviewReturn.reference : undefined,
      onReturned: () => setReviewReturn(undefined),
    });
    return { reviewNavigation: navigation(false), dialogNavigation: navigation(true) };
  }, [nav, goNav, reviewReturn]);

  return (
    <>
      <ConfirmHost />
      <CloseChoiceHost />
      <ToastHost />
      {pendingOpen && <PendingTasks reviewNavigation={dialogNavigation}
        rules={ignoreRules}
        busy={workspaceBusy}
        monitoring={monitoring}
        monitorRecovery={monitorRecovery}
        onClose={() => setPendingOpen(false)}
        onOpenTool={openHomeTool}
        onGoOrphans={() => { setPendingOpen(false); goNav("orphans"); }}
      />}
      <Shell
        nav={nav}
        onNav={selectNavigation}
        disabledPage={batching ? blocksBatchControls : undefined}
        title={navTitle(nav, L)}
        subtitle={inventoryCount===undefined ? undefined : navSubtitle(nav, L, inventoryCount)}
        actions={nav === "home" && <>
          <button type="button" className="guide-shortcut" aria-label={L.viewGuide} title={L.viewGuide} onClick={reopenSafety}>?</button>
          <form className="page-search" role="search" onSubmit={event => {
            event.preventDefault();
            const query = new FormData(event.currentTarget).get("query");
            if (typeof query === "string") openSoftware("list", query.trim());
          }}>
            <SearchBox type="search" name="query" placeholder={L.search} aria-label={L.search} disabled={workspaceBusy} />
            <button type="submit" aria-label={L.homeFind} disabled={workspaceBusy}><ToolGlyph name="arrow" /></button>
          </form>
          <button type="button" className="page-action" disabled={workspaceBusy} onClick={openInspector}
            aria-label={L.homeByWindow} title={L.homeByWindow}>
            <ToolGlyph name="target" /> <span>{L.homeByWindow}</span>
          </button>
        </>}
        footer={
          <ShellFooter
            updateInfo={updateInfo}
            updateOperationRef={updateOperationRef}
            checkingUpdate={checkingUpdate}
            onCheckUpdate={checkUpdate}
            busyRef={busyRef}
            updateBlocked={monitoring || monitorSnapshotBusy || scanning || !!uninstallingKey}
            updateBlockedReason={
              monitoring
                ? L.monitorRunning
                : monitorSnapshotBusy || scanning
                  ? L.scanInProgress
                  : uninstallingKey
                    ? L.uninstallRunning
                    : undefined
            }
            // Inside a leftover scan the list stats are noise — the scan view
            // carries its own selection/summary counts.
            selectedCount={nav === "software" && !scan && multi.size ? multi.size : undefined}
            totalCount={
              nav === "software" && !scan && inventoryCount!==undefined && filtered.length !== inventoryCount ? filtered.length : undefined
            }
            estimating={nav === "software" ? estimating : undefined}
            estimateLabel={
              sizeProgress.total > 0
                ? L.estimateProgress(sizeProgress.done, sizeProgress.total)
                : L.estimatingSizes
            }
            monitoring={nav === "software" ? monitoring : undefined}
          />
        }
        utilities={
          <>
            <ShellStatus disk="" admin={admin} busy={workspaceBusy}
              onElevate={() => { if (!taskNavigationBlocked()) void elevate(); }} />
            <button ref={pendingShortcut} type="button" className="shell-shortcut" disabled={workspaceBusy} onClick={() => { if (!taskNavigationBlocked()) setPendingOpen(true); }}
              aria-haspopup="dialog" title={L.homePending} aria-label={L.homePending}>
              <ToolGlyph name="inbox" /><span className="remova-navigation-label">{L.homePending}</span>
            </button>
            <div className="shell-themes" role="group" aria-label={L.themeGroup}>
              {([
                { id: "light", label: L.themeLight },
                { id: "dark", label: L.themeDark },
                { id: "system", label: L.themeSystem },
              ] as const).map((opt) => (
                <button key={opt.id} type="button" title={opt.label} aria-label={opt.label}
                  aria-pressed={theme === opt.id} onClick={() => setTheme(opt.id)}>
                  <ToolGlyph name={opt.id} size={17} />
                </button>
              ))}
            </div>
            <button className="shell-language" type="button" aria-label={L.langToggle} onClick={shellActions.toggleLang}>
              <ToolGlyph name="language" size={16} /><span className="remova-navigation-label">{L.langToggle}</span>
            </button>
          </>
        }
      >
        {nav !== "software" && batching && batchTotal > 0 && (
          <BatchProgress index={batchIndex} total={batchTotal} current={batchCurrent} onCancel={cancelBatch} />
        )}
        <PathCheckError retry={ruleStatus === "failed" ? () => setRuleStatus("retry") : retryPaths}
          pending={checkingPaths || ruleStatus === "retry"} />
        {inventoryError && !error && nav !== "software" && (
          <ErrorBanner error={inventoryError} onDismiss={() => setInventoryError(null)} />
        )}
        {error && nav !== "software" && (
          <div style={{ flexShrink: 0, overflow: "visible" }}>
            <ErrorBanner error={error} onDismiss={() => core.setError(null)} />
          </div>
        )}
        {onboardingOpen && (
          <div ref={safetyRef}>
            <OnboardingCard
              onClose={() => { setFirstUninstallGuide(false); dismissOnboarding(); }}
              onStart={startGuide}
              onReturn={() => goNav("software")}
              guide={{
                active: firstUninstallGuide, onSoftware: nav === "software", busy: workspaceBusy,
                selected: Boolean(selected), scanned: Boolean(scan), report,
              }}
            />
          </div>
        )}
        {checkupOrphanBusy && (nav !== "software" || !checkupOpen) &&
          <ScanProgressBar progress={checkupScanProgress} onCancel={cancelCheckupScan} stages={ORPHAN_SCAN_STAGES} />}
        <ScanProgressBar progress={monitorScanProgress} onCancel={cancelMonitorScan} title={L.monitorInstall}
          stages={monitoring ? ["preparing", "files", "registry", "finalizing"] : ["preparing", "registry", "files", "finalizing"]}
          cancelledLabel={L.monitorScanCancelled(monitoring)} failedLabel={L.monitorScanFailed(monitoring)} />
        <Suspense
          fallback={
            <div style={{ padding: 24, color: "var(--muted)", fontSize: 13 }}>
              {L.loadingPage}
            </div>
          }
        >
          {nav === "home" && <TaskHome rules={ignoreRules} activeReport={activeReport}
            ignoredNames={historyNames}
            installed={inventoryCount}
            disk={disk}
            monitoring={monitoring}
            monitorRecovery={monitorRecovery}
            onSoftware={() => batching ? goNav("software") : openSoftware("list")}
            onSpace={() => openHomeTool({ tool: "diskoverview" })}
            onRadar={openRadar}
            onOrphans={() => goNav("orphans")}
            onHistory={() => openHomeTool({ tool: "history" })}
            batchActive={batching} pendingBlocked={workspaceBusy || pendingOpen} onPending={() => { if (!taskNavigationBlocked()) setPendingOpen(true); }}
          />}
          {nav === "startup" && (
            <ManageListPage tab="startup" onError={core.setError} />
          )}
          {nav === "services" && (
            <ManageListPage tab="services" onError={core.setError} />
          )}
          {nav === "tasks" && (
            <ManageListPage tab="tasks" onError={core.setError} />
          )}
          {nav === "orphans" && (
            <OrphanPage key={trip?.request.id ?? "all"} request={trip?.request}
              onReturn={() => {
                if (!trip) return;
                setAnchor(trip.anchor);
                setTrip(undefined);
                if (trip.request.source === "inventory") {
                  goNav(trip.from);
                  setShowInventory(true);
                } else {
                  setReviewReturn(trip.review ? {
                    reference: trip.review, from: trip.from, dialog: !!trip.dialog, restoreOpener: trip.restoreOpener,
                  } : undefined);
                  if (!trip.dialog && trip.from === "records") openHomeTool({ tool: "pending" });
                  else {
                    goNav(trip.from);
                    if (trip.dialog) setPendingOpen(true);
                  }
                }
              }}
              lastReport={orphanReport}
              onLastReport={(r: FullCleanupReport) => {
                setOrphanReport(r);
 // lastReport is derived from report by the reducer.
                coreSetReport(r);
              }}
              onError={core.setError}
            />
          )}
          {(nav === "more" || nav === "space" || nav === "records" || nav === "settings") && (
            <MorePage
              readInventory={readInventory}
              ignoredNames={historyNames}
              ref={morePage}
              key={nav}
              settingsOnly={nav === "settings"}
              area={nav}
              handleBackupRequests={nav === "records"}
              drive={drive}
              theme={theme}
              onTheme={setTheme}
              onLanguage={shellActions.toggleLang}
              admin={admin}
              onElevate={() => { if (!taskNavigationBlocked()) void elevate(); }}
              onPreviewLaunch={selectNavigation}
              focusSearch={focusTools}
              onSearchFocused={() => setFocusTools(0)}
              onShortcut={task => {
                if (taskNavigationBlocked()) return;
                switch (task) {
                  case "inspector": openInspector(); break;
                  case "inventory": setShowInventory(true); break;
                  case "inspect": setInspection({path: ""}); break;
                  case "pending": setPendingOpen(true); break;
                  case "filter": openSoftware("filter"); break;
                  case "batch": openSoftware("batch"); break;
                  case "software": openSoftware("list"); break;
                  default: selectNavigation(task);
                }
              }}
              batchCount={batchResults.length}
              pendingContent={<PendingTasks reviewNavigation={reviewNavigation} inline rules={ignoreRules} busy={workspaceBusy}
                monitoring={monitoring} monitorRecovery={monitorRecovery}
                onClose={() => setPendingOpen(false)} onOpenTool={openHomeTool} onGoOrphans={() => goNav("orphans")} />}
              batchContent={onDismiss => !batching && <BatchSummaryPanel
                results={batchResults} rules={ignoreRules} actions={batchActions}
                onAttempt={() => { setShowBatchSummary(true); goNav("software"); }}
                launch={(app, onDispatch, stamp) => startUninstall(app, onDispatch, stamp, () => {
                  setShowBatchSummary(true);
                  goNav("software");
                })}
                onRetryFailed={retryFailedBatch} onDismiss={onDismiss} />}
              onHistory={() => openHomeTool({ tool: "history" })}
              toolRequest={toolRequest}
              onToolRequestHandled={handleToolRequest}
              restore={restore}
              selected={selected}
              monitoring={monitoring}
              monitorRecovery={monitorRecovery}
              onDiscardMonitorRecovery={() => void discardMonitorRecovery()}
              monitorSnapshotBusy={monitorSnapshotBusy}
              monitorDiff={monitorDiff}
              lastReport={lastReport} activeReport={activeReport}
              closeMode={closeMode}
              onCloseModeChange={setCloseMode}
              onIgnorePublisher={() => doIgnorePublisher()}
              onToggleMonitor={name => void toggleMonitor(name)}
              onMonitorToCleanup={() => monitorDiff && void monitorDiffToCleanup(monitorDiff)}
              onDismissMonitor={() => residualActions.setMonitorDiff(null)}
              onExportReport={() => {
                if (!lastReport) return;
                void requestConfirm({
                  title: L.exportReport,
                  message: L.exportReportPrivacy,
                  confirmLabel: L.exportReport,
                }).then(ok => { if (ok) exportHtmlReport(lastReport, L); });
              }}
              onError={core.setError}
              onCheckUpdate={checkUpdate}
              checkingUpdate={checkingUpdate}
              onReopenOnboarding={reopenSafety}
              onStartGuide={startGuide}
              onOpenRecord={tool => openHomeTool({ tool })}
              onGoSoftware={() => goNav("software")}
              onInspectFolder={(row, opener, origin) => {
                if (busyRef.current || scanning) return;
                opener.focus({ preventScroll: true });
                setInspection({ path: row?.path ?? "", measurement: row, origin, returnToRadar: true });
              }}
              onLastReport={(r) => coreSetReport(r)}
              onAiEnabledChange={(enabled, config) => {
                savedModel.current = true;
                installModel(enabled, config);
                setAiConfigVersion(version => version + 1);
              }}
              onIgnoreListsChange={publishRules}
            />
          )}
          {nav === "software" && (
            <>
              <ScanProgressBar progress={scanProgress} onCancel={cancelScan} />
              <SoftwarePage
                {...softwareProps}
                reviewNavigation={reviewNavigation}
                onShowInspector={openInspector}
                onOpenMonitor={() => openHomeTool({ tool: "monitor" })}
                onInspectFolder={() => { if (!taskNavigationBlocked()) setInspection({path: ""}); }}
                onOpenRadar={openRadar}
                categoryStats={searchStats}
                smartFiltered={copilotList !== null}
                initialBatch={batchRequested}
                onBatchOpened={() => setBatchRequested(false)}
                openFilter={filterRequested}
                onFilterOpened={() => setFilterRequested(false)}
                onShowInventory={() => { if (!taskNavigationBlocked()) setShowInventory(true); }}
                inventoryIncomplete={inventoryIncomplete}
                refreshInventory={() => { retryPaths?.(); return refreshApps(); }}
                previewStale={Boolean(report?.dry_run && previewStale)}
              />
            </>
          )}
        </Suspense>
      </Shell>
      {showInspector && <Suspense fallback={null}>
        <WindowInspector backLabel={nav === "software" ? L.winBack : L.navBack} apps={apps} onManage={() => { setShowInspector(false); goNav("startup"); }} onBack={() => setShowInspector(false)}
          onSelect={(app, review, current) => {
            if (taskNavigationBlocked()) return;
            if (review) return startUninstall(app, undefined, undefined, () => { setShowInspector(false); goNav("software"); }, current);
            goNav("software");
            setShowInspector(false);
            selectApp(app);
          }} />
      </Suspense>}
      {showInventory && <Suspense fallback={null}>
        <InventoryWorkspace anchor={anchor} onLocate={(id, entry) => {
          setTrip({ request: { id, source: "inventory" }, from: nav, anchor: entry });
          setShowInventory(false);
          goNav("orphans");
        }} backLabel={nav === "software" ? L.backSoftware : L.navBack} apps={apps} onBack={() => setShowInventory(false)}
          onOrphans={() => { setShowInventory(false); goNav("orphans"); }}
          onSelect={app => { if (taskNavigationBlocked()) return; setShowInventory(false); goNav("software"); selectApp(app); }} />
      </Suspense>}
      {directoryOpen && (
        <Suspense fallback={null}>
          <DirectoryWorkspace
            fallbackLabel={nav === "software" ? L.returnSoftwareList : L.navBack}
            radar={radarOpen}
            inspection={inspection}
            apps={apps}
            onInspect={setInspection}
            onCacheBusy={busy => { directoryCacheBusy.current = busy; }}
            onBack={() => setInspection(null)}
            onClose={() => { setRadarOpen(false); setInspection(null); }}
            onOpenSoftware={(app, action) => {
              if (busyRef.current || scanning) return;
              setRadarOpen(false);
              setInspection(null);
              if (action === "analyze") void analyze(app);
              else {
                goNav("software");
                void startUninstall(app);
              }
            }}
          />
        </Suspense>
      )}
    </>
  );
}
