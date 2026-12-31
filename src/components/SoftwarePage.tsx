import { cachedReportApp, cacheReportApp } from "../lib/reportAppCache";
import { cleanupItemKey } from "../lib/cleanupPlan";
import type { ReactNode } from "react";
import { memo, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type {
  CleanupReport,
  FullCleanupReport,
  InstalledApp,
  IgnoreSuggestion,
  ScanResult,
} from "../types";
import type { CategoryId, SortCol, SortSoftware } from "../lib/categories";
import type { LinkedBucketId } from "../lib/linkedItems";
import { findReportApp, scanMatchesApp } from "../lib/appKey";
import { uninstallNeedsRestart } from "../lib/backendText";
import { shouldRescanAfterUninstall } from "../lib/cleanupFeedback";
import { projectionOf } from "../lib/reportVisibility";
import { reviewSessionFor } from "../lib/rescanRounds";
import { canRescanReview, sameReviewApp, uninstallRescanText, type UninstallReview } from "../lib/uninstallReview";
import { prettyAppName } from "../lib/format";
import type { AnalyzeOptions } from "../hooks/useAnalyzeFlow";
import type { UninstallStage } from "./UninstallStageBar";
import type { BatchActions, BatchItemResult, Launcher } from "./BatchPanels";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import { defaultSelectable } from "../lib/decision";
import { degradedText } from "../lib/degradedText";
import { SoftwareToolbar } from "./SoftwareToolbar";
import { UninstallStageBar } from "./UninstallStageBar";
import { PendingUninstallReviews } from "./PendingUninstallReviews";
import { SelectedAppCard } from "./SelectedAppCard";
import { IgnoreSuggestBar } from "./IgnoreSuggestBar";
import { ScanActionsBar } from "./ScanActionsBar";
import { ErrorBanner, AiRiskBanner } from "./StatusBanners";
import { ReportPanel } from "./ReportPanel";
import { CheckupPanel } from "./CheckupPanel";
import { BatchProgress, BatchSummaryPanel } from "./BatchPanels";
import { ScanLeftoversView } from "./ScanLeftoversView";
import { api } from "../lib/api";
import { CopilotPanel } from "./CopilotPanel";
import { filterTarget, type ModelTarget } from "../lib/modelTarget";
import { SoftwareListTable } from "./SoftwareListTable";
import { BatchActionBar } from "./BatchActionBar";

export type SoftwarePageProps = import("./AiScope").NarrativeView & {
  categoryStats?: { total: number; recent: number; large: number };
  smartFiltered?: boolean;
  initialBatch?: boolean;
  onBatchOpened?: () => void;
  openFilter?: boolean;
  onFilterOpened?: () => void;
  onOpenMonitor?: () => void;
  onInspectFolder?: () => void;
  onOpenRadar?: () => void;
  onShowInspector?: () => void;
  onShowInventory?: () => void;
 // list
  apps: InstalledApp[];
  inventory?: InstalledApp[];
  filtered: InstalledApp[];
  loading: boolean;
  inventoryIncomplete?: boolean;
  refreshInventory?: () => Promise<void>;
  q: string;
  category: CategoryId;
  sortCol: SortCol;
  sortDesc: boolean;
  selected: InstalledApp | null;
  scanTarget?: InstalledApp | null;
  multi: Set<string>;
  uninstallingKey: string | null;
  sizeOf: (a: InstalledApp) => number;
  sortBy: SortSoftware;
  selectApp: (a: InstalledApp) => void;
  setSelected: (a: InstalledApp | null) => void;
  toggleMulti: (key: string) => void;
  listStartUninstall: (a: InstalledApp) => void;
  listAnalyze: (
    a: InstalledApp,
    opts?: AnalyzeOptions,
  ) => void;
  listForceClean: (a: InstalledApp) => void;
  listIgnoreApp: (a: InstalledApp) => void;
  listIgnorePublisher: (a: InstalledApp) => void;
  appKey: (a: InstalledApp) => string;
  setMulti: (updater: Set<string> | ((m: Set<string>) => Set<string>)) => void;

 // toolbar / chrome
  estimating: boolean;
  scanning: boolean;
  aiEnabled: boolean;
  uninstallStage: UninstallStage;
  showDetail: boolean;
  onToggleDetail: () => void;
  onQuery: (v: string) => void;
  onCategory: (id: "all" | "desktop" | "store" | "large" | "recent") => void;
  onStopEstimate: () => void;
  onOpenAi: () => void;

 // scan / cleanup
  scan: ScanResult | null;
  selectedPaths: Set<string>;
  evidence: string | null;
  setEvidence: (v: string | null) => void;
  setSelectedPaths: (updater: Set<string> | ((s: Set<string>) => Set<string>)) => void;
  ignoreSuggestions: IgnoreSuggestion[];
  onIgnoreApplied: (pubs: string[], names: string[], paths:string[]) => void;
  onDismissIgnore: () => void;
  residualFromUninstall: boolean;
  ignoreRules?: import("../lib/api").IgnoreLists;
  uninstallReviews: readonly UninstallReview[];
  scanReviewReceipt?: number;
  useOfficial: boolean;
  setUseOfficial: (v: boolean) => void;
  aiBusy: boolean;
  onAiRisk?: () => void;
  riskBusy?: boolean;
  aiRisk: string | null;
  setAiRisk: (v: string | null) => void;
  aiNotes: Record<string, string>;
  aiSummaryNote: string | null;
  dryRunning: boolean;
  previewStale?: boolean;
  busy: boolean;
  onBack: () => void;
  onDryRun: () => void;
  onCleanup: () => void;
  onCancelCleanup?: () => void;
  onAiExplain: () => void;
  onRegenerateAiReport: () => void;

 // report / checkup / batch
  error: string | null;
  setError: (e: string | null) => void;
  report: CleanupReport | FullCleanupReport | null;
  setReport: (r: CleanupReport | FullCleanupReport | null) => void;
  aiReportBusy: boolean;
  aiReportNote: string | null;
  setAiReportBusy: (v: boolean) => void;
  setAiReportNote: (v: string | null) => void;
  checkup: { total: number; large: number; recent: number };
  checkupOpen: boolean;
  setCheckupOpen: (v: boolean) => void;
  checkupOrphanCount: number | null;
  checkupOrphanCompleteness: import("../types").ScanCompleteness | null;
  checkupOrphanBusy: boolean;
  checkupScanStatus?: ReactNode;
  checkupOrphanScan: () => void;
  onGoOrphans: () => void;
  reviewNavigation?: import("./PendingUninstallReviews").ReviewNavigation;
  batching: boolean;
  batchIndex: number;
  batchTotal: number;
  batchCurrent: string;
  batchResults: BatchItemResult[];
  batchActions?: BatchActions;
  batchLaunch?: Launcher;
  showBatchSummary: boolean;
  setShowBatchSummary: (v: boolean) => void;
  retryFailedBatch: () => void;
  cancelBatch: () => void;
  batchCleanup: (includeOutside?: boolean) => void;

 // conclusion / filters / detail
  kindFilter: LinkedBucketId | null;
  setKindFilter: (v: LinkedBucketId | null) => void;
  riskFilter: "confirm" | "keep" | null;
  setRiskFilter: (v: "confirm" | "keep" | null) => void;
  detailPanel: ReactNode;
  onOpenSettings: () => void;
  onCopilotApplyFilter: (list: InstalledApp[]) => void;
};

/** Software nav page: toolbar + scan/cleanup + list (extracted from App). */
export const SoftwarePage = memo(function SoftwarePage(p: SoftwarePageProps) {
  const L = t();
  const [recipient, setRecipient] = useState<ModelTarget | null>(null);
  const [filterMode, setFilterMode] = useState<"closed" | "checking" | "setup" | "error" | "model" | "local">("closed");
  const [selecting, setSelecting] = useState(Boolean(p.initialBatch));
  const batchMode = selecting || p.multi.size > 0;
  const { initialBatch, onBatchOpened, openFilter, onFilterOpened } = p;
  useEffect(() => {
    if (initialBatch) {
      setSelecting(true);
      onBatchOpened?.();
    }
  }, [initialBatch, onBatchOpened]);
  useEffect(() => {
    if (openFilter) {
      setFilterMode("checking");
      onFilterOpened?.();
    }
  }, [openFilter, onFilterOpened]);
  const smartFilterOpen = filterMode !== "closed";
  useEffect(() => {
    if (filterMode !== "checking") return;
    let active = true;
    void api.getAiConfig().then(config => {
      if (!active) return;
      const target = filterTarget(config);
      setRecipient(target);
      setFilterMode(target ? "model" : "setup");
    }).catch(() => { if (active) setFilterMode("error"); });
    return () => { active = false; };
  }, [filterMode]);
  const filterId=useId();
  const filterButton=useRef<HTMLButtonElement>(null);
  const filterPanel=useRef<HTMLDivElement>(null);
  useLayoutEffect(()=>{
    if (filterMode === "closed" || filterMode === "checking") return;
    const current = document.activeElement;
    if (current === document.body || current === filterButton.current || filterPanel.current?.contains(current)) {
      filterPanel.current?.querySelector<HTMLElement>("input,button")?.focus();
    }
  },[filterMode]);
  const [inventoryRefreshing, setInventoryRefreshing] = useState(false);
  const inventoryRef = useRef<HTMLDivElement>(null);
  const batchToggle = useRef<HTMLButtonElement>(null);
  const softwareSearch = useRef<HTMLInputElement>(null);
  const lastListFocus = useRef<HTMLElement | null>(null);
  const hasInventoryDetail = !p.scan && Boolean(p.selected && p.detailPanel);
  const restoreBatch = useRef<"start" | "resume" | "retry" | null>(null);
  const summaryRef = useRef<HTMLDivElement>(null);
  const returnRow = useRef<string | null>(null);
  const wasOpen = useRef(false);
  useLayoutEffect(() => {
    const compact=window.matchMedia?.("(max-width: 1020px)");
    const adjust=(opening=false)=>{
      const root=inventoryRef.current;
      const back=root?.querySelector<HTMLButtonElement>(".software-detail-back");
      const current=document.activeElement;
      if (hasInventoryDetail && compact?.matches) {
        const inList=current instanceof HTMLElement && current.closest(".software-inventory-list");
        if (inList) lastListFocus.current=current;
        if (opening || inList || !current || current===document.body) back?.focus();
      } else if (lastListFocus.current && (!hasInventoryDetail || current===back)) {
        const previous=lastListFocus.current;
        if (!p.scan && (current===back || !current || current===document.body)) {
          if (previous.isConnected) previous.focus({ preventScroll:true });
          else softwareSearch.current?.focus();
        }
        lastListFocus.current=null;
      } else if (current===back && !compact?.matches) {
        root?.querySelector<HTMLElement>('tr[aria-selected="true"]')?.focus();
        if (document.activeElement===back) softwareSearch.current?.focus();
      }
    };
    adjust(hasInventoryDetail && !wasOpen.current);
    wasOpen.current=hasInventoryDetail;
    const resize=()=>adjust();
    compact?.addEventListener?.("change",resize);
    return ()=>compact?.removeEventListener?.("change",resize);
  }, [hasInventoryDetail,p.scan]);
  useLayoutEffect(()=>{
    if (p.batching || !restoreBatch.current || p.scan) return;
    const intent = restoreBatch.current;
    restoreBatch.current = null;
    // A user may have already moved to an input or opened another control.
    // Only replace focus lost with the original button or the progress strip.
    const active = document.activeElement;
    if (active && active !== document.body && active.isConnected) return;
    const summary = summaryRef.current;
    const inventory = inventoryRef.current;
    const trigger = intent === "start"
      ? inventory?.querySelector<HTMLButtonElement>("[data-batch-start]")
      : summary?.querySelector<HTMLButtonElement>('button[data-attempt="' + intent + '"]');
    const candidates = [
      trigger, summary?.querySelector<HTMLButtonElement>('[data-attempt="dismiss"]'),
      inventory?.querySelector<HTMLButtonElement>(".software-detail-back"),
      inventory?.querySelector<HTMLElement>('tr[aria-selected="true"]'), softwareSearch.current,
    ];
    for (const node of candidates) {
      if (!node || node.matches(":disabled") || getComputedStyle(node).visibility === "hidden") continue;
      node.focus();
      if (document.activeElement === node) break;
    }
  }, [p.batching, p.scan]);
  function returnToList() {
    lastListFocus.current=null;
    const target=p.scanTarget ?? p.selected;
    returnRow.current=target ? p.appKey(target) : "";
    if (window.matchMedia?.("(max-width: 1020px)").matches) p.setSelected(null);
    p.onBack();
  }
  useLayoutEffect(()=>{
    if (!p.scan && returnRow.current!==null) {
      returnRow.current=null;
      softwareSearch.current?.focus();
    }
  },[p.scan]);
  const report = p.report;
  const projected = report && projectionOf(report);
  const liveReportApp = report && !projected ? findReportApp(report, p.apps, p.selected) : undefined;
  // A successful uninstall removes the app from the refreshed list and the
  // reducer clears `selected`. Keep the last resolved app for this exact
  // report so rescan/deep-check/lock-root keep working; never let a different
  // report inherit it. The cache is module-level because this page unmounts
  // when the user navigates to another nav entry — a component-local ref was
  // rebuilt empty on return, which dropped rescan and lock actions for a
  // report whose app had already left the list.
  const reportIdentity = report ? `${report.app_name}\u0000${report.app_key ?? ""}` : "";
  const reviewSession = report ? reviewSessionFor(report) : undefined;
  const reportApp =
    reviewSession?.target ?? liveReportApp ??
    (report && !projected ? cachedReportApp(reportIdentity) : undefined);
  const original = projected?.source ?? report;
  // The dry run contains no receipt on the wire. Only this in-memory report
  // can refer back to the originating uninstall. Never infer one by name.
  const reportReceipt = reviewSession?.receipt ??
    (original && "uninstall_review" in original ? original.uninstall_review : undefined);
  const reportReview = reportReceipt === undefined ? undefined : p.uninstallReviews.find(review =>
    review.receipt === reportReceipt && original?.app_key === p.appKey(review.app) &&
    (!reportApp || sameReviewApp(review.app, reportApp)));
  const blocked = original && "uninstall_ok" in original && (original.uninstall_status === "observing" ||
    original.uninstall_message.startsWith("vendor:") || original.reboot_pending || uninstallNeedsRestart(original.uninstall_message) ||
    (original.aborted && original.uninstall_status === "failed" && reportReceipt === undefined));
  const rescanTarget = projected?.hidden || blocked ? undefined : report && (reportReceipt !== undefined || shouldRescanAfterUninstall(report))
    ? reportReview && (canRescanReview(reportReview) || reportReview.rescan.phase === "scanning") ? reportReview.app : undefined
    : liveReportApp ?? reportApp;
  useEffect(() => {
    if (liveReportApp && reportIdentity) {
      cacheReportApp(reportIdentity, liveReportApp);
    }
  }, [liveReportApp, reportIdentity]);
  const { apps, appKey, uninstallReviews, selected, scanReviewReceipt } = p;
  const liveByKey = useMemo(() => {
    const byKey = new Map<string, InstalledApp>();
    if (uninstallReviews.length) {
      for (const app of apps) {
        const key = appKey(app);
        if (!byKey.has(key)) byKey.set(key, app);
      }
    }
    return byKey;
  }, [apps, appKey, uninstallReviews.length]);
  const { visibleReviews, names } = useMemo(() => {
    const visibleReviews = uninstallReviews.filter(review =>
      review !== reportReview &&
      (review.restart || review.rescan.phase !== "complete" || review.rescan.count > 0 ||
        (selected ? sameReviewApp(review.app, selected) : review.receipt !== undefined && scanReviewReceipt === review.receipt)));
    const names = new Map<string, number>();
    for (const {app} of visibleReviews) names.set(app.name, (names.get(app.name) ?? 0) + 1);
    return { visibleReviews, names };
  }, [uninstallReviews, reportReview, selected, scanReviewReceipt]);
  return (
    <>
      <SoftwareToolbar
        searchRef={softwareSearch}
        batchRef={batchToggle}
        stats={p.loading || p.inventoryIncomplete ? undefined : p.categoryStats ?? p.checkup}
        onShowOverview={!p.busy && !p.scan ? () => p.setCheckupOpen(true) : undefined}
        onClearFilter={p.smartFiltered ? () => p.onCategory("all") : undefined}
        compact={Boolean(p.scan)}
        batchMode={batchMode}
        onToggleBatch={!p.scan && !p.busy && !p.batching ? () => {
          if (batchMode) p.setMulti(new Set());
          setSelecting(!batchMode);
        } : undefined}
        onOpenMonitor={!p.scan && !p.busy ? p.onOpenMonitor : undefined}
        onInspectFolder={!p.scan && !p.busy ? p.onInspectFolder : undefined}
        onOpenRadar={!p.scan && !p.busy ? p.onOpenRadar : undefined}
        onShowInspector={!p.scan && !p.busy ? p.onShowInspector : undefined}
        onShowInventory={!p.scan && !p.busy ? p.onShowInventory : undefined}
        q={p.q}
        category={p.category}
        sortCol={p.sortCol}
        sortDesc={p.sortDesc}
        sortBy={p.sortBy}
        estimating={p.estimating}
        scanning={p.scanning}
        aiEnabled={p.aiEnabled}
        smartFilterOpen={smartFilterOpen}
        filterId={filterId} filterRef={filterButton}
        onQuery={p.onQuery}
        onCategory={p.onCategory}
        onStopEstimate={p.onStopEstimate}
        onOpenAi={p.onOpenAi}
        onToggleSmartFilter={() => setFilterMode(smartFilterOpen ? "closed" : "checking")}
      />
      {smartFilterOpen && (
        <div className="software-filter-panel" data-filter-state={filterMode} id={filterId} ref={filterPanel}
          onKeyDown={event=>{
            if (event.key!=="Escape" || event.defaultPrevented || event.nativeEvent.isComposing) return;
            event.stopPropagation();
            setFilterMode("closed");
            filterButton.current?.focus();
          }}>
          {filterMode === "checking" ? <span role="status">{L.filterChecking}</span> :
            filterMode === "setup" || filterMode === "error" ? (
              <div className="filter-setup">
                <div role="status">
                  <strong>{filterMode === "error" ? L.filterConfigError : L.filterSetup}</strong>
                  <div>{L.filterSetupHint}</div>
                </div>
                <button style={css.btn} onClick={() => {
                  setFilterMode("closed");
                  p.onOpenAi();
                }}>{L.aiSettings}</button>
                <button style={css.btnGhost} onClick={() => setFilterMode("local")}>{L.filterLocal}</button>
              </div>
            ) : <CopilotPanel
              apps={p.apps}
              inventory={p.inventory}
              aiEnabled={filterMode === "model"}
              recipient={recipient}
              sampleApps={p.filtered}
              onLocal={() => setFilterMode("local")}
              onApplyFilter={p.onCopilotApplyFilter}
              onAnalyze={(app) => p.listAnalyze(app)}
            />}
        </div>
      )}
      {p.uninstallStage !== "idle" && <UninstallStageBar stage={p.uninstallStage} />}
      <PendingUninstallReviews {...p.reviewNavigation} onEmptyFocus={() => softwareSearch.current?.focus()} compact rules={p.ignoreRules} busy={p.busy || Boolean(p.uninstallingKey)} onGoOrphans={p.onGoOrphans} />
      {visibleReviews.length > 0 && (
        <section aria-label={L.uninstallReviewList} style={{ ...css.card, maxHeight: 224, overflowY: "auto", padding: 12, marginBottom: 10, lineHeight: 1.6 }}>
          {visibleReviews.map(review => {
            const waiting = !!review.restart || review.rescan.phase === "reboot";
            const live = liveByKey.get(appKey(review.app));
            const replaced = !!live && !sameReviewApp(live, review.app);
            const name = prettyAppName(review.app.name, review.app.source);
            const label = (names.get(review.app.name) ?? 0) > 1
              ? [name, review.app.version, review.app.install_location || review.app.source].filter(Boolean).join(" · ") : name;
            const alreadyVisible = review.receipt === p.scanReviewReceipt && review.rescan.phase === "complete";
            const retry = !replaced && canRescanReview(review) && !alreadyVisible &&
              (review.rescan.phase !== "complete" || review.rescan.count > 0);
            return (
              <div key={p.appKey(review.app)} style={{ marginBottom: 8 }}>
                <div role="status">
                  <strong>{waiting ? L.uninstallAwaitRestart : L.uninstallOk} · {label}</strong>
                  {review.restart && <div style={{ color: "var(--warn-ink)" }}>
                    {review.restart === "before_verification" ? L.backendUninstallRebootBeforeVerify : L.backendRebootRequired}
                  </div>}
                  {(!waiting || review.rescan.phase === "reboot") && <div style={{ color: "var(--muted)" }}>
                    {replaced && !waiting ? L.uninstallReviewInstalled : uninstallRescanText(L, review.rescan, false)}
                  </div>}
                </div>
                {retry && <button type="button" style={{ ...css.btnGhost, marginTop: 4 }}
                  disabled={p.busy || !!p.uninstallingKey}
                  aria-label={`${L.reportRescanApp} · ${label}`}
                  onClick={() => p.listAnalyze(review.app, { fromUninstall: true, uninstallReview: review.receipt })}>
                  {L.reportRescanApp}
                </button>}
              </div>
            );
          })}
        </section>
      )}

      {p.selected && !p.scan && !p.detailPanel && (
        <SelectedAppCard
          selected={p.selected}
          showDetail={p.showDetail}
          onToggleDetail={p.onToggleDetail}
        />
      )}

      {p.error && <ErrorBanner error={p.error} onDismiss={() => p.setError(null)} />}

      {p.scan?.degraded && p.scan.degraded.length > 0 && (
        <div
          role="status"
          style={{ ...css.card, padding: "8px 12px", marginBottom: 10, color: "var(--warn-ink)", fontSize: 12 }}
        >
          {p.scan.degraded.map((code) => (
            <div key={code}>{degradedText(code)}</div>
          ))}
        </div>
      )}

      {p.scan && p.ignoreSuggestions.length > 0 && (
        <IgnoreSuggestBar
          suggestions={p.ignoreSuggestions}
          expected={p.ignoreRules}
          onApplied={p.onIgnoreApplied}
          onDismiss={p.onDismissIgnore}
        />
      )}

      {p.scan && (
        <ScanActionsBar
          scan={p.scan}
          scanning={p.scanning}
          dryRunning={p.dryRunning}
          residualFromUninstall={p.residualFromUninstall}
          canRunOfficial={(p.scanTarget ?? p.selected)?.source !== "Monitor" && (p.scanTarget ?? p.selected)?.source !== "Orphan"}
          useOfficial={p.useOfficial}
          aiEnabled={p.aiEnabled}
          aiBusy={p.aiBusy}
          selectedPaths={p.selectedPaths}
          busy={p.busy}
          onBack={returnToList}
          onUseOfficial={p.setUseOfficial}
          onDryRun={p.onDryRun}
          onCleanup={p.onCleanup}
          onCancelCleanup={p.onCancelCleanup}
          onAiExplain={p.onAiExplain}
          onAiRisk={p.onAiRisk}
          riskBusy={p.riskBusy}
          aiRecipient={p.aiRecipient}
          aiExplainCount={p.aiExplainCount}
          onOpenSettings={p.onOpenSettings}
          aiNote={p.aiSummaryNote}
        />
      )}

      {p.scan && p.previewStale && (
        <p role="status" className="scan-plan-stale">{L.cleanupPreviewStale}</p>
      )}

      {p.aiRisk && p.scan && (
        <AiRiskBanner risk={p.aiRisk} onDismiss={() => p.setAiRisk(null)} />
      )}

      {report && (
        <ReportPanel
          report={report}
          aiEnabled={p.aiEnabled}
          aiReportBusy={p.aiReportBusy}
          aiRecipient={p.aiRecipient}
          aiReportAvailable={p.aiReportAvailable}
          aiReportError={p.aiReportError}
          aiReportNote={p.aiReportNote}
          residualScan={reportReview?.rescan}
          residualRestart={reportReview?.restart}
          onRescan={
            rescanTarget
              ? () => p.listAnalyze(rescanTarget, {
                  afterCleanup: !!reportReview,
                  ...(reportReview && { uninstallReview: reportReview.receipt }),
                  keepReport: true,
                  reviewSession,
                })
              : undefined
          }
          rescanBusy={p.busy || !!p.uninstallingKey}
          deepCheckApp={reportApp ? { name: reportApp.name } : report ? { name: report.app_name } : null}
          appInstallLocation={reportApp?.install_location}
          allowElevatedRestart={!!reportApp && !reportApp.source.toUpperCase().startsWith("HKCU")}
          onDismiss={() => p.setReport(null)}
          onRegenerate={p.onRegenerateAiReport}
        />
      )}

      {p.checkupOpen && (
        <CheckupPanel
          stats={p.loading || p.inventoryIncomplete ? null : p.checkup}
          orphanScanning={p.checkupOrphanBusy}
          scanStatus={p.checkupScanStatus}
          orphanCount={p.checkupOrphanCount}
          orphanCompleteness={p.checkupOrphanCompleteness}
          onClose={() => p.setCheckupOpen(false)}
          onOrphanScan={p.checkupOrphanScan}
          onOpenOrphans={p.onGoOrphans}
        />
      )}

      {p.batching && p.batchTotal > 0 && (
        <BatchProgress index={p.batchIndex} total={p.batchTotal} current={p.batchCurrent} onCancel={p.cancelBatch} />
      )}

      {!p.batching && !p.showBatchSummary && p.batchResults?.length > 0 && (
        <button type="button" style={{...css.btnGhost, alignSelf: "flex-start"}} onClick={() => p.setShowBatchSummary(true)}>
          {L.batchOpen} · {p.batchResults.length}
        </button>
      )}
      {!p.batching && p.showBatchSummary && p.batchResults.length > 0 && (
        <BatchSummaryPanel
          results={p.batchResults}
          summaryRef={summaryRef}
          onAttempt={kind => { restoreBatch.current = kind; }}
          rules={p.ignoreRules}
          actions={p.batchActions}
          launch={p.batchLaunch}
          onRetryFailed={p.retryFailedBatch}
          onDismiss={() => p.setShowBatchSummary(false)}
        />
      )}

      {p.scan ? (
        <div className="software-analysis">
          <ScanLeftoversView
            scan={p.scan}
            scanning={p.scanning}
            selectedPaths={p.selectedPaths}
            evidence={p.evidence}
            aiNotes={p.aiNotes}
            orphanLabel={L.orphanScan}
            kindFilter={p.kindFilter}
            filterApp={p.selected}
            onClearKindFilter={() => p.setKindFilter(null)}
            riskFilter={p.riskFilter}
            onSelectSafe={() => {
              p.setSelectedPaths(
                new Set(p.scan!.items.filter(defaultSelectable).map(cleanupItemKey)),
              );
              p.setKindFilter(null);
              p.setRiskFilter(null);
            }}
            onShowConfirm={() => {
              p.setKindFilter(null);
              p.setRiskFilter(p.riskFilter === "confirm" ? null : "confirm");
            }}
            onShowKeep={() => {
              p.setKindFilter(null);
              p.setRiskFilter(p.riskFilter === "keep" ? null : "keep");
            }}
            onTogglePath={(path) =>
              p.setSelectedPaths((s) => {
                const n = new Set(s);
                if (n.has(path)) n.delete(path);
                else n.add(path);
                return n;
              })
            }
            onEvidence={p.setEvidence}
            onSelectVisible={(paths, selected) => p.setSelectedPaths(previous => {
              const next = new Set(previous);
              for (const path of paths) { if (selected) next.add(path); else next.delete(path); }
              return next;
            })}
          />
          {p.selected && p.scan && scanMatchesApp(p.scan, p.selected) && p.detailPanel}
        </div>
      ) : (
        <div className="software-inventory" ref={inventoryRef} data-detail-open={hasInventoryDetail || undefined}>
          <div
            className="software-inventory-list"
            style={{
              ...css.card,
              flex: 1,
              minWidth: 0,
              minHeight: 0,
              display: "flex",
              flexDirection: "column",
            }}
          >
            {p.inventoryIncomplete && (
              <div style={{ display: "flex", gap: 12, alignItems: "center", justifyContent: "space-between", padding: "10px 12px", color: "var(--warn-ink)" }}>
                <span role="status">{p.apps.length ? L.appInventoryPartial : L.appInventoryUnreadable}</span>
                {p.refreshInventory && (
                  <button
                    type="button"
                    style={css.btnSm}
                    disabled={inventoryRefreshing}
                    onClick={() => {
                      setInventoryRefreshing(true);
                      void p.refreshInventory?.().finally(() => setInventoryRefreshing(false));
                    }}
                  >
                    {inventoryRefreshing ? L.loadingGeneric : L.retry}
                  </button>
                )}
              </div>
            )}
            {(!p.inventoryIncomplete || p.apps.length > 0) && <SoftwareListTable
              batchMode={batchMode}
              returnRow={returnRow}
              focusSearch={()=>softwareSearch.current?.focus()}
              filtered={p.filtered}
              allApps={p.apps}
              loading={p.loading}
              q={p.q}
              category={p.category}
              onResetSearch={() => {
                p.onQuery("");
                p.onCategory("all");
                softwareSearch.current?.focus();
              }}
              sortCol={p.sortCol}
              sortDesc={p.sortDesc}
              selected={p.selected}
              multi={p.multi}
              uninstallingKey={p.uninstallingKey}
              appKey={p.appKey}
              sizeOf={p.sizeOf}
              sortBy={p.sortBy}
              selectApp={app => {
                if (document.activeElement instanceof HTMLElement && inventoryRef.current?.contains(document.activeElement)) {
                  lastListFocus.current = document.activeElement;
                }
                p.selectApp(app);
              }}
              startUninstall={p.listStartUninstall}
              analyze={p.listAnalyze}
              forceClean={p.listForceClean}
              doIgnoreApp={p.listIgnoreApp}
              doIgnorePublisher={p.listIgnorePublisher}
              toggleMulti={p.toggleMulti}
              setSelected={p.setSelected}
            />}
            {!p.batching && p.multi.size > 0 && !p.scan && (
              <BatchActionBar
                returnFocus={() => (batchToggle.current ?? softwareSearch.current)?.focus()}
                apps={p.apps} filtered={p.filtered} multi={p.multi} onRemove={p.toggleMulti}
                blocked={p.loading || p.busy || !!p.inventoryIncomplete}
                batching={p.batching}
                onCancelOrClear={() => { setSelecting(false); p.setMulti(new Set<string>()); }}
                onStart={includeOutside=>{
                  restoreBatch.current="start";
                  p.batchCleanup(includeOutside);
                }}
              />
            )}
          </div>
          {p.selected ? p.detailPanel : null}
        </div>
      )}
    </>
  );
});
