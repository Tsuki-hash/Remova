import { TaskIntro } from "./ToolPage";
import { ToolGlyph } from "./ToolIcons";
import { useId, useRef } from "react";
import { createPortal } from "react-dom";
import { refreshPending, usePendingScope } from "../lib/pendingSources";
import { useTaskSources } from "../lib/activityReads";
import { useDialogFocus, dialogLayer } from "../lib/useDialogFocus";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import type { MigrationState } from "../types";
import type { ToolboxRequest } from "./MorePage";
import { PendingUninstallReviews } from "./PendingUninstallReviews";
import "./TaskHome.css";

export function PendingTasks({ inline = false, busy, monitoring, monitorRecovery, onClose, onOpenTool, onGoOrphans, rules }: {
  inline?: boolean;
  rules?: import("../lib/api").IgnoreLists;
  busy: boolean;
  monitoring: boolean;
  monitorRecovery: "recovered" | "unavailable" | null;
  onClose: () => void;
  onOpenTool: (request: ToolboxRequest) => void;
  onGoOrphans: () => void;
}) {
  const L = t();
  const dialogRef = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const snapshot = useTaskSources(usePendingScope(rules));
  const { loading } = snapshot;
  useDialogFocus(!inline, dialogRef, dialogLayer.overview, onClose);

  const moveState: Partial<Record<MigrationState, string>> = {
    copy_pending: L.pendingMoveCopyPending,
    copied: L.pendingMoveCopied,
    cutover: L.pendingMoveCutover,
    cleanup_pending: L.pendingMoveCleanup,
    recovery_pending: L.pendingMoveRecover,
    inconsistent: L.pendingMoveCheck,
  };
  const backupCount = snapshot.backupCount ?? 0;
  const trackPending = monitoring || monitorRecovery !== null;
  const content = <>
        {snapshot.gate === "pending" && <p role="status">{L.rebootGatePending}</p>}
        {snapshot.gate === "unknown" && <p role="alert">{L.rebootGateUnknown}</p>}
        {snapshot.gate === "corrupt" && <div role="alert"><strong>{L.rebootGateCorruptTitle}</strong>
          <p>{L.pendingGateRepair}</p></div>}
        <PendingUninstallReviews rules={rules} busy={busy} onGoOrphans={onGoOrphans} showEmpty />
        {trackPending && (
          <div className="remova-inbox-item">
            <div><strong>{L.monitorInstall}</strong><p>{monitoring ? L.pendingTrackingActive
              : monitorRecovery === "unavailable" ? L.monitorRecoveryUnavailable : L.pendingTrackingSaved}</p></div>
            <button type="button" style={css.btnGhost} disabled={busy} onClick={() => onOpenTool({ tool: "monitor" })}>{L.pendingOpenTracking}</button>
          </div>
        )}
        {backupCount > 0 && (
          <div className="remova-inbox-item">
            <div><strong>{L.restore}</strong><p>{L.pendingExpiringBackup(backupCount)}</p></div>
            <button type="button" style={css.btnGhost} disabled={busy} onClick={() => onOpenTool({ tool: "restore" })}>{L.pendingOpenBackups}</button>
          </div>
        )}
        {snapshot.migrations.map(({ source, target, state, manual_only }) => (
          <div className="remova-inbox-item" key={`${source}\n${target}`}>
            <div><strong>{L.toolboxMigrate}</strong><p style={css.exactTarget}>{source} → {target}</p>
              <p>{manual_only ? L.pendingMoveManualVolume : moveState[state] ?? L.pendingMoveCheck}</p></div>
            {!manual_only && <button type="button" style={css.btnGhost} disabled={busy}
              aria-label={`${L.pendingOpenMove} ${source}`}
              onClick={() => onOpenTool({ tool: "migrate", migration: { source, target } })}>{L.pendingOpenMove}</button>}
          </div>
        ))}
        {loading && <p role="status">{L.loadingGeneric}</p>}
        {snapshot.incomplete ? <p role="status">{L.pendingSourcesIncomplete}</p>
          : !loading && snapshot.gate === "clear" && !trackPending && !snapshot.backupCount && !snapshot.migrations.length && <p>{L.pendingNoneOther}</p>}
        <button type="button" style={css.btnGhost} disabled={busy} onClick={refreshPending}>{L.pendingRefresh}</button>
  </>;
  if (inline) return <>
    <TaskIntro title={L.introPending} hint={L.introPendingHint} art="report" />
    <section className="remova-settings-card inline-tasks" aria-label={L.homePending}>{content}</section>
  </>;
  return createPortal(
    <div className="remova-inbox-backdrop" style={{ zIndex: dialogLayer.overview }}>
      <div ref={dialogRef} className="remova-inbox" role="dialog" aria-modal="true" aria-labelledby={titleId} tabIndex={-1}>
        <header className="remova-inbox-heading">
          <h2 id={titleId}><ToolGlyph name="inbox" size={24} />{L.homePending}</h2>
          <button type="button" style={css.btnGhost} onClick={onClose}>{L.pendingClose}</button>
        </header>
        {content}
      </div>
    </div>,
    document.body,
  );
}
