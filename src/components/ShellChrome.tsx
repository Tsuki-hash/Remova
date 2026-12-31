import type { UpdateInfo } from "../lib/updateCheck";
import { openUpdateDownload } from "../lib/updateCheck";
import { manualUpdateMessage } from "../lib/format";
import { ToolGlyph } from "./ToolIcons";
import { t } from "../i18n";
import { useCallback, useId, useLayoutEffect, useRef, useState } from "react";
import {
  installUpdate,
  progressAnnouncement,
  updateErrorMessage,
  type UpdateProgress,
} from "../lib/installUpdate";
import { dialogLayer, replaceDialogOpener, useDialogFocus } from "../lib/useDialogFocus";
import { UPDATE_BUSY } from "../lib/nativeActivity";
import { toast } from "../lib/toast";
import { useRequestSeq } from "../hooks/useRequestSeq";

const linkBtn = {
  border: "none",
  background: "transparent",
  color: "var(--accent)",
  cursor: "pointer",
  fontSize: 12,
  padding: 0,
  fontWeight: 650,
} as const;

/** Off-screen live region: announced but never painted. */
const visuallyHidden = {
  position: "absolute",
  width: 1,
  height: 1,
  margin: -1,
  padding: 0,
  overflow: "hidden",
  clip: "rect(0 0 0 0)",
  whiteSpace: "nowrap",
  border: 0,
} as const;

export function ShellStatus({
  disk,
  admin,
  onElevate,
  busy = false,
}: {
  disk: string;
  admin: boolean | null;
  onElevate: () => void;
  busy?: boolean;
}) {
  const L = t();
  return (
    <>
      {disk && <span title={L.disk}>{disk}</span>}
      {admin && <span className="shell-privilege" title={L.permissionAdmin}>
        <ToolGlyph name="shield" /><span className="remova-navigation-label">{L.permissionAdmin}</span>
      </span>}
      {admin === false && (
        <button type="button" disabled={busy} title={L.adminChipHint} aria-label={L.nonAdmin} onClick={onElevate}>
          <ToolGlyph name="shield" /><span className="remova-navigation-label">{L.nonAdmin}</span>
        </button>
      )}
    </>
  );
}

export function ShellFooter({
  updateInfo,
  updateOperationRef,
  checkingUpdate,
  onCheckUpdate,
  selectedCount,
  totalCount,
  estimating,
  estimateLabel,
  monitoring,
  busyRef,
  updateBlocked,
  updateBlockedReason,
}: {
  updateInfo: UpdateInfo | null;
  checkingUpdate?: boolean;
  updateOperationRef?: {current: "check" | AbortController | null};
  onCheckUpdate?: () => void;
  selectedCount?: number;
  totalCount?: number;
  estimating?: boolean;
  estimateLabel?: string;
  monitoring?: boolean;
  busyRef?: { current: boolean };
  updateBlocked?: boolean;
  /** localized reason for the blocked state — the real blocker, not a guess */
  updateBlockedReason?: string;
}) {
  const L = t();
  const { next: nextDownload, isCurrent: isCurrentDownload, invalidate: invalidateDownload } = useRequestSeq();
  useLayoutEffect(() => invalidateDownload, [updateInfo, checkingUpdate, invalidateDownload]);
  const [expired, setExpired] = useState<UpdateInfo | null>(null);
  const stale = !!expired && (!updateInfo || expired === updateInfo);
  const checkRef = useRef<HTMLButtonElement>(null);
  const [progress, setProgress] = useState<UpdateProgress | null>(null);
  const blockedReasonId = useId();
  const overlayRef = useRef<HTMLDivElement>(null);
  // Same dialog contract as every other modal: focus moves in, Tab cycles,
  // focus is restored on close. Escape is swallowed on purpose — an update
  // that was already confirmed must not be cancellable from the backdrop.
  useDialogFocus(!!progress, overlayRef, dialogLayer.update);
  const installing = useRef<AbortController | null>(null);
  useLayoutEffect(() => () => {
    const pending = installing.current;
    installing.current = null;
    if (pending && updateOperationRef?.current === pending) updateOperationRef.current = null;
    pending?.abort();
  }, [updateInfo, busyRef, updateOperationRef]);
  const downloadRef = useRef<HTMLButtonElement>(null);
  const installRef = useRef<HTMLButtonElement>(null);
  const replaceFocusedCheck = useRef(false);
  const focusUpdateAction = useCallback(() => {
    const install = installRef.current;
    const action = install && !install.disabled ? install : downloadRef.current;
    replaceFocusedCheck.current = !action || action.disabled;
    if (action && !action.disabled) action.focus();
  }, []);
  const registerCheck = useCallback((node: HTMLButtonElement | null) => {
    if (!node && checkRef.current) {
      replaceFocusedCheck.current = document.activeElement === checkRef.current;
      replaceDialogOpener(checkRef.current, focusUpdateAction);
    }
    checkRef.current = node;
  }, [focusUpdateAction]);
  useLayoutEffect(() => {
    if (!replaceFocusedCheck.current || checkingUpdate) return;
    replaceFocusedCheck.current = false;
    if (document.activeElement !== document.body || document.querySelector('[aria-modal="true"], dialog[open]')) return;
    focusUpdateAction();
  }, [stale, updateInfo, checkingUpdate, focusUpdateAction]);
  const [returnFocus, setReturnFocus] = useState<{ opener: HTMLButtonElement; release: UpdateInfo } | null>(null);
  // The progress overlay disables its opener before the dialog can remember it.
  // Restore only after the controls have settled, without overriding another view.
  useLayoutEffect(() => {
    if (!returnFocus || progress) return;
    setReturnFocus(null);
    const { opener, release } = returnFocus;
    const doc = opener.ownerDocument;
    if (release !== updateInfo || installing.current ||
        doc.activeElement !== doc.body || doc.querySelector('[aria-modal="true"]')) return;
    if (stale) checkRef.current?.focus();
    else if (opener.isConnected) (opener.disabled ? downloadRef.current : opener)?.focus();
  }, [returnFocus, progress, updateInfo, stale]);

  const blocked = useRef(false);
  blocked.current = Boolean(updateBlocked);
  const onInstall = async (opener: HTMLButtonElement) => {
    if (!updateInfo || !busyRef || installing.current || checkingUpdate || updateOperationRef?.current) return;
    const hadFocus = opener.ownerDocument.activeElement === opener;
    const attempt = new AbortController();
    if (updateOperationRef) updateOperationRef.current = attempt;
    installing.current = attempt;
    try {
      await installUpdate(updateInfo, busyRef, () => blocked.current, setProgress, attempt.signal);
    } catch (e) {
      if (attempt.signal.aborted) return;
      const raw = e instanceof Error ? e.message : typeof e === "string" ? e : String(e);
      const L = t();
      if (raw === "update:version_changed" || raw === "update:assets") {
        invalidateDownload();
        setExpired(updateInfo);
        toast.error(updateErrorMessage(e), { sticky: true });
      } else if (raw === "cleanup:interrupted") {
        toast.error(L.writerInterrupted, { sticky: true });
      } else if (raw === UPDATE_BUSY) {
        // Nothing failed — another task holds the slot. Not an error.
        toast.info(L.taskBusy);
      } else {
        const msg = updateErrorMessage(e);
        // A detail identical to the headline reads as a stutter — only add
        // it when it actually says something more.
        if (msg === L.versionInstallFailed) {
          toast.error(msg, { sticky: true });
        } else {
          toast.error(L.versionInstallFailed, { detail: msg, sticky: true });
        }
      }
    } finally {
      if (updateOperationRef?.current === attempt) updateOperationRef.current = null;
      if (installing.current === attempt) {
        installing.current = null;
        if (hadFocus) setReturnFocus({ opener, release: updateInfo });
      }
    }
  };
  const disabledReason = progress
    ? progressAnnouncement(progress, L)
    : updateBlocked
      ? (updateBlockedReason ?? L.monitorRunning)
      : undefined;
  return (
    <>
      {progress && (
        <div style={{ position: "fixed", inset: 0, zIndex: dialogLayer.update, background: "rgba(0,0,0,.65)", display: "grid", placeItems: "center", animation: "remova-fade-in var(--dur-float) var(--ease-standard)" }}>
          <div ref={overlayRef} tabIndex={-1} role="dialog" aria-modal="true" aria-label={L.versionInstall}
            style={{
              background: "var(--surface-elevated)",
              color: "var(--fg)",
              padding: 24,
              borderRadius: 12,
              border: "1px solid var(--border)",
              boxShadow: "var(--shadow-float)",
            }}>
            {/* Screen readers get the stepped announcement (hidden); the
                visible line keeps the exact raw percent — no doubled %. */}
            <span aria-live="polite" style={visuallyHidden}>
              {progressAnnouncement(progress, L)}
            </span>
            {progress.phase === "checking"
              ? L.versionCheck
              : progress.phase === "installing"
                ? L.versionInstalling
                : L.versionDownloading}
            {progress.percent !== undefined && ` ${progress.percent}%`}
          </div>
        </div>
      )}
      {checkingUpdate && <span role="status" aria-label={L.versionCheck}>{L.versionChecking}</span>}
      {stale && <button type="button" ref={registerCheck} style={linkBtn}
        aria-disabled={checkingUpdate || undefined} onClick={checkingUpdate ? undefined : onCheckUpdate}>
        {L.versionCheck}
      </button>}
      {!stale && updateInfo?.installInApp && busyRef && (
        <button
          style={disabledReason ? { ...linkBtn, opacity: 0.55, cursor: "not-allowed" } : linkBtn}
          ref={installRef}
          disabled={!!progress || updateBlocked || checkingUpdate}
          title={disabledReason}
          aria-describedby={disabledReason ? blockedReasonId : undefined}
          onClick={event => void onInstall(event.currentTarget)}
        >
          {L.versionInstall} v{updateInfo.version}
        </button>
      )}
      {!stale && updateInfo?.installInApp && disabledReason && (
        <span id={blockedReasonId} style={{ color: "var(--muted)", fontSize: 12 }}>{disabledReason}</span>
      )}
      {!stale && updateInfo && (
        <button
          ref={downloadRef}
          disabled={!!progress || checkingUpdate}
          style={linkBtn}
          title={updateInfo.installInApp ? L.versionDownloadHint : manualUpdateMessage(updateInfo.manualReason)}
          aria-description={updateInfo.installInApp ? undefined : manualUpdateMessage(updateInfo.manualReason)}
          onClick={() => {
            if (checkingUpdate || updateOperationRef?.current === "check") return;
            const id = nextDownload();
            const current = () => isCurrentDownload(id);
            void openUpdateDownload(updateInfo, current).catch(() => {
              if (current()) toast.error(t().versionDownloadOpenFailed);
            });
          }}
        >
          {L.versionDownload} v{updateInfo.version}
        </button>
      )}
      {selectedCount !== undefined && <span>{L.footerSelected(selectedCount)}</span>}
      {totalCount !== undefined && <span>{L.footerTotal(totalCount)}</span>}
      {estimating && estimateLabel && <span style={{ color: "var(--accent)" }}>{estimateLabel}</span>}
      {monitoring && <span>{L.monitorRunning}</span>}
    </>
  );
}
