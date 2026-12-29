import { AppStack } from "./AppStack";
import { BackupMembers, memberMessage, MemberReceipt } from "./BackupMembers";
import {useMemberCopy} from "../hooks/useMemberCopy";
import {getConfirm} from "../lib/confirm";
import { ToolTitle, ToolEmpty } from "./MoreToolCard";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { BackButton } from "./ui/BackButton";
import { currentLang, formatSize, t } from "../i18n";
import { cssStyles as css } from "../styles";
import type { RestorePreview } from "../lib/api";
import { backupDeleteExpectation, backupRetentionExpiry, backupSessionLabel, backupSessionStatus, canPreviewBackup, type BackupSession } from "../lib/backupSession";
import { ToolGlyph } from "./ToolIcons";
import "./RestorePanel.css";

type ActionFocus = { opener: HTMLButtonElement; nearby: string[] };

export function RestorePanel({
  sessions,
  memberCopy,
  loading,
  loadError,
  onReload,
  onRetryPreview,
  preview,
  previewLoading,
  previewError,
  pick,
  setPick,
  busy: restoreBusy,
  msgs,
  resultName,
  runningRestore,
  cancelRequested,
  onCancelRestore,
  onRun,
  onDelete,
  onOpenFolder,
  onClose,
}: {
  sessions: BackupSession[];
  memberCopy?: ReturnType<typeof useMemberCopy>;
  loading?: boolean;
  loadError?: string | null;
  onReload?: () => void;
  onRetryPreview?: () => void;
  preview?: RestorePreview | null;
  previewLoading?: boolean;
  previewError?: string | null;
  pick: string;
  setPick: (v: string) => void;
  busy: boolean;
  msgs: string[];
  resultName?: string;
  runningRestore?: string | null;
  cancelRequested?: boolean;
  onCancelRestore?: () => void;
  onRun: () => void | Promise<void>;
  onDelete: (name: string) => void | Promise<void>;
  onOpenFolder?: (folder: string) => void | Promise<void>;
  onClose: () => void;
}) {
  const L = t();
  const labelFor = (name: string) => backupSessionLabel(name, {
    npm: L.restoreSourceNpm, firewall: L.restoreSourceFirewall, fallback: L.restoreSourceUnknown,
  });
  const panel = useRef<HTMLDivElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const localCopy=useMemberCopy();
  const {copying,setCopying,receipts,clear,record,claimFocus}=memberCopy ?? localCopy;
  const busy = restoreBusy || copying;
  const [actionFocus, setActionFocus] = useState<ActionFocus | null>(null);
  useLayoutEffect(() => {
    if (busy || !actionFocus) return;
    setActionFocus(null);
    const { opener, nearby } = actionFocus;
    if (opener.ownerDocument.activeElement !== opener.ownerDocument.body) return;
    if (opener.isConnected && !opener.disabled) {
      opener.focus();
      return;
    }
    const rows = new Map(Array.from(panel.current?.querySelectorAll<HTMLElement>("[data-backup-session]") ?? [],
      (row) => [row.dataset.backupSession, row]));
    for (const name of nearby) {
      const control = rows.get(name)?.querySelector<HTMLElement>("input:enabled, button:enabled");
      if (control) {
        control.focus();
        return;
      }
    }
    title.current?.focus();
  }, [actionFocus, busy]);

  const actFrom = async (opener: HTMLButtonElement, action: () => void | Promise<void>, nearby: string[] = []) => {
    try {
      await action();
    } finally {
      setActionFocus({ opener, nearby });
    }
  };

  // Re-render at the first native retention boundary, even if the panel
  // stays open. Native code checks the clock again inside the write lock.
  const [clock, setClock] = useState(Date.now);
  useEffect(() => {
    const deadlines = sessions.map(backupRetentionExpiry).filter((x): x is number => x !== null && x * 1000 > clock);
    if (!deadlines.length) return;
    const next = deadlines.reduce((a, b) => Math.min(a, b));
    const timer = setTimeout(() => setClock(Date.now()), Math.max(1, Math.min(2_147_483_647, next*1000 - Date.now())));
    return () => clearTimeout(timer);
  }, [clock,sessions]);
  const selectedExpiry = sessions.find(s => s.name === pick)?.expires_at_unix;
  const past = typeof selectedExpiry === "number" && selectedExpiry > 0 && selectedExpiry * 1000 <= clock;
  const orderedSessions = [...sessions].sort((a, b) =>
    (backupRetentionExpiry(a) ?? Number.MAX_SAFE_INTEGER) - (backupRetentionExpiry(b) ?? Number.MAX_SAFE_INTEGER));
  const groups = [
    { title: L.restoreSelect, sessions: orderedSessions.filter(canPreviewBackup) },
    { title: L.restoreOtherBackups, sessions: orderedSessions.filter(session => !canPreviewBackup(session)) },
  ];
  const displayedSessions = groups.flatMap(group => group.sessions);
  const locale = currentLang() === "zh" ? "zh-CN" : "en-US";
  const selected = sessions.some(session => session.name === pick && canPreviewBackup(session));
  const selectedPreview = selected && preview?.name === pick ? preview : null;
  // The list name alone cannot identify a replaced session. Only the
  // matching preview can own a retry or replace the browsing controls.
  const currentReceipt=selectedPreview ? receipts.find(item=>item.label===pick &&
    (item.review ?? item.version)===(selectedPreview.review_version ?? selectedPreview.member_version)) : undefined;
  const selectable=new Set(sessions.filter(canPreviewBackup).map(session=>session.name));
  const visibleReceipts=receipts.filter(item=>item.label===pick || !selectable.has(item.label));
  const retry=(event:React.MouseEvent<HTMLButtonElement>|undefined,list:boolean)=>{
    if(getConfirm())return;
    const active=document.activeElement;
    if(active===document.body || active===event?.currentTarget)title.current?.focus();
    if(list){onReload?.();return;}
    if(currentReceipt)clear(currentReceipt.operation);
    (onRetryPreview ?? onReload)?.();
  };
  const retryPreview=(event?:React.MouseEvent<HTMLButtonElement>)=>retry(event,false);
  const canRestore = !busy && !loading && !loadError && !previewLoading && !previewError && !!selectedPreview
    && (!selectedPreview.manual_file_restore || selectedPreview.registry > 0 || selectedPreview.path_entries > 0);
  const availability = {
    verified: "",
    pending_verification: L.restoreSessionPending,
    unsealed: L.restoreSessionUnsealed,
    requires_admin: L.restoreSessionRequiresAdmin,
    missing_metadata: L.restoreSessionMissingMetadata,
    unknown: L.restoreSessionUnknown,
    invalid: L.restoreSessionInvalid,
    legacy: L.restoreSessionLegacy,
  };
  const statusOrder = { missing: 0, blocked: 0, unverified: 0, existing: 1, resumable: 2, available: 3 };
  const targetLabels = { missing: L.restoreTargetMissing, blocked: L.restoreTargetBlocked, unverified: L.restoreTargetUnverified,
    existing: L.restoreTargetExisting, resumable: L.restoreTargetResumable, available: L.restoreTargetAvailable };
  const previewEntries = [...(selectedPreview?.entries ?? [])]
    .sort((a, b) => statusOrder[a.status] - statusOrder[b.status]);
  return (
    <div ref={panel} className="remova-restore" style={css.card}>
      <div className="remova-restore-header home-overview page-summary">
        <AppStack variant="report" />
        <div>
          <ToolTitle tool="restore" ref={title} tabIndex={-1}>{L.safetyVaultTitle}</ToolTitle>
          <p>{L.safetyVaultHint}</p>
        </div>
        <BackButton disabled={busy} onClick={onClose} />
      </div>
      {runningRestore && (
        <div style={{ display: "flex", alignItems: "center", gap: 8, marginBottom: 8 }}>
          <span role="status">{cancelRequested ? L.restoreCancelling : L.restoreRunning(labelFor(runningRestore))}</span>
          <button style={css.btnGhost} disabled={cancelRequested} onClick={onCancelRestore}>{L.restoreCancel}</button>
        </div>
      )}
      {loadError && (
        <div role="alert">
          <span>{L.restoreLoadFailed}: {loadError}</span>
          <button style={css.btnGhost} disabled={busy} onClick={event=>retry(event,true)}>{L.manageReload}</button>
        </div>
      )}
      {loading ? <div role="status" style={css.muted}>{L.loadingGeneric}</div>
        : sessions.length === 0 && !loadError ? <ToolEmpty>{L.restoreNoSessions}</ToolEmpty> : null}
      {sessions.length > 0 && <div className="remova-restore-groups">
        {groups.filter(group => group.sessions.length > 0).map(group => (
          <div key={group.title}>
            <h3 className="remova-restore-group-title">{group.title} <span>{group.sessions.length}</span></h3>
            {group.sessions.map((s) => {
              const status = backupSessionStatus(s);
              const verified = selectedPreview?.name === s.name;
              const size = s.size_kb ?? (verified ? selectedPreview.size_kb : null);
              const date = /^\d{10}$/.test(s.created_at)
                ? new Date(Number(s.created_at) * 1000).toLocaleString(currentLang() === "zh" ? "zh-CN" : "en-US")
                : s.created_at || "—";
              const label = labelFor(s.name);
              const folder = s.folder;
              const expiry = backupRetentionExpiry(s);
              const expiryDate = expiry === null ? null : new Date(expiry * 1000).toLocaleString(locale);
              const details = <span className="remova-restore-row-text">
                <strong title={s.name}>{label}</strong>
                <span className="remova-restore-meta">{L.restoreCreated} {date}{size != null && ` · ${formatSize(size)}`}</span>
                {expiryDate && expiry !== null && <span className="remova-restore-meta">
                  {expiry * 1000 <= clock ? L.restoreRetentionPassed(expiryDate) : L.restoreRetentionEnds(expiryDate)}
                </span>}
                {expiry !== null && expiry * 1000 <= clock ? <span className="remova-restore-reason">{L.memberExpired}</span> : availability[status] && !verified && <span className="remova-restore-reason" data-pending={status === "pending_verification"}>{availability[status]}</span>}
              </span>;
              return (
              <div
                key={s.name}
                data-backup-session={s.name}
                className="remova-restore-row"
                data-selected={pick === s.name || undefined}
              >
                {canPreviewBackup(s) ? <label className="remova-restore-row-main">
                  <input
                    type="radio"
                    name="restore-session"
                    checked={pick === s.name}
                    disabled={busy}
                    onChange={() => setPick(s.name)}
                  />
                  {details}
                </label> : <div className="remova-restore-row-main"><ToolGlyph name="folder" size={18} />{details}</div>}
                {folder && status !== "unsealed" && onOpenFolder && <button
                  className="remova-restore-folder"
                  style={css.btnGhost}
                  disabled={busy}
                  aria-label={`${L.restoreOpenFolder} · ${label} · ${date}`}
                  onClick={() => void onOpenFolder(folder)}
                >
                  <ToolGlyph name="folder" size={16} /> {L.restoreOpenFolder}
                </button>}
                {backupDeleteExpectation(s, verified) && <button
                  style={{ ...css.btnGhost, height: 26, padding: "0 8px", color: "var(--danger-text)" }}
                  disabled={busy}
                  aria-label={[L.deleteSession + ": " + label, date, label !== s.name && s.name].filter(Boolean).join(" · ")}
                  onClick={(event) => {
                    const index = displayedSessions.indexOf(s);
                    const nearby = [...displayedSessions.slice(index + 1), ...displayedSessions.slice(0, index).reverse()].map(({ name }) => name);
                    void actFrom(event.currentTarget, () => onDelete(s.name), nearby);
                  }}
                >
                  {L.deleteSession}
                </button>}
              </div>
            ); })}
          </div>
        ))}
      </div>}
      {visibleReceipts.map(receipt=><MemberReceipt key={receipt.operation} outcome={receipt} busy={busy} claimFocus={claimFocus}
        refresh={receipt===currentReceipt && !past && !loadError ? retryPreview : undefined}/>)}
      {selected && !loadError && <section aria-label={L.restorePreviewTitle} style={{ marginTop: 12, paddingTop: 10, borderTop: "1px solid var(--border)" }}>
        <strong>{L.restorePreviewTitle}</strong>
        {previewLoading ? <p role="status" style={css.muted}>{L.loadingGeneric}</p>
          : previewError ? <div role="alert" style={{ marginTop: 8 }}>
            {L.restoreLoadFailed}: {previewError}
            <button style={css.btnGhost} disabled={busy} onClick={retryPreview}>{L.manageReload}</button>
          </div> : selectedPreview && <>
            <p style={{ margin: "8px 0" }}>{L.restorePreviewSummary(selectedPreview.files, selectedPreview.registry, selectedPreview.path_entries)}</p>
            {selectedPreview.existing > 0 && <p style={{ color: "var(--warn-ink)", margin: "6px 0" }}>{L.restoreConflict(selectedPreview.existing)}</p>}
            {!!selectedPreview.resumable && <p style={css.muted}>{L.restoreResumable(selectedPreview.resumable)}</p>}
            {selectedPreview.manual_file_restore
              ? <p role="status" style={{ color: "var(--warn-ink)", margin: "6px 0" }}>
                {selectedPreview.files_need_newer_windows ? L.restoreManualFilesOnWindows : L.restoreManualFiles}
              </p>
              : selectedPreview.unavailable > 0 && <p style={{ color: "var(--warn-ink)", margin: "6px 0" }}>{L.restoreUnavailable(selectedPreview.unavailable)}</p>}
            <p style={{ ...css.muted, fontSize: 12, lineHeight: 1.5, margin: "6px 0" }}>{L.restorePreviewHint}</p>
            {!currentReceipt && selectedPreview.member_version && !selectedPreview.manual_file_restore &&
              <BackupMembers key={selectedPreview.member_version} version={selectedPreview.member_version}
                label={selectedPreview.name} expired={past} onReceipt={receipt=>record({...receipt,review:selectedPreview.review_version})}
                focusSession={()=> (panel.current?.querySelector<HTMLInputElement>("input:checked") ?? title.current)?.focus()}
                busy={busy} setCopying={setCopying} refresh={retryPreview}/>}
            {selectedPreview.member_notice && selectedPreview.member_notice !== "member:expired" &&
              <p role="status" style={css.muted}>{memberMessage(selectedPreview.member_notice)}</p>}
            {previewEntries.length < selectedPreview.files && <p style={css.muted}>{L.restorePreviewLimited(previewEntries.length, selectedPreview.files)}</p>}
            {previewEntries.length > 0 && <details open={selectedPreview.existing > 0 || !!selectedPreview.resumable || selectedPreview.unavailable > 0} style={{ marginTop: 8 }}>
              <summary style={{ cursor: "pointer" }}>{L.restoreTargets}</summary>
              <ul style={{ listStyle: "none", margin: "6px 0", padding: 0, maxHeight: 220, overflow: "auto" }}>
                {previewEntries.map((entry, index) => <li key={`${entry.target}-${index}`} style={{ display: "flex", flexWrap: "wrap", gap: 8, padding: "6px 8px", borderBottom: "1px solid var(--border)",
                  borderLeft: entry.status === "available" ? undefined : "3px solid var(--warn-ink)", background: entry.status === "available" ? undefined : "var(--surface-2)" }}>
                  <span style={{ ...css.exactTarget, flex: "1 1 240px", minWidth: 0, fontSize: 12 }}>
                    {entry.target}
                    {entry.backup_entry && <span style={{ ...css.exactTarget, display: "block", color: "var(--muted)" }}>
                      {L.restoreBackupEntry(entry.backup_entry)}
                    </span>}
                  </span>
                  <span style={{ color: entry.status === "available" ? "var(--muted)" : "var(--warn-ink)", fontWeight: entry.status === "available" ? 400 : 650 }}>
                    {targetLabels[entry.status]}
                  </span>
                </li>)}
              </ul>
            </details>}
          </>}
        <button
          style={{ ...css.btn, height: 32, opacity: canRestore ? 1 : 0.5, marginTop: 8 }}
          disabled={!canRestore}
          onClick={(event) => void actFrom(event.currentTarget, onRun)}
        >
          {L.restoreRun}
        </button>
      </section>}
      {msgs.length > 0 && (
        <div style={{ marginTop: 10 }}>
          <strong role="status">{resultName ? `${L.restoreResult}: ${labelFor(resultName)}` : L.restoreResult}</strong>
          <pre
            style={{
              margin: "6px 0 0",
              whiteSpace: "pre-wrap",
              fontSize: 12,
              color: "var(--muted)",
              maxHeight: 240,
              overflow: "auto",
            }}
          >
            {msgs.join("\n")}
          </pre>
        </div>
      )}
    </div>
  );
}
