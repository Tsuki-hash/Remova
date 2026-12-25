import { t } from "../i18n";
import { useEffect, useImperativeHandle, useRef, useState, type Ref } from "react";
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
import { getConfirm } from "../lib/confirm";
import { cssStyles as css } from "../styles";
import type { CloseMode } from "../lib/closeMode";
import type { FullCleanupReport, InstalledApp } from "../types";
import { ToolCard, type ToolItem } from "./MoreToolCard";
import { SearchBox } from "./ui/SearchBox";
import { DiskOverviewPanel } from "./DiskOverviewPanel";
import { CliGlobalsPanel } from "./CliGlobalsPanel";
import { MigratePanel } from "./MigratePanel";
import { TracesPanel } from "./TracesPanel";
import { MsiPanel, VectorsPanel } from "./AuditPanels";
import { ToolchainPanel } from "./ToolchainPanel";
import { Section } from "./MoreSection";
import { useMoreHistory } from "../hooks/useMoreHistory";
import type { useMoreRestore } from "../hooks/useMoreRestore";
import { useMoreTools } from "../hooks/useMoreTools";
import { loadNav, saveLaunchPage, type LaunchPage } from "../lib/theme";

export type MorePageHandle = { returnToRoot: () => void };
// A native repair can outlive the current toolbox mount.
let repairingGate: Promise<boolean> | undefined;
function repairGate() {
  repairingGate ??= api.clearCorruptRebootGate().finally(() => { repairingGate = undefined; });
  return repairingGate;
}

export type ToolboxRequest = { tool: "ai" | "diskoverview" | "history" | "restore" | "monitor" | "migrate"; migration?: { source: string; target: string } };

export function MorePage({
  ref,
  settingsOnly = false,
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
  onReopenOnboarding,
  onGoSoftware,
  onInspectFolder,
  onLastReport,
  onAiEnabledChange,
  onIgnoreListsChange,
  ignoredNames,
}: {
  ref?: Ref<MorePageHandle>;
  settingsOnly?: boolean;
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
  onReopenOnboarding?: () => void;
  onGoSoftware: () => void;
  onInspectFolder?: RadarInspectHandler;
  onLastReport?: (r: FullCleanupReport) => void;
  onAiEnabledChange?: (enabled: boolean) => void;
  ignoredNames?: readonly string[] | null;
  onIgnoreListsChange?: (lists: IgnoreLists) => void;
}) {
  const L = t();
  const tools = useMoreTools({ selected, onGoSoftware, initialTool: !settingsOnly && rest.openRestore ? "restore" : null });
  const hist = useMoreHistory(onError, ignoredNames);
  const [rebootGate, setRebootGate] = useState("clear");
  const [checkingGate,setCheckingGate] = useState(false);
  const gateRead = useRef(0);
  const repairing = useRef(false);
  const [filter, setFilter] = useState("");
  const [launchPage, setLaunchPage] = useState(loadNav);
  // A triage row can hand its path straight to the migration tool; opening
  // the card directly starts from a clean form instead.
  const [migrateSeed, setMigrateSeed] = useState("");
  const [migrateTarget, setMigrateTarget] = useState("");
  const [migrateFromOverview, setMigrateFromOverview] = useState(false);
  // True when the user picked one specific pair (pending row or triage row).
  // A migration running on another pair must then not take the panel over.
  const [migrateExplicit, setMigrateExplicit] = useState(false);
  async function readGate(request: number) {
    try {
      const state = await api.rebootGateStatus();
      if (request === gateRead.current) setRebootGate(["clear","pending","corrupt"].includes(state) ? state : "unknown");
      return state;
    } catch {
      if (request === gateRead.current) setRebootGate("unknown");
      return "unknown";
    }
  }
  useEffect(() => {
    if (settingsOnly) return;
    const request = ++gateRead.current;
    if (repairingGate) void repairingGate.then(() => readGate(request), () => readGate(request));
    else void readGate(request);
    return () => { gateRead.current++; };
  }, [settingsOnly]);
  const resetRebootGate = async () => {
    if (repairing.current) return;
    repairing.current = true;
    setCheckingGate(true);
    const request = ++gateRead.current;
    try {
      const archived = await repairGate();
      const state = await readGate(request);
      if (request === gateRead.current && state === "clear")
        toast.success(archived ? L.rebootGateCorruptResetDone : L.rebootGateClear);
    } catch (e) {
      const state = await readGate(request);
      if (request !== gateRead.current) return;
      const code = e instanceof Error ? e.message : String(e);
      if (code !== "reboot:gate_not_corrupt") onError(formatError(e));
      else if (state === "clear") toast.info(L.rebootGateClear);
    } finally {
      repairing.current = false;
      if (request === gateRead.current) setCheckingGate(false);
    }
  };
  const requestedBackup = useBackupSessionRequest();
  const handledBackup = useRef(0);
  const { loadRestore, restoreBusy, restoreLoading } = rest;
  const { openFromTrigger } = tools;
  const searchRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (settingsOnly || !requestedBackup || handledBackup.current === requestedBackup.id || restoreBusy || restoreLoading) return;
    handledBackup.current = requestedBackup.id;
    // A backup opened from another page has no card opener in this toolbox.
    openFromTrigger("restore", { opener: searchRef.current });
    void loadRestore(requestedBackup.name).finally(() => clearBackupSessionRequest(requestedBackup.id));
  }, [settingsOnly, requestedBackup, loadRestore, openFromTrigger, restoreBusy, restoreLoading]);
  const openTool = tools.openTool;
  const handledTool = useRef<ToolboxRequest | null>(null);
  const { loadHistory, closeHistory, historyMutating } = hist;
  const closeRestore = rest.closeRestore;
  useEffect(() => {
    if (!toolRequest || settingsOnly !== (toolRequest.tool === "ai") || handledTool.current === toolRequest ||
        restoreBusy || historyMutating || getConfirm()) return;
    handledTool.current = toolRequest;
    const { tool, migration } = toolRequest;
    if (openTool === "restore" && tool !== "restore") closeRestore();
    if (openTool === "history" && tool !== "history") closeHistory();
    setMigrateFromOverview(false);
    if (tool === "migrate") {
      setMigrateSeed(migration?.source ?? "");
      setMigrateTarget(migration?.target ?? "");
      setMigrateExplicit(Boolean(migration));
    }
    openFromTrigger(tool, { opener: null });
    if (tool === "history") void loadHistory();
    if (tool === "restore") void loadRestore();
    onToolRequestHandled?.(toolRequest);
  }, [settingsOnly, toolRequest, openTool, restoreBusy, historyMutating, closeRestore,
    closeHistory, openFromTrigger, loadHistory, loadRestore, onToolRequestHandled]);
  const setPreviewVisible = rest.setPreviewVisible;
  useEffect(() => {
    if (openTool !== "restore") return;
    setPreviewVisible(true);
    return () => setPreviewVisible(false);
  }, [openTool, setPreviewVisible]);
  const panelRef = useRef<HTMLDivElement>(null);
  const catalogRef = useRef<HTMLDetailsElement>(null);
  const hasMonitorDiff = !settingsOnly && Boolean(monitorDiff);
  const showMonitorPanel = openTool === "monitor";
  const returnToRoot = () => {
    if (!openTool) return;
    if (getConfirm() || (openTool === "restore" && restoreBusy) || (openTool === "history" && hist.historyMutating)) {
      toast.info(L.taskBusy);
      return;
    }
    if (openTool === "restore") rest.closeRestore();
    if (openTool === "history") hist.closeHistory();
    setMigrateFromOverview(false);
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
        void hist.loadHistory();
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
        setMigrateFromOverview(false);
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
      desc: L.versionCheckHint,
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
      id: "feedback",
      directAction: true,
      title: L.openFeedback,
      desc: L.openFeedbackHint,
      action: () => {
        void api.openPath("https://github.com/Tsuki-hash/Remova/issues/new/choose")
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

  const q = filter.trim().toLowerCase();
  const match = (it: ToolItem) =>
    !q || it.title.toLowerCase().includes(q) || it.desc.toLowerCase().includes(q);
  const trackedQuick = quick.filter(match);
  const trackedInstallHealth = installHealth.filter(match);
  const trackedSpace = space.filter(match);
  const trackedFiles = fileTools.filter(match);
  const trackedTraces = traces.filter(match);
  const trackedHelp = help.filter(match);
  const matchedCount = [trackedQuick, trackedInstallHealth, trackedSpace, trackedFiles, trackedTraces, trackedHelp]
    .reduce((count, group) => count + group.length, 0);
  const renderTool = (item: ToolItem) => (
    <ToolCard key={item.id} item={item} active={openTool === item.id} />
  );

  return (
    <div className="remova-toolbox">
      <div
        ref={panelRef}
        id="remova-more-tool-panel"
        role="region"
        aria-label={settingsOnly ? L.moreSectionHelp : L.toolboxTitle}
        tabIndex={-1}
        style={{ outline: "none" }}
      >
      {openTool === "history" && (
        <HistoryPanel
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
          onExport={() => void hist.exportCsv()}
          onClose={returnToRoot}
        />
      )}
      {openTool === "restore" && (
        <RestorePanel
          sessions={rest.sessions}
          preview={rest.restorePreview}
          previewLoading={rest.previewLoading}
          previewError={rest.previewError}
          onRetryPreview={rest.retryPreview}
          loading={rest.restoreLoading}
          loadError={rest.restoreLoadError}
          onReload={() => void rest.loadRestore()}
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
          onOpenFolder={(folder) => {
            void api.openPath(folder).catch((error) => onError(`${L.restoreOpenFolderFailed} ${formatError(error)}`));
          }}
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
      {openTool === "broken" && (
        <BrokenInstallsPanel onClose={returnToRoot} onError={onError} />
      )}
      {openTool === "firewall" && (
        <FirewallRulesPanel onClose={returnToRoot} onError={onError} />
      )}
      {(openTool === "diskoverview" || (openTool === "migrate" && migrateFromOverview)) && (
        <div hidden={openTool !== "diskoverview"}>
          <DiskOverviewPanel
            onClose={returnToRoot}
            onMigrate={(path) => {
              setMigrateSeed(path);
              setMigrateTarget("");
              setMigrateFromOverview(true);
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
        <MigratePanel key={`${migrateSeed}|${migrateTarget}`} onClose={migrateFromOverview ? () => {
          if (getConfirm()) return;
          setMigrateFromOverview(false);
          tools.setOpenTool("diskoverview");
        } : returnToRoot} initialSource={migrateSeed} initialTarget={migrateTarget} explicit={migrateExplicit} />
      )}
      {openTool === "traces" && <TracesPanel onClose={returnToRoot} />}
      {openTool === "vectors" && <VectorsPanel onClose={returnToRoot} />}
      {openTool === "msi" && <MsiPanel onClose={returnToRoot} />}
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
      </div>
      {hasMonitorDiff && !showMonitorPanel && (
        <div className="remova-tool-pending">
          <button type="button" style={css.btnGhost} onClick={() => openFromTrigger("monitor", { opener: searchRef.current })}>
            {L.monitorViewResult}
          </button>
        </div>
      )}
      {!settingsOnly && <details className="remova-tool-catalog" ref={catalogRef} open={!openTool}>
        <summary hidden={!openTool}>{L.moreBrowseTools}</summary>
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: 10,
            flexWrap: "wrap",
            marginBottom: 16,
          }}
        >
          <div className="remova-tool-search">
            <SearchBox
              ref={searchRef}
              type="text"
              aria-label={L.moreSearchTools}
              placeholder={L.moreSearchToolsHint}
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") setFilter("");
              }}
              style={{ paddingRight: filter ? 36 : 12 }}
            />
            {filter && (
              <button
                type="button"
                aria-label={L.moreSearchClear}
                title={L.moreSearchClear}
                onClick={() => setFilter("")}
                style={{
                  position: "absolute",
                  right: 6,
                  width: 24,
                  height: 24,
                  border: "none",
                  borderRadius: 6,
                  background: "transparent",
                  color: "var(--muted)",
                  cursor: "pointer",
                  fontSize: 14,
                  lineHeight: 1,
                }}
              >
                ×
              </button>
            )}
          </div>
          {q && (
            <span role="status" style={{ ...css.muted, fontSize: 12 }}>
              {L.moreSearchResults(matchedCount)}
            </span>
          )}
        </div>
      {q && matchedCount === 0 && (
        <div style={{ ...css.muted, fontSize: 13, marginBottom: 16 }}>{L.moreSearchEmpty}</div>
      )}
      {trackedQuick.length > 0 && (
        <div className="remova-tool-quick">
          {trackedQuick.map((item) => (
            <ToolCard key={item.id} item={item} active={openTool === item.id} quick primary={item.id === "restore"} />
          ))}
        </div>
      )}
      <div className="remova-tool-groups">
      {trackedSpace.length > 0 && (
        <Section title={L.moreSectionSpace}>{trackedSpace.map(renderTool)}</Section>
      )}
      {(trackedInstallHealth.length > 0 || (!q && rebootGate !== "clear")) && (
        <Section title={L.moreSectionInstallHealth}>
          {trackedInstallHealth.map(renderTool)}
          {rebootGate === "pending" && <p role="status">{L.rebootGatePending}</p>}
          {rebootGate === "unknown" && <div role="alert">{L.rebootGateUnknown}{" "}
            <button type="button" style={css.btnGhost} onClick={()=>void readGate(++gateRead.current)}>{L.retry}</button>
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
        </Section>
      )}
      </div>
      {trackedFiles.length > 0 && (
        <Section title={L.toolboxFileTools} columns>{trackedFiles.map(renderTool)}</Section>
      )}
      {trackedTraces.length > 0 && (
        <Section title={L.moreSectionTraces} columns>
          {trackedTraces.map(renderTool)}
        </Section>
      )}
      {q && trackedHelp.length > 0 && <Section title={L.moreSectionHelp} columns>
        {trackedHelp.map(renderTool)}
      </Section>}
      </details>}
      {settingsOnly && <div className="remova-settings-grid" hidden={Boolean(openTool)}>
        <div className="remova-settings-preferences">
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
          <div className="remova-settings-card">
            <Section title={L.launchPage} icon="home">
              <div className="remova-segmented" role="group" aria-label={L.launchPage}>
                {([["home", L.navHome], ["software", L.navSoftware]] as [LaunchPage, string][]).map(([page, label]) => (
                  <button key={page} type="button" aria-pressed={launchPage === page} onClick={() => {
                    if (saveLaunchPage(page)) setLaunchPage(page);
                    else toast.error(L.launchPageSaveFailed);
                  }}>{label}</button>
                ))}
              </div>
            </Section>
          </div>
          <div className="remova-settings-card">
            <Section title={L.closeMode} icon="system">
              <div className="remova-setting-close">
                <div className="remova-segmented" role="group" aria-label={L.closeMode}>
                  {([["tray", L.closeModeTray], ["quit", L.closeModeQuit]] as const).map(([mode, label]) => (
                    <button key={mode} type="button" aria-pressed={closeMode === mode}
                      onClick={() => onCloseModeChange(mode)}>{label}</button>
                  ))}
                </div>
                {closeMode !== "quit" && <p className="remova-tool-note">
                  {closeMode === "tray" ? L.closeModeHint : L.closeModeAskHint}
                </p>}
              </div>
            </Section>
          </div>
        </div>
        <div className="remova-settings-card">
          <Section title={L.toolboxHelp} icon="feedback">
            {help.map(renderTool)}
          </Section>
        </div>
      </div>}
    </div>
  );
}
