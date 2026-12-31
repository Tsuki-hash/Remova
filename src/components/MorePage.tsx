import { currentLang, t } from "../i18n";
import { useEffect, useImperativeHandle, useLayoutEffect, useRef, useState, type ReactNode, type Ref } from "react";
import { ReportPanel } from "./ReportPanel";
import { ActiveTool, TaskIntro } from "./ToolPage";
import { useBackupSessionRequest, clearBackupSessionRequest } from "../lib/backupSessionNavigation";
import { HistoryPanel } from "./HistoryPanel";
import { RestorePanel } from "./RestorePanel";
import { MonitorPanel } from "./MonitorPanel";
import { AiSettingsPanel } from "./AiSettingsPanel";
import { WhitelistPanel } from "./WhitelistPanel";
import { ScopedScanPanel } from "./ScopedScanPanel";
import { BrokenInstallsPanel } from "./BrokenInstallsPanel";
import { FirewallRulesPanel } from "./FirewallRulesPanel";
import { DiskRadarPanel, type RadarInspectHandler } from "./DiskRadarPanel";
import { api, type IgnoreLists, type MonitorDiff } from "../lib/api";
import { formatError } from "../lib/format";
import { toast } from "../lib/toast";
import { ReportLink, type ActiveReport } from "./ReportLink";
import { readRestart } from "../lib/activityReads";
import { pendingRevision, usePendingScope } from "../lib/pendingSources";
import { getConfirm, requestConfirm } from "../lib/confirm";
import { cssStyles as css } from "../styles";
import type { CloseMode } from "../lib/closeMode";
import type { FullCleanupReport, InstalledApp } from "../types";
import { ToolCard, type ToolItem } from "./MoreToolCard";
import { ToolDirectory, type Shortcut } from "./ToolDirectory";
import { ToolGlyph } from "./ToolIcons";
import type { DiskUsage } from "../lib/api";
import type { ThemePreference } from "../lib/theme";
import "./TaskHub.css";
import { DiskOverviewPanel } from "./DiskOverviewPanel";
import { CliGlobalsPanel } from "./CliGlobalsPanel";
import { MigratePanel } from "./MigratePanel";
import { TracesPanel } from "./TracesPanel";
import { VectorsPanel } from "./AuditPanels";
import { ToolchainPanel } from "./ToolchainPanel";
import { Section } from "./MoreSection";
import { useMoreHistory } from "../hooks/useMoreHistory";
import { diagnostic, publishDiagnostic } from "../hooks/useDiagnostic";
import { useOpenLocation } from "../hooks/useOpenLocation";
import type { useMoreRestore } from "../hooks/useMoreRestore";
import { useMoreTools } from "../hooks/useMoreTools";
import { loadNav, saveLaunchPage, type LaunchPage } from "../lib/theme";

declare const __APP_VERSION__: string;

export type MorePageHandle = { returnToRoot: () => void };
// A native repair can outlive the current toolbox mount.
let repairingGate: Promise<boolean> | undefined;
function repairGate() {
  repairingGate ??= api.clearCorruptRebootGate().finally(() => { repairingGate = undefined; });
  return repairingGate;
}

type RecordTool = "history" | "restore" | "pending" | "report";
export type ToolboxRequest = { tool: "ai" | "diskoverview" | RecordTool | "monitor" | "migrate"; migration?: { source: string; target: string } };

export function MorePage({
  ref,
  settingsOnly = false,
  area = settingsOnly ? "settings" : "more",
  handleBackupRequests = true,
  activeReport, pendingContent, batchContent,
  drive, onHistory, onShortcut, focusSearch, onSearchFocused,
  theme, onTheme, onLanguage, admin, onElevate, onPreviewLaunch, batchCount,
  restore: rest,
  selected,
  toolRequest,
  onToolRequestHandled,
  monitoring,
  monitorRecovery,
  onDiscardMonitorRecovery,
  monitorSnapshotBusy,
  monitorDiff,
  lastReport,
  closeMode,
  onCloseModeChange,
  onIgnorePublisher,
  onToggleMonitor,
  onMonitorToCleanup,
  onDismissMonitor,
  onExportReport,
  onError,
  onCheckUpdate,
  checkingUpdate,
  onReopenOnboarding, onStartGuide, onOpenRecord,
  onGoSoftware,
  onInspectFolder,
  onLastReport,
  onAiEnabledChange,
  onIgnoreListsChange,
  readInventory,
  ignoredNames,
}: {
  ref?: Ref<MorePageHandle>;
  settingsOnly?: boolean;
  handleBackupRequests?: boolean;
  pendingContent?: ReactNode;
  batchContent?: (onDismiss: () => void) => ReactNode;
  area?: "more" | "settings" | "records" | "space";
  drive?: DiskUsage | null;
  onHistory?: () => void;
  onShortcut?: (task: Shortcut) => void;
  focusSearch?: number;
  onSearchFocused?: () => void;
  theme?: ThemePreference;
  onTheme?: (theme: ThemePreference) => void;
  onLanguage?: () => void;
  admin?: boolean | null;
  onElevate?: () => void;
  onPreviewLaunch?: (nav: LaunchPage) => void;
  batchCount?: number;
  restore: ReturnType<typeof useMoreRestore>;
  selected: InstalledApp | null;
  toolRequest?: ToolboxRequest | null;
  onToolRequestHandled?: (request: ToolboxRequest) => void;
  monitoring: boolean;
  monitorRecovery?: "recovered" | "unavailable" | null;
  onDiscardMonitorRecovery?: () => void;
  monitorSnapshotBusy?: boolean;
  monitorDiff: MonitorDiff | null;
  lastReport: FullCleanupReport | null;
  closeMode: CloseMode | null;
  onCloseModeChange: (m: CloseMode) => void;
  onIgnorePublisher: () => Promise<IgnoreLists | undefined>;
  onToggleMonitor: (trialName?: string) => void;
  onMonitorToCleanup: () => void;
  onDismissMonitor: () => void;
  onExportReport: () => void;
  onError: (msg: string) => void;
  onCheckUpdate: () => void;
  checkingUpdate?: boolean;
  onReopenOnboarding?: () => void;
  onStartGuide?: () => void;
  activeReport?: ActiveReport;
  onOpenRecord?: (tool: RecordTool) => void;
  onGoSoftware: () => void;
  onInspectFolder?: RadarInspectHandler;
  onLastReport?: (r: FullCleanupReport) => void;
  onAiEnabledChange?: (enabled: boolean, config: import("../types").AiConfigView) => void;
  readInventory?: () => Promise<import("../types").InstalledAppsSnapshot | undefined>;
  ignoredNames?: readonly string[] | null;
  onIgnoreListsChange?: (lists: IgnoreLists) => void;
}) {
  const L = t();
  const records = area === "records";
  const spaceOnly = area === "space";
  const restoreArea = records ? "records" : "more";
  const resumeRestore = rest.openRestore && (rest.restoreBusy || rest.restoreArea === restoreArea);
  const tools = useMoreTools({ selected, onGoSoftware, initialTool: !settingsOnly && !spaceOnly && resumeRestore ? "restore" : null });
  const hist = useMoreHistory(onError, ignoredNames);
  const [rebootGate, setRebootGate] = useState("clear");
  const [checkingGate,setCheckingGate] = useState(false);
  const gateRead = useRef(0);
  const pendingScope = usePendingScope();
  const repairing = useRef(false);
  const [settingsTab, setSettingsTab] = useState<"general" | "cleanup" | "help" | "guide">("general");
  const [launchPage, setLaunchPage] = useState(loadNav);
  // A triage row can hand its path straight to the migration tool; opening
  // the card directly starts from a clean form instead.
  const [migrationRequest, setMigrationRequest] = useState(0);
  const [migrateSeed, setMigrateSeed] = useState("");
  const [migrateTarget, setMigrateTarget] = useState("");
  const [migrateFromOverview, setMigrateFromOverview] = useState<"regen" | "diskoverview" | null>(null);
  // True when the user picked one specific pair (pending row or triage row).
  // A migration running on another pair must then not take the panel over.
  const [migrateExplicit, setMigrateExplicit] = useState(false);
  async function readGate(request: number, fresh = false) {
    // The repair itself publishes a change. It owns the subsequent read;
    // if another write completes during that read, discard its old result.
    while (request === gateRead.current) {
      const revision = pendingRevision();
      const state = await readRestart(fresh).catch(() => "unknown" as const);
      if (request !== gateRead.current) break;
      if (revision !== pendingRevision()) continue;
      setRebootGate(state);
      return state;
    }
    return "unknown";
  }
  useEffect(() => {
    const generation = gateRead;
    return () => { generation.current++; };
  }, [settingsOnly, records]);
  useEffect(() => {
    if (settingsOnly || records || repairing.current) return;
    const request = ++gateRead.current;
    if (repairingGate) void repairingGate.then(() => readGate(request), () => readGate(request));
    else void readGate(request);
  }, [settingsOnly, records, pendingScope]);
  const resetRebootGate = async () => {
    if (repairing.current) return;
    repairing.current = true;
    setCheckingGate(true);
    const request = ++gateRead.current;
    try {
      const archived = await repairGate();
      const state = await readGate(request);
      if (request === gateRead.current && state === "clear")
        toast.success(archived ? t().rebootGateCorruptResetDone : t().rebootGateClear);
    } catch (e) {
      const state = await readGate(request);
      if (request !== gateRead.current) return;
      const code = e instanceof Error ? e.message : String(e);
      if (code !== "reboot:gate_not_corrupt") publishDiagnostic(onError, diagnostic(e));
      else if (state === "clear") toast.info(t().rebootGateClear);
    } finally {
      repairing.current = false;
      setCheckingGate(false);
    }
  };
  const requestedBackup = useBackupSessionRequest();
  const handledBackup = useRef(0);
  const { loadRestore, restoreBusy, restoreLoading } = rest;
  const { openFromTrigger } = tools;
  const searchRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (!handleBackupRequests || settingsOnly || spaceOnly || !requestedBackup || handledBackup.current === requestedBackup.id || restoreBusy || restoreLoading) return;
    handledBackup.current = requestedBackup.id;
    // A backup opened from another page has no card opener in this toolbox.
    openFromTrigger("restore", { opener: searchRef.current });
    // The restore panel now owns retries. Do not replay the navigation on
    // remount if the user leaves before this inventory read finishes.
    void loadRestore(requestedBackup.name, restoreArea);
    clearBackupSessionRequest(requestedBackup.id);
  }, [settingsOnly, spaceOnly, handleBackupRequests, requestedBackup, restoreArea, loadRestore, openFromTrigger, restoreBusy, restoreLoading]);
  const openTool = tools.openTool;
  const { open: openBackup } = useOpenLocation(
    openTool === "restore" ? rest.sessions : null, onError,
    reason => t().restoreOpenFolderFailed + " " + reason,
  );
  // Migration retains the previous view for Back. A fresh tool selection
  // always owns its own scope, including when opened from the expanded catalog.
  const diskView = openTool === "migrate" ? migrateFromOverview : openTool;
  const handledTool = useRef<ToolboxRequest | null>(null);
  const { loadHistory, closeHistory, historyMutating } = hist;
  const closeRestore = rest.closeRestore;
  // Catalog actions and direct backup requests also replace the active view.
  // Invalidate its reads before the next panel can publish a message.
  useLayoutEffect(() => openTool === "history" ? closeHistory : undefined, [openTool, closeHistory]);
  useEffect(() => {
    if (!toolRequest || settingsOnly !== (toolRequest.tool === "ai") || handledTool.current === toolRequest ||
        restoreBusy || historyMutating || getConfirm()) return;
    handledTool.current = toolRequest;
    const { tool, migration } = toolRequest;
    if (openTool === "restore" && tool !== "restore") closeRestore();
    if (openTool === "history" && tool !== "history") closeHistory();
    setMigrateFromOverview(null);
    if (tool === "migrate") {
      // Reopening the same reminder must replace an edited local draft too.
      setMigrationRequest(request => request + 1);
      setMigrateSeed(migration?.source ?? "");
      setMigrateTarget(migration?.target ?? "");
      setMigrateExplicit(Boolean(migration));
    }
    openFromTrigger(tool, { opener: null });
    if (tool === "history") void loadHistory(true);
    if (tool === "restore") void loadRestore(undefined, restoreArea);
    onToolRequestHandled?.(toolRequest);
  }, [settingsOnly, toolRequest, openTool, restoreBusy, historyMutating, closeRestore,
    closeHistory, openFromTrigger, loadHistory, loadRestore, restoreArea, onToolRequestHandled]);
  useEffect(() => {
    if (records && (!openTool || (openTool === "report" && !lastReport)) && !requestedBackup && !toolRequest && !historyMutating) {
      openFromTrigger("history", { opener: null });
      void loadHistory(true);
    }
  }, [records, openTool, toolRequest, requestedBackup, historyMutating, openFromTrigger, loadHistory, lastReport]);
  const setPreviewVisible = rest.setPreviewVisible;
  useEffect(() => {
    if (openTool !== "restore") return;
    setPreviewVisible(true);
    return () => setPreviewVisible(false);
  }, [openTool, setPreviewVisible]);
  const panelRef = useRef<HTMLDivElement>(null);
  const catalogRef = useRef<HTMLDetailsElement>(null);
  const hasMonitorDiff = area === "more" && Boolean(monitorDiff);
  const showMonitorPanel = openTool === "monitor";
  const returnToRoot = () => {
    if (!openTool) return;
    if (records && openTool === "history") return;
    if (getConfirm() || (openTool === "restore" && restoreBusy) || (openTool === "history" && hist.historyMutating)) {
      toast.info(L.taskBusy);
      return;
    }
    if (openTool === "restore") rest.closeRestore();
    if (openTool === "history") hist.closeHistory();
    setMigrateFromOverview(null);
    tools.setOpenTool(null);
  };
  useImperativeHandle(ref, () => ({ returnToRoot }));
  // `badge: L.badgeNew` used to stay lit for as long as `lastReport` was
  // retained, so "new" stopped meaning anything. Show it once per session, on the
  // first report that arrives.
  const seenReport = useRef(false);
  const reportIsNew = !!lastReport && !seenReport.current;
  useEffect(() => {
    if (lastReport) seenReport.current = true;
  }, [lastReport]);
  useEffect(() => {
    if (!openTool) return;
    panelRef.current?.scrollIntoView?.({ block: "start" });
    panelRef.current?.focus({ preventScroll: true });
  }, [openTool]);
  useEffect(() => {
    if (catalogRef.current) catalogRef.current.open = !openTool;
  }, [openTool]);

  useEffect(() => {
    if (area !== "more" || !focusSearch) return;
    if (restoreBusy || historyMutating || getConfirm()) {
      onSearchFocused?.();
      return;
    }
    if (catalogRef.current) catalogRef.current.open = true;
    searchRef.current?.focus();
    searchRef.current?.select();
    onSearchFocused?.();
  }, [area, focusSearch, onSearchFocused, restoreBusy, historyMutating]);

  const quick: ToolItem[] = [
    {
      id: "restore",
      title: L.restore,
      desc: L.restoreHint,
      action: () => {
        openFromTrigger("restore");
        void rest.loadRestore();
      },
    },
    {
      id: "history",
      title: L.history,
      desc: L.historyHint,
      action: () => {
 // Open the panel first so the click always has visible feedback.
        openFromTrigger("history");
        void hist.loadHistory(true);
      },
    },
    ...(lastReport
      ? [
          {
            id: "report" as const,
            directAction: true,
            title: L.exportReport,
            desc: L.exportReportHint,
            action: onExportReport,
            badge: reportIsNew ? L.badgeNew : undefined,
          },
        ]
      : []),
  ];

  const installHealth: ToolItem[] = [
    {
      id: "broken",
      title: L.brokenInstallsTitle,
      desc: L.brokenInstallsHint,
      action: () => tools.toggleTool("broken"),
    },
    {
      id: "installers",
      title: L.installerTitle,
      desc: L.installerHint,
      // a second click on the highlighted card now closes the panel,
      // like the AI card — not a silent no-op.
      action: () => tools.toggleTool("installers"),
    },
    {
      id: "monitor",
      disabled: monitorSnapshotBusy,
      title: L.monitorInstall,
      desc: monitoring ? L.monitorStopHint : L.monitorInstallHint,
      action: () => tools.toggleTool("monitor"),
      badge: monitoring ? L.badgeRunning : monitorRecovery ? L.monitorRecoveryBadge : undefined,
    },
  ];

  const space: ToolItem[] = [
    {
      id: "regen", title: L.spaceRegen, desc: L.spaceRegenHint,
      action: () => tools.toggleTool("regen"),
    },
    {
      id: "diskoverview",
      title: L.diskOverviewTitle,
      desc: L.diskOverviewHint,
      action: () => tools.toggleTool("diskoverview"),
    },
    {
      id: "diskradar",
      title: L.diskRadarTitle,
      desc: L.diskRadarHint,
      action: () => tools.toggleTool("diskradar"),
    },
    {
      id: "toolcache",
      title: L.toolcacheTitle,
      desc: L.toolcacheHint,
      action: () => tools.toggleTool("toolcache"),
    },
  ];

  const fileTools: ToolItem[] = [
    {
      id: "migrate",
      title: L.toolboxMigrate,
      desc: L.migrateHint,
      action: () => {
        setMigrateSeed("");
        setMigrateTarget("");
        setMigrateFromOverview(null);
        setMigrateExplicit(false);
        tools.toggleTool("migrate");
      },
    },
    {
      id: "ignore",
      title: L.appWhitelist,
      desc: L.appWhitelistHint,
      action: () => tools.toggleTool("ignore"),
    },
    {
      id: "cliglobals",
      title: L.toolboxCli,
      desc: L.cliHint,
      action: () => tools.toggleTool("cliglobals"),
    },
  ];

  const traces: ToolItem[] = [
    {
      id: "vectors",
      title: L.vectorsTitle,
      desc: L.vectorsHint,
      action: () => tools.toggleTool("vectors"),
    },
    {
      id: "msi",
      title: L.msiTitle,
      desc: L.msiHint,
      action: () => tools.toggleTool("msi"),
    },
    {
      id: "toolaudit",
      title: L.toolchainTitle,
      desc: L.toolchainHint,
      action: () => tools.toggleTool("toolaudit"),
    },
    {
      id: "firewall",
      title: L.firewallTitle,
      desc: L.firewallHint,
      action: () => tools.toggleTool("firewall"),
    },
    {
      id: "traces",
      title: L.tracesTitle,
      desc: L.tracesHint,
      action: () => tools.toggleTool("traces"),
    },
  ];

  const help: ToolItem[] = [
    {
      id: "releases",
      directAction: true,
      title: L.versionCheck,
      desc: checkingUpdate ? L.versionChecking : L.versionCheckHint,
      pending: checkingUpdate,
      action: onCheckUpdate,
    },
    {
      id: "open-releases",
      directAction: true,
      title: L.openReleases,
      desc: L.openReleasesHint,
      action: () => {
        void import("../lib/updateCheck")
          .then(({ RELEASES_URL }) => api.openPath(RELEASES_URL))
          .catch((e) => {
            console.error("[update] open releases failed", e);
            toast.error(formatError(e));
          });
      },
    },
    {
      id: "onboarding",
      directAction: true,
      title: L.onboardingReopen,
      desc: L.onboardingReopenHint,
      action: () => onReopenOnboarding?.(),
    },
    {
      id: "discussions",
      directAction: true,
      title: L.openDiscussions,
      desc: L.openDiscussionsHint,
      action: () => {
        void api.openPath("https://github.com/Tsuki-hash/Remova/discussions")
          .catch(error => toast.error(formatError(error)));
      },
    },
    {
      id: "feedback",
      directAction: true,
      title: L.openFeedback,
      desc: L.openFeedbackHint,
      action: () => {
        if (getConfirm()) return;
        void requestConfirm({ title: L.openFeedback, message: L.feedbackPrivacy, confirmLabel: L.openFeedback })
          .then(ok => ok ? api.openPath("https://github.com/Tsuki-hash/Remova/issues/new/choose") : undefined)
          .catch(error => toast.error(formatError(error)));
      },
    },
    {
      id: "ai",
      title: L.aiSettings,
      desc: L.aiSettingsHint,
      action: () => tools.toggleTool("ai"),
    },
  ];

  const renderTool = (item: ToolItem) => <ToolCard key={item.id} item={item} active={openTool === item.id} quick />;
  const busy = restoreBusy || historyMutating;
  const backupLink = { id: "restore", title: L.restore, desc: L.restoreHint, directAction: true,
    action: () => onOpenRecord?.("restore") } satisfies ToolItem;
  const showRecords = (next: RecordTool | "batch") => {
    if (busy || getConfirm() || next === openTool) return;
    if (openTool === "restore") rest.closeRestore();
    if (openTool === "history") hist.closeHistory();
    openFromTrigger(next);
    if (next === "history") void hist.loadHistory(true);
    if (next === "restore") void rest.loadRestore(undefined, restoreArea);
  };

  return (
    <div className="remova-toolbox">
      {records && <div className="page-tabs hub-tabs" role="group" aria-label={L.navRecords}>
        {([["history", L.history], ["restore", L.restore], ["pending", L.homePending], ["batch", L.batchHistory]] as const).map(([id, label]) =>
          <button key={id} type="button" disabled={busy} aria-pressed={openTool === id} onClick={() => showRecords(id)}>
            <ToolGlyph name={id === "batch" ? "task-multiple" : id === "pending" ? "inbox" : id} size={16} />{label}
          </button>)}
        {lastReport && <button type="button" disabled={busy} aria-pressed={openTool === "report"}
          onClick={() => showRecords("report")}><ToolGlyph name="report" size={16} />{L.sessionReport}</button>}
      </div>}
      <div
        ref={panelRef}
        id="remova-more-tool-panel"
        role="region"
        aria-label={settingsOnly ? L.moreSectionHelp : spaceOnly ? L.navSpace : records ? L.navRecords : L.toolboxTitle}
        tabIndex={-1}
        style={{ outline: "none" }}
      >
      <ActiveTool.Provider value={openTool === "regen" ? "diskoverview" : openTool}>
      {openTool === "pending" && pendingContent}
      {openTool === "batch" && <>
        <TaskIntro title={batchCount ? L.introBatch : L.batchEmpty} hint={L.introBatchHint} art="apps" />
        {batchCount && batchContent ? batchContent(() => showRecords("history")) :
          <button type="button" style={css.btnGhost} onClick={() => onShortcut?.("batch")}>{L.batchSelectApps}</button>}
      </>}
      {openTool === "report" && lastReport && <>
        <ReportLink active={activeReport} disabled={busy} />
        <ReportPanel report={lastReport} aiEnabled={false} aiReportBusy={false} aiReportNote={null}
          allowElevatedRestart={false} onDismiss={() => showRecords("history")} onRegenerate={() => {}} />
        <button type="button" disabled={busy} style={css.btnGhost} onClick={onExportReport}>{L.exportReport}</button>
      </>}
      {openTool === "history" && (
        <HistoryPanel
          primary={records}
          history={hist.history}
          // A refresh that follows a new record keeps the rows on screen; only
          // a load with nothing to show waits on the loading line.
          loading={hist.historyLoading && hist.history.length === 0}
          loadError={hist.historyLoadError}
          corruptRows={hist.historyCorruptRows}
          mutating={hist.historyMutating}
          onReload={() => void hist.loadHistory()}
          histQ={hist.histQ}
          setHistQ={hist.setHistQ}
          onDelete={(id) => void hist.deleteHistory(id)}
          onClearAll={() => void hist.clearHistory()}
          exporting={hist.historyExporting}
          onExport={() => void hist.exportCsv()}
          onClose={returnToRoot}
        />
      )}
      {openTool === "restore" && (
        <RestorePanel
          sessions={rest.sessions}
          memberCopy={rest.memberCopy}
          preview={rest.restorePreview}
          previewLoading={rest.previewLoading}
          previewError={rest.previewError}
          onRetryPreview={rest.retryPreview}
          loading={rest.restoreLoading}
          loadError={rest.restoreLoadError}
          onReload={() => void rest.reloadRestore()}
          pick={rest.restorePick}
          setPick={rest.setRestorePick}
          busy={rest.restoreBusy}
          msgs={rest.restoreMsgs}
          resultName={rest.restoreResultName}
          runningRestore={rest.runningRestore}
          cancelRequested={rest.cancelRequested}
          onCancelRestore={() => void rest.cancelRestore()}
          onRun={rest.runRestore}
          onDelete={rest.deleteSession}
          onOpenFolder={openBackup}
          onClose={returnToRoot}
        />
      )}
      {openTool === "ignore" && (
        <WhitelistPanel
          onClose={returnToRoot}
          onError={onError}
          onIgnorePublisher={onIgnorePublisher}
          onListsChange={onIgnoreListsChange}
        />
      )}
      {openTool === "ai" && <AiSettingsPanel onClose={returnToRoot} onEnabledChange={onAiEnabledChange} />}
      {openTool === "installers" && (
        <ScopedScanPanel
          title={L.installerTitle}
          hint={L.installerHint}
          scan={api.scanInstallerCaches}
          cleanupSource="installer"
          appName={L.installerTitle}
          onClose={returnToRoot}
          onLastReport={(r) => onLastReport?.(r)}
          onError={onError}
        />
      )}
      {openTool === "toolcache" && (
        <ScopedScanPanel
          title={L.toolcacheTitle}
          hint={L.toolcacheHint}
          scan={api.scanToolCaches}
          cleanupSource="toolcache"
          appName={L.toolcacheTitle}
          onClose={returnToRoot}
          onLastReport={(r) => onLastReport?.(r)}
          onError={onError}
        />
      )}
      {(openTool === "broken" || openTool==="msi") && (
        <BrokenInstallsPanel key={openTool} entry={openTool} onClose={returnToRoot} onError={onError} readInventory={readInventory} />
      )}
      {openTool === "firewall" && (
        <FirewallRulesPanel onClose={returnToRoot} onError={onError} />
      )}
      {(diskView === "diskoverview" || diskView === "regen") && (
        <div hidden={openTool === "migrate"}>
          <DiskOverviewPanel key={diskView} active={openTool !== "migrate"} initialCleanup={diskView === "regen"}
            onClose={returnToRoot}
            onMigrate={(path) => {
              setMigrateSeed(path);
              setMigrateTarget("");
              setMigrateFromOverview(diskView);
              setMigrateExplicit(true);
              tools.setOpenTool("migrate");
            }}
          />
        </div>
      )}
      {openTool === "cliglobals" && (
        <CliGlobalsPanel onClose={returnToRoot} />
      )}
      {openTool === "migrate" && (
        <MigratePanel key={JSON.stringify([migrationRequest, migrateSeed, migrateTarget])} onClose={migrateFromOverview ? () => {
          if (getConfirm()) return;
          setMigrateFromOverview(null);
          tools.setOpenTool(migrateFromOverview);
        } : returnToRoot} initialSource={migrateSeed} initialTarget={migrateTarget} explicit={migrateExplicit} />
      )}
      {openTool === "traces" && <TracesPanel onClose={returnToRoot} />}
      {openTool === "vectors" && <VectorsPanel onClose={returnToRoot} />}
      {openTool === "toolaudit" && <ToolchainPanel onClose={returnToRoot} />}
      {openTool === "diskradar" && (
        <DiskRadarPanel onClose={returnToRoot} onInspect={onInspectFolder} />
      )}
      {showMonitorPanel && (
        <MonitorPanel
          diff={monitorDiff}
          monitoring={monitoring}
          recovery={monitorRecovery}
          onDiscardRecovery={onDiscardMonitorRecovery}
          stopping={monitorSnapshotBusy}
          onToggle={onToggleMonitor}
          onToCleanup={onMonitorToCleanup}
          onDismiss={onDismissMonitor}
          onClose={returnToRoot}
        />
      )}
      </ActiveTool.Provider>
      </div>
      {hasMonitorDiff && !showMonitorPanel && (
        <div className="remova-tool-pending">
          <button type="button" style={css.btnGhost} onClick={() => openFromTrigger("monitor", { opener: searchRef.current })}>
            {L.monitorViewResult}
          </button>
        </div>
      )}
      {!settingsOnly && !records && <details className="remova-tool-catalog" ref={catalogRef} open={!openTool}>
        <summary hidden={!openTool}>{L.moreBrowseTools}</summary>
        <ToolDirectory space={spaceOnly} active={openTool} searchRef={searchRef} drive={drive}
          onHistory={onHistory} onShortcut={onShortcut}
          onBrowse={() => {
            if (!catalogRef.current) return;
            catalogRef.current.open = true;
            catalogRef.current.scrollIntoView?.({ block: "start" });
          }}
          items={[...quick, ...installHealth, ...space, ...fileTools, ...traces, ...help]} />
        {rebootGate !== "clear" && <Section title={L.moreSectionInstallHealth}>
          {rebootGate === "pending" && <p role="status">{L.rebootGatePending}</p>}
          {rebootGate === "unknown" && <div role="alert">{L.rebootGateUnknown}{" "}
            <button type="button" style={css.btnGhost} onClick={()=>void readGate(++gateRead.current, true)}>{L.retry}</button>
          </div>}
          {rebootGate === "corrupt" && (
            <div
              style={{ ...css.card, borderColor: "var(--warn-ink)", marginTop: 10 }}
              role="region"
              aria-label={L.rebootGateCorruptTitle}
            >
              <strong>{L.rebootGateCorruptTitle}</strong>
              <p style={css.muted}>{L.rebootGateCorruptHint}</p>
              <button
                type="button"
                style={{ ...css.btnGhost, height: 30 }}
                disabled={checkingGate}
                onClick={() => void resetRebootGate()}
              >
                {L.rebootGateCorruptReset}
              </button>
            </div>
          )}
        </Section>}
      </details>}
      {settingsOnly && <div hidden={Boolean(openTool)} className="preference-page">
        <div className="page-tabs hub-tabs" role="group" aria-label={L.moreSectionHelp}>
          {([["general", L.groupGeneral, "settings"], ["cleanup", L.groupPolicies, "cleanup"], ["help", L.groupHelp, "feedback"], ["guide", L.viewGuide, "report"]] as const)
            .map(([id, label, icon]) => <button key={id} type="button" aria-pressed={settingsTab === id} onClick={() => setSettingsTab(id)}>
              <ToolGlyph name={icon} size={16} />{label}
            </button>)}
        </div>
        {settingsTab === "guide" && <>
          <TaskIntro title={L.guideTitle} hint={L.guideChoose} art="apps">
            <button type="button" style={{ ...css.btn, marginTop: 12 }} onClick={onStartGuide}>{L.guideStart}</button>
          </TaskIntro>
          <div className="task-cards">
            {renderTool({ id: "inspector", title: L.windowIdentify, desc: L.toolsWindowHint, directAction: true, action: () => onShortcut?.("inspector") })}
            {renderTool({ id: "inventory", title: L.inventoryTitle, desc: L.appsChangesHint, directAction: true, action: () => onShortcut?.("inventory") })}
            {renderTool(backupLink)}
            {renderTool({ id: "orphan", title: L.navOrphans, desc: L.homeLooseEndsHint, directAction: true, action: () => onShortcut?.("orphans") })}
          </div>
        </>}
        {settingsTab === "help" && <>
          <TaskIntro title={L.helpVersion(__APP_VERSION__)} hint={L.versionCheckHint} art="report" />
          <div className="task-cards">{help.filter(item => item.id !== "ai").map(renderTool)}</div>
        </>}
        {settingsTab === "cleanup" && <>
          <TaskIntro title={L.cleanupDefaults} hint={L.cleanupDefaultsHint} art="cache" />
          <div className="remova-settings-card">
            <Section title={L.cleanupPreferences} icon="cleanup">
              {([
                ["rescan", L.rescanAfterUninstall, L.rescanAfterUninstallHint, tools.rescanOn, tools.toggleRescan],
                ["restore-point", L.restorePointBeforeCleanup, L.restorePointBeforeCleanupHint, tools.restorePointOn, tools.toggleRestorePoint],
              ] as const).map(([id, label, help, checked, onChange]) => (
                <label className="remova-setting-option" key={id}>
                  <span>
                    <strong>{label}</strong>
                    <span id={"remova-setting-help-" + id}>{help}</span>
                  </span>
                  <input
                    type="checkbox"
                    role="switch"
                    className="remova-setting-switch"
                    aria-label={label}
                    aria-describedby={"remova-setting-help-" + id}
                    checked={checked}
                    onChange={onChange}
                  />
                </label>
              ))}
            </Section>
          </div>
          <h2>{L.relatedRecords}</h2>
          <div className="task-cards">
            {fileTools.filter(item => item.id === "ignore").map(renderTool)}
            {renderTool(backupLink)}
            {renderTool({ id: "pending", title: L.homePending, desc: L.introPendingHint, directAction: true, action: () => onOpenRecord?.("pending") })}
            {renderTool(lastReport
              ? { id: "report", title: L.sessionReport, desc: L.exportReportHint, directAction: true, action: () => onOpenRecord?.("report") }
              : { id: "history", title: L.history, desc: L.homeRecentCleanup, directAction: true, action: () => onOpenRecord?.("history") })}
          </div>
        </>}
        {settingsTab === "general" && <>
          <h2>{L.appearance}</h2>
          <div className="theme-previews" role="group" aria-label={L.themeGroup}>
            {([["light", L.themeLight], ["dark", L.themeDark], ["system", L.themeSystem]] as const).map(([id, label]) =>
              <button key={id} type="button" aria-pressed={theme === id} onClick={() => onTheme?.(id)}>
                <span aria-hidden className="theme-preview" data-mode={id}><i /></span><span>{label}</span>
              </button>)}
          </div>
          <div className="remova-settings-card preference-list">
            <div><ToolGlyph name="language" /><strong>{L.chooseLanguage}</strong>
              <div className="remova-segmented" role="group" aria-label={L.chooseLanguage}>
                {([["zh", "简体中文"], ["en", "English"]] as const).map(([id, label]) =>
                  <button key={id} type="button" aria-pressed={currentLang() === id} onClick={() => {
                    if (currentLang() !== id) onLanguage?.();
                  }}>{label}</button>)}
              </div>
            </div>
            <div><ToolGlyph name="home" /><strong>{L.launchPage}</strong>
              <div className="remova-segmented" role="group" aria-label={L.launchPage}>
                {([["software", L.navSoftware], ["home", L.navHome]] as const).map(([page, label]) => (
                  <button key={page} type="button" aria-pressed={launchPage === page} onClick={() => {
                    if (saveLaunchPage(page)) setLaunchPage(page);
                    else toast.error(L.launchPageSaveFailed);
                  }}>{label}</button>
                ))}
              </div>
            </div>
            <div><ToolGlyph name="system" /><strong>{L.closeMode}</strong>
              <div className="remova-segmented" role="group" aria-label={L.closeMode}>
                {([["tray", L.closeModeTray], ["quit", L.closeModeQuit]] as const).map(([mode, label]) => (
                  <button key={mode} type="button" aria-pressed={closeMode === mode}
                    onClick={() => onCloseModeChange(mode)}>{label}</button>
                ))}
              </div>
            </div>
            {closeMode !== "quit" && <p className="remova-tool-note">{closeMode === "tray" ? L.closeModeHint : L.closeModeAskHint}</p>}
          </div>
          <div className="task-cards">
            {help.filter(item => item.id === "ai").map(renderTool)}
            {fileTools.filter(item => item.id === "ignore").map(renderTool)}
          </div>
          <div className="remova-settings-card preference-list">
            <div><ToolGlyph name="shield" /><strong>{L.accessLevel}</strong>
              {admin === null ? L.rvUnknown : admin ? L.permissionAdmin :
                <button type="button" style={css.btnGhost} title={L.adminChipHint} onClick={onElevate}>{L.restartElevated}</button>}
              <button type="button" style={css.btnGhost} onClick={() => onPreviewLaunch?.(launchPage)}>{L.settingsPreview}</button>
            </div>
          </div>
        </>}
      </div>}
    </div>
  );
}
