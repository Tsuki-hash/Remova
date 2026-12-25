import { useMemo } from "react";
import type { ReactNode } from "react";
import type {
  CleanupReport,
  FullCleanupReport,
  IgnoreSuggestion,
  InstalledApp,
  ScanCompleteness,
  ScanResult,
} from "../types";
import type { CategoryId, SortCol, SortSoftware } from "../lib/categories";
import type { LinkedBucketId } from "../lib/linkedItems";
import type { UninstallStage } from "../components/UninstallStageBar";
import type { BatchActions, BatchItemResult, Launcher } from "../components/BatchPanels";
import type { SoftwarePageProps } from "../components/SoftwarePage";
import type { Strings } from "../i18n";
import { appKey } from "../lib/appKey";

/** Domain slices App passes into the software controller. */
export type SoftwareControllerInput = {
  apps: InstalledApp[];
  inventory?: InstalledApp[];
  filtered: InstalledApp[];
  loading: boolean;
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
  toggleMulti: (key: string) => void;
  listStartUninstall: (a: InstalledApp) => void;
  listAnalyze: SoftwarePageProps["listAnalyze"];
  listForceClean: (a: InstalledApp) => void;
  listIgnoreApp: (a: InstalledApp) => void;
  listIgnorePublisher: (a: InstalledApp) => void;
  estimating: boolean;
  scanning: boolean;
  aiEnabled: boolean;
  uninstallStage: UninstallStage;
  showDetail: boolean;
  scan: ScanResult | null;
  selectedPaths: Set<string>;
  evidence: string | null;
  setEvidence: (v: string | null) => void;
  setSelectedPaths: SoftwarePageProps["setSelectedPaths"];
  ignoreSuggestions: IgnoreSuggestion[];
  residualFromUninstall: boolean;
  ignoreRules?: SoftwarePageProps["ignoreRules"];
  uninstallReviews: SoftwarePageProps["uninstallReviews"];
  scanReviewReceipt?: number;
  useOfficial: boolean;
  aiBusy: boolean;
  aiRisk: string | null;
  setAiRisk: (v: string | null) => void;
  aiNotes: Record<string, string>;
  aiSummaryNote: string | null;
  dryRunning: boolean;
  cleaning: boolean;
  canCancelCleanup: boolean;
  forceBusy: boolean;
  batching: boolean;
  cancelCleanup: () => void;
  error: string | null;
  report: CleanupReport | FullCleanupReport | null;
  aiReportBusy: boolean;
  aiReportNote: string | null;
  setAiReportBusy: (v: boolean) => void;
  setAiReportNote: (v: string | null) => void;
  checkup: { total: number; large: number; recent: number };
  checkupOpen: boolean;
  checkupOrphanCount: number | null;
  checkupOrphanCompleteness: ScanCompleteness | null;
  checkupOrphanBusy: boolean;
  checkupScanStatus?: ReactNode;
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
  kindFilter: LinkedBucketId | null;
  setKindFilter: (v: LinkedBucketId | null) => void;
  riskFilter: "confirm" | "keep" | null;
  setRiskFilter: (v: "confirm" | "keep" | null) => void;
  detailPanel: ReactNode;
 // domain action bags
  core: {
    setSelected: (a: InstalledApp | null) => void;
    setMulti: SoftwarePageProps["setMulti"];
    setIgnorePub: (v: string[]) => void;
    setIgnorePaths: (v:string[])=>void;
    setIgnoreName: (v: string[]) => void;
    setUseOfficial: (v: boolean) => void;
    setError: (e: string | null) => void;
    setReport: (r: CleanupReport | FullCleanupReport | null) => void;
  };
  residualActions: {
    clearIgnoreSuggestions: () => void;
  };
  shell: {
    setCheckupOpen: (v: boolean) => void;
  };
  shellActions: {
    toggleDetail: () => void;
    closeCheckup: () => void;
  };
  setCategory: (id: CategoryId) => void;
  stopSizeEstimate: () => Promise<void>;
  goNav: (n: "more" | "orphans") => void;
  openAiSettings: () => void;
  closePreview: () => void;
  dryRun: () => Promise<void>;
  handleCleanupConfirm: () => Promise<void> | void;
  runAiExplain: () => Promise<void> | void;
  runAiReport: () => Promise<void>;
  runAiRisk?: () => Promise<void>;
  riskBusy?: boolean;
  checkupOrphanScan: () => void;
  batchCleanup: (includeOutside?: boolean) => Promise<void>;
  setQ: (v: string) => void;
  setCopilotList: (l: InstalledApp[] | null) => void;
  setCategoryState: (id: CategoryId) => void;
  L: Strings;
};

/** Memoized SoftwarePage props — single controller for React.memo. */
export function useSoftwareController(input: SoftwareControllerInput): SoftwarePageProps {
  const {
    core,
    residualActions,
    shell,
    shellActions,
    L,
  } = input;

  return useMemo(
    () =>
      ({
        apps: input.apps,
        inventory: input.inventory,
        filtered: input.filtered,
        loading: input.loading,
        q: input.q,
        category: input.category,
        sortCol: input.sortCol,
        sortDesc: input.sortDesc,
        selected: input.selected,
        scanTarget: input.scanTarget,
        multi: input.multi,
        uninstallingKey: input.uninstallingKey,
        sizeOf: input.sizeOf,
        sortBy: input.sortBy,
        selectApp: input.selectApp,
        setSelected: core.setSelected,
        toggleMulti: input.toggleMulti,
        listStartUninstall: input.listStartUninstall,
        listAnalyze: input.listAnalyze,
        listForceClean: input.listForceClean,
        listIgnoreApp: input.listIgnoreApp,
        listIgnorePublisher: input.listIgnorePublisher,
        appKey,
        setMulti: core.setMulti,
        estimating: input.estimating,
        scanning: input.scanning,
        aiEnabled: input.aiEnabled,
        uninstallStage: input.uninstallStage,
        showDetail: input.showDetail,
        onToggleDetail: shellActions.toggleDetail,
        onQuery: (v: string) => {
          input.setQ(v);
          input.setCopilotList(null);
        },
        onCategory: input.setCategory,
        onStopEstimate: () => void input.stopSizeEstimate(),
        onOpenAi: input.openAiSettings,
        scan: input.scan,
        selectedPaths: input.selectedPaths,
        evidence: input.evidence,
        setEvidence: input.setEvidence,
        setSelectedPaths: input.setSelectedPaths,
        ignoreSuggestions: input.ignoreSuggestions,
        onIgnoreApplied: (pubs: string[], names: string[], paths:string[]) => {
          core.setIgnorePub(pubs);
          core.setIgnoreName(names);
          core.setIgnorePaths(paths);
          residualActions.clearIgnoreSuggestions();
        },
        onDismissIgnore: () => residualActions.clearIgnoreSuggestions(),
        residualFromUninstall: input.residualFromUninstall,
        ignoreRules: input.ignoreRules,
        uninstallReviews: input.uninstallReviews,
        scanReviewReceipt: input.scanReviewReceipt,
        useOfficial: input.useOfficial,
        setUseOfficial: core.setUseOfficial,
        aiBusy: input.aiBusy,
        aiRisk: input.aiRisk,
        setAiRisk: input.setAiRisk,
        aiNotes: input.aiNotes,
        aiSummaryNote: input.aiSummaryNote,
        dryRunning: input.dryRunning,
        busy: input.dryRunning || input.cleaning || input.forceBusy || input.batching || input.scanning,
        onBack: input.closePreview,
        onDryRun: () => void input.dryRun(),
        onCleanup: () => void input.handleCleanupConfirm(),
        onCancelCleanup: input.canCancelCleanup ? input.cancelCleanup : undefined,
        riskBusy: input.riskBusy,
        onAiRisk: () => void input.runAiRisk?.(),
        onAiExplain: () => void input.runAiExplain(),
        onRegenerateAiReport: () => void input.runAiReport(),
        error: input.error,
        setError: core.setError,
        report: input.report,
        setReport: core.setReport,
        aiReportBusy: input.aiReportBusy,
        aiReportNote: input.aiReportNote,
        setAiReportBusy: input.setAiReportBusy,
        setAiReportNote: input.setAiReportNote,
        checkup: input.checkup,
        checkupOpen: input.checkupOpen,
        setCheckupOpen: shell.setCheckupOpen,
        checkupOrphanCount: input.checkupOrphanCount,
        checkupOrphanCompleteness: input.checkupOrphanCompleteness,
        checkupOrphanBusy: input.checkupOrphanBusy,
        checkupScanStatus: input.checkupScanStatus,
        checkupOrphanScan: input.checkupOrphanScan,
        onGoOrphans: () => {
          shellActions.closeCheckup();
          input.goNav("orphans");
        },
        batching: input.batching,
        batchIndex: input.batchIndex,
        batchTotal: input.batchTotal,
        batchCurrent: input.batchCurrent,
        batchResults: input.batchResults,
        batchActions: input.batchActions,
        batchLaunch: input.batchLaunch,
        showBatchSummary: input.showBatchSummary,
        setShowBatchSummary: input.setShowBatchSummary,
        retryFailedBatch: input.retryFailedBatch,
        cancelBatch: input.cancelBatch,
        batchCleanup: (includeOutside = false) => void input.batchCleanup(includeOutside),
        kindFilter: input.kindFilter,
        setKindFilter: input.setKindFilter,
        riskFilter: input.riskFilter,
        setRiskFilter: input.setRiskFilter,
        detailPanel: input.detailPanel,
        onOpenSettings: () => input.goNav("more"),
        onCopilotApplyFilter: (list: InstalledApp[]) => {
          input.setCopilotList(list);
          input.setQ("");
          input.setCategoryState("all");
        },
      }) satisfies SoftwarePageProps,
 // eslint-disable-next-line react-hooks/exhaustive-deps
    [
      input.apps,
      input.inventory,
      input.filtered,
      input.loading,
      input.q,
      input.category,
      input.sortCol,
      input.sortDesc,
      input.selected,
      input.scanTarget,
      input.multi,
      input.uninstallingKey,
      input.sizeOf,
      input.sortBy,
      input.selectApp,
      input.toggleMulti,
      input.listStartUninstall,
      input.listAnalyze,
      input.listForceClean,
      input.listIgnoreApp,
      input.listIgnorePublisher,
      input.estimating,
      input.scanning,
      // `busy` above is `dryRunning || forceBusy || batching || scanning ||
      // aiBusy`. `forceBusy` was read but not declared, so setting it returned the
      // memoized object unchanged: `SoftwarePage`'s own `memo` bailed out and the
      // cleanup / dry-run / "skip official uninstall" controls stayed live for the
      // whole in-flight `api.analyze` + `api.fullCleanup`. `busyRef` protected the
      // data, so this was a UI-truth defect, not a double-cleanup.
      input.forceBusy,
      input.batching,
      input.runAiReport,
      input.runAiRisk,
      input.riskBusy,
      input.aiEnabled,
      input.uninstallStage,
      input.showDetail,
      input.scan,
      input.selectedPaths,
      input.evidence,
      input.setEvidence,
      input.setSelectedPaths,
      input.ignoreSuggestions,
      input.residualFromUninstall,
      input.ignoreRules,
      input.uninstallReviews,
      input.scanReviewReceipt,
      input.useOfficial,
      input.aiBusy,
      input.aiRisk,
      input.setAiRisk,
      input.aiNotes,
      input.aiSummaryNote,
      input.dryRunning,
      input.cleaning,
      input.canCancelCleanup,
      input.batching,
      input.error,
      input.report,
      input.aiReportBusy,
      input.aiReportNote,
      input.setAiReportBusy,
      input.setAiReportNote,
      input.checkup,
      input.checkupOpen,
      input.checkupOrphanCount,
      input.checkupOrphanCompleteness,
      input.checkupOrphanBusy,
      input.checkupScanStatus,
      input.batchIndex,
      input.batchTotal,
      input.batchCurrent,
      input.batchResults,
      input.batchActions,
      input.batchLaunch,
      input.showBatchSummary,
      input.setShowBatchSummary,
      input.retryFailedBatch,
      input.cancelBatch,
      input.cancelCleanup,
      input.kindFilter,
      input.setKindFilter,
      input.riskFilter,
      input.setRiskFilter,
      input.detailPanel,
      core,
      residualActions,
      shell,
      shellActions,
      input.setCategory,
      input.stopSizeEstimate,
      input.goNav,
      input.openAiSettings,
      input.closePreview,
      input.dryRun,
      input.handleCleanupConfirm,
      input.runAiExplain,
      input.checkupOrphanScan,
      input.batchCleanup,
      input.setQ,
      input.setCopilotList,
      input.setCategoryState,
      L,
    ],
  );
}

export type { SoftwarePageProps };
