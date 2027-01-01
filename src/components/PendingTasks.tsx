import { TaskIntro } from "./ToolPage";
import { ToolGlyph } from "./ToolIcons";
import { useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { currentPendingScope, migrationReminderText, refreshPendingFromUser, usePendingScope } from "../lib/pendingSources";
import { useTaskSources } from "../lib/activityReads";
import { useDialogFocus, dialogLayer, releaseDialogOpener } from "../lib/useDialogFocus";
import { api, type PendingMigration } from "../lib/api";
import { diagnostic, useDiagnostic } from "../hooks/useDiagnostic";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import type { ToolboxRequest } from "./MorePage";
import { PendingUninstallReviews } from "./PendingUninstallReviews";
import "./TaskHome.css";

export function PendingTasks({ inline = false, busy, monitoring, monitorRecovery, onClose, onOpenTool, onGoOrphans, rules, reviewNavigation }: {
  inline?: boolean;
  rules?: import("../lib/api").IgnoreLists;
  busy: boolean;
  monitoring: boolean;
  monitorRecovery: "recovered" | "unavailable" | null;
  onClose: () => void;
  onOpenTool: (request: ToolboxRequest) => void;
  onGoOrphans: () => void;
  reviewNavigation?: import("./PendingUninstallReviews").ReviewNavigation;
}) {
  const L = t();
  const sources = new Set<string>();
  const repeated = new Set<string>();
  const dialogRef = useRef<HTMLDivElement>(null);
  const refreshButton = useRef<HTMLButtonElement>(null);
  const removing = useRef(false);
  const [dismissing, setDismissing] = useState(false);
  const [dismissed, setDismissed] = useState(false);
  const [dismissError, setDismissError] = useDiagnostic();
  const titleId = useId();
  const scope = usePendingScope(rules);
  const snapshot = useTaskSources(scope);
  const [refreshRequest, setRefreshRequest] = useState<string | null>(null);
  const refresh = () => {
    refreshPendingFromUser();
    setRefreshRequest(currentPendingScope(rules));
  };
  // Retire feedback before committing the refreshed list. A passive effect
  // would expose the previous alert alongside the new result to live regions.
  if (refreshRequest === scope && !snapshot.loading) {
    setRefreshRequest(null);
    if (!snapshot.incomplete && snapshot.gate !== "unknown") {
      setDismissError(null);
      setDismissed(false);
    }
  }
  const { loading } = snapshot;
  useDialogFocus(!inline, dialogRef, dialogLayer.overview, onClose, reviewNavigation?.restoreOpener);

  const dismiss = async (move: PendingMigration, button: HTMLButtonElement) => {
    if (busy || removing.current || move.manual_only || move.state !== "copied" || !move.copy_reminder) return;
    const doc = button.ownerDocument;
    const ownsFocus = doc.activeElement === button;
    setRefreshRequest(null);
    removing.current = true;
    setDismissing(true);
    setDismissError(null);
    setDismissed(false);
    try {
      await api.dismissMigrationReminder(move.source, move.target, move.copy_reminder);
      setDismissed(true);
    } catch (error) {
      setDismissError(diagnostic(error));
    } finally {
      // Both outcomes invalidate the list, including a stale revision.
      if (ownsFocus && (doc.activeElement === button || doc.activeElement === doc.body)) {
        refreshButton.current?.focus({ preventScroll: true });
      }
      removing.current = false;
      setDismissing(false);
    }
  };
  for (const {source} of snapshot.migrations) {
    if (sources.has(source)) repeated.add(source);
    sources.add(source);
  }
  const backupCount = snapshot.backupCount ?? 0;
  const trackPending = monitoring || monitorRecovery !== null;
  const content = <>
        {snapshot.gate === "pending" && <p role="status">{L.rebootGatePending}</p>}
        {snapshot.gate === "unknown" && <p role="alert">{L.rebootGateUnknown}</p>}
        {snapshot.gate === "corrupt" && <div role="alert"><strong>{L.rebootGateCorruptTitle}</strong>
          <p>{L.pendingGateRepair}</p></div>}
        <PendingUninstallReviews {...reviewNavigation}
          onLocate={reviewNavigation?.onLocate && ((id, reference) => {
            if (inline) reviewNavigation.onLocate?.(id, reference);
            else reviewNavigation.onLocate?.(id, reference, releaseDialogOpener(dialogRef.current, reviewNavigation.restoreFallback));
          })}
          onEmptyFocus={() => refreshButton.current?.focus()} rules={rules} busy={busy} onGoOrphans={onGoOrphans} />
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
        {snapshot.migrations.map(move => {
          const { source, target, state, manual_only, copy_reminder } = move;
          const identity = repeated.has(source) ? `${source} → ${target}` : source;
          return (
            <div className="remova-inbox-item" key={`${source}\n${target}`}>
              <div><strong>{L.toolboxMigrate}</strong><p style={css.exactTarget}>{source} → {target}</p>
                <p>{migrationReminderText(move, L)}</p></div>
              {!manual_only && <div className="remova-inbox-actions">
                <button type="button" style={css.btnGhost} disabled={busy || dismissing}
                  aria-label={`${L.pendingOpenMove} ${identity}`}
                  onClick={() => onOpenTool({ tool: "migrate", migration: { source, target } })}>{L.pendingOpenMove}</button>
                {state === "copied" && copy_reminder && <button type="button" style={css.btnGhost}
                  aria-label={`${L.pendingReviewDismiss} ${identity}`} aria-disabled={dismissing || undefined}
                  disabled={busy} onClick={event => void dismiss(move, event.currentTarget)}>{L.pendingReviewDismiss}</button>}
              </div>}
            </div>
          );
        })}
        {dismissError && <p role="alert">{dismissError}</p>}
        <div aria-live="polite">{dismissed ? L.pendingMoveDismissed : dismissing ? L.pendingMoveDismissing : ""}</div>
        {loading && <p role="status">{L.loadingGeneric}</p>}
        {snapshot.incomplete ? <p role="status">{L.pendingSourcesIncomplete}</p>
          : !loading && snapshot.gate === "clear" && !trackPending && !snapshot.backupCount && !snapshot.migrations.length && <p>{L.pendingNoneOther}</p>}
        <button type="button" ref={refreshButton} style={css.btnGhost} disabled={busy} onClick={refresh}>{L.pendingRefresh}</button>
  </>;
  if (inline) return <>
    <TaskIntro title={L.introPending} hint={L.introPendingHint} art="report" />
    <section className="remova-settings-card inline-tasks" aria-label={L.homePending}>{content}</section>
  </>;
  const hintId = `${titleId}-hint`;
  return createPortal(
    <div className="remova-inbox-backdrop" style={{ zIndex: dialogLayer.overview }}>
      <div ref={dialogRef} className="remova-inbox" role="dialog" aria-modal="true" aria-labelledby={titleId} aria-describedby={hintId} tabIndex={-1}>
        <header className="remova-inbox-heading">
          <h2 id={titleId}><ToolGlyph name="inbox" size={24} />{L.homePending}</h2>
          <button type="button" style={css.btnGhost} onClick={onClose}>{L.pendingClose}</button>
        </header>
        <p id={hintId} style={css.muted}>{L.introPendingHint}</p>
        {content}
      </div>
    </div>,
    document.body,
  );
}
