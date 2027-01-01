import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { t } from "../i18n";
import { api, type PendingUninstallReview, type PendingUninstallReviewStatus } from "../lib/api";
import { cssStyles as css } from "../styles";
import { requestConfirmEx } from "../lib/confirm";
import { lookupFailure } from "../lib/scopedScan";
import { useAssociationScan } from "../hooks/useAssociationScan";
import { toast } from "../lib/toast";

import { readManualRefresh, sharePendingRead, usePendingRefresh, usePendingScope } from "../lib/pendingSources";

export const readReviews = sharePendingRead(async () => api.pendingUninstallReviews());

export type ReviewNavigation = {
  onLocate?: (id: string, reference: string, restoreOpener?: () => void) => void;
  restoreOpener?: () => void;
  restoreFallback?: () => void;
  returnRef?: string;
  onReturned?: () => void;
};

const keyOf = (row: PendingUninstallReview) => `${row.id}:${row.review_ref ?? ""}`;

type Props = ReviewNavigation & {
  busy: boolean;
  onGoOrphans: () => void;
  showEmpty?: boolean;
  onEmptyFocus?: () => void;
  compact?: boolean;
  rules?: import("../lib/api").IgnoreLists;
};

export function PendingUninstallReviews(props: Props) {
  // Clear the preceding projection synchronously, including when a reload
  // has to wait for an operation to finish. Never send rule text to the DOM.
  const projection = useMemo(() => JSON.stringify(props.rules), [props.rules]);
  return <ReminderList key={projection} {...props} />;
}

function ReminderList({ onLocate, returnRef, onReturned, onEmptyFocus, busy, onGoOrphans, compact, showEmpty = false, rules }: Props) {
  const L = t();
  const [rows, setRows] = useState<PendingUninstallReview[]>([]);
  const [loadError, setLoadError] = useState<"unavailable" | "corrupt" | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [statuses, setStatuses] = useState<Record<string, PendingUninstallReviewStatus>>({});
  const [notice, setNotice] = useState<{ key: string; text: () => string }>();
  const [locating, setLocating] = useState(false);
  const { runReadOnly, cancelWithFeedback } = useAssociationScan();
  const checkButton = useRef<HTMLButtonElement>(null);
  const title = useRef<HTMLElement>(null);
  const mounted = useRef(false);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  useLayoutEffect(() => {
    if (!returnRef || !loaded || busy) return;
    const target = checkButton.current ?? title.current;
    const disappearing = !rows.length && !loadError && !showEmpty;
    const panel = target?.closest("details");
    if (panel) panel.open = true;
    const focus = document.activeElement;
    if (focus === document.body || focus === target?.closest('[role="dialog"]')?.querySelector("button")) {
      if (target && !disappearing) target.focus();
      else onEmptyFocus?.();
    }
    onReturned?.();
  }, [returnRef, loaded, busy, onReturned, onEmptyFocus, rows.length, loadError, showEmpty]);
  const [active, setActive] = useState<number | null>(null);
  const [resetting, setResetting] = useState(false);
  const scope = usePendingScope(rules);
  const hiddenNames = useMemo(() => new Set(rules?.names.map(name => name.trim().toLowerCase())), [rules]);
  const [retry, setRetry] = useState(0);
  const operation = useRef(false);
  const [dismissError, setDismissError] = useState<string | null>(null);
  // Refresh retires reads, but must not unmount the owner of a pending write.
  const refresh = usePendingRefresh();
  const [seenRefresh, setSeenRefresh] = useState(refresh);
  if (refresh !== seenRefresh) {
    setSeenRefresh(refresh);
    setStatuses({});
    setNotice(undefined);
    setDismissError(null);
  }
  const dismissButtons = useRef(new Map<number, HTMLButtonElement>());
  const focusAfter = useRef<{ id: number; index: number; opener: HTMLButtonElement; waitForRead: boolean } | null>(null);
  useLayoutEffect(() => {
    const next = focusAfter.current;
    if (!next || active !== null || (next.waitForRead && next.opener.isConnected)) return;
    focusAfter.current = null;
    if (!next.opener.isConnected && document.activeElement !== document.body) return;
    if (next.opener.isConnected && document.activeElement !== next.opener) return;
    const row = rows.find(item => item.id === next.id) ?? rows[Math.min(next.index, rows.length - 1)];
    const button = row && dismissButtons.current.get(row.id);
    if (!button) {
      onEmptyFocus?.();
      return;
    }
    button.focus({ preventScroll: true });
    // Focus the surviving row immediately. A delayed native reload can then
    // replace that button, so keep the intent only while it still has focus.
    if (next.waitForRead && document.activeElement === button) {
      focusAfter.current = { ...next, id: row.id, opener: button };
    }
  }, [active, rows, onEmptyFocus]);
  useEffect(() => {
    if (busy || active !== null || resetting) return;
    let live = true;
    const finishRead = () => {
      const pending = focusAfter.current;
      if (!pending) return;
      if (document.activeElement !== pending.opener) focusAfter.current = null;
      else pending.waitForRead = false;
    };
    void (async () => {
      try {
        const data = await readReviews(scope);
        if (!live) return;
        // The native write can replace every reference, including the next row.
        finishRead();
        setRows([...(data ?? [])]);
        const keys = new Set(data?.map(keyOf));
        setNotice(current => current && keys.has(current.key) ? current : undefined);
        setDismissError(current => current !== null && keys.has(current) ? current : null);
        setStatuses(current => Object.fromEntries(Object.entries(current).filter(([key]) => keys.has(key))));
        setLoadError(null);
      } catch (error) {
        if (!live) return;
        finishRead();
        setRows([]);
        setNotice(undefined);
        setStatuses({});
        setDismissError(null);
        const code = error instanceof Error ? error.message : error;
        setLoadError(code === "pending_review:corrupt" ? "corrupt" : "unavailable");
      } finally {
        if (live) setLoaded(true);
      }
    })();
    return () => { live = false; };
  }, [busy, active, resetting, retry, scope]);

  async function resetReviews() {
    if (busy || operation.current || loadError !== "corrupt") return;
    operation.current = true;
    setResetting(true);
    try {
      const { ok } = await requestConfirmEx({
        title: L.pendingReviewReset,
        message: L.pendingReviewResetConfirm,
        confirmLabel: L.pendingReviewReset,
        danger: true,
      });
      if (ok) await api.resetCorruptUninstallReviews(ok);
    } catch {
      toast.error(t().pendingReviewResetFailed);
    } finally {
      operation.current = false;
      setResetting(false);
    }
  }

  async function locate(row: PendingUninstallReview) {
    const ref = row.review_ref;
    if (!onLocate || !ref || operation.current || busy) return;
    operation.current = true;
    const key = keyOf(row);
    setActive(row.id);
    setNotice(undefined);
    setLocating(true);
    const currentRead = () => mounted.current && refresh === readManualRefresh();
    let hint: string | undefined;
    try {
      const result = await runReadOnly(async scan => {
        const response = await api.matchPendingInstall(row.id, ref, scan);
        if (typeof response === "object") hint = response.match.candidate_id;
        return response;
      }, () => 0);
      if (!currentRead()) return;
      if (hint) {
        onLocate(hint, ref);
        hint = undefined;
      } else {
        setNotice({ key, text: () => result === "no_match" ? t().inventoryNoMatch :
          result === "occupied" ? t().inventoryOccupied : t().inventoryIncomplete });
      }
    } catch (error) {
      if (!currentRead()) return;
      const reason = lookupFailure(error);
      if (reason === "cancelled") setNotice({ key, text: () => t().scanCancelledIncomplete });
      else if (reason === "busy") setNotice({ key, text: () => t().taskBusy });
      else {
        const status = await api.checkPendingUninstallReview(row.id, ref).catch(() => "unverified" as const);
        if (!currentRead()) return;
        setStatuses(current => ({ ...current, [key]: status }));
        setNotice({ key, text: () => reason === "stale" ? t().locatorStale : t().inventoryIncomplete });
      }
    } finally {
      if (hint) void api.closeLeftoverLocator(hint).catch(() => {});
      operation.current = false;
      setActive(null);
      setLocating(false);
    }
  }

  async function review(row: PendingUninstallReview, dismiss: boolean) {
    const { id, review_ref } = row;
    const key = keyOf(row);
    if (busy || operation.current) return;
    operation.current = true;
    const opener = dismissButtons.current.get(id);
    const focused = dismiss && opener === document.activeElement;
    setDismissError(null);
    setNotice(undefined);
    setActive(id);
    try {
      if (dismiss) {
        await api.dismissPendingUninstallReview(id, review_ref);
        setRows(current => current.filter(row => row.id !== id));
        setStatuses(current => {
          const rest = { ...current };
          delete rest[key];
          return rest;
        });
      } else {
        const status = await api.checkPendingUninstallReview(id, review_ref);
        if (refresh !== readManualRefresh()) return;
        setStatuses(current => ({ ...current, [key]: status }));
      }
    } catch {
      if (dismiss) setDismissError(key);
      else if (refresh === readManualRefresh()) setStatuses(current => ({ ...current, [key]: "unverified" }));
    } finally {
      if (focused && opener && document.activeElement === opener) {
        focusAfter.current = { id, index: rows.findIndex(row => row.id === id), opener, waitForRead: true };
      }
      operation.current = false;
      setActive(null);
    }
  }

  if (!rows.length && !loadError && !showEmpty && !returnRef) return null;
  const labels: Record<PendingUninstallReviewStatus, string> = {
    awaiting_restart: L.pendingReviewAwaitRestart,
    installed: L.pendingReviewInstalled,
    removed: L.pendingReviewRemoved,
    unverified: L.pendingReviewUnverified,
  };
  const names = rows.map(row => row.hidden || hiddenNames.has(row.name.trim().toLowerCase())
    ? L.backendAppIgnored : [row.name, row.version].filter(Boolean).join(" · "));
  const counts = new Map<string, number>();
  for (const name of names) counts.set(name, (counts.get(name) ?? 0) + 1);
  const Container = compact && !loadError ? "details" : "section";
  return (
    <Container aria-label={L.pendingReviewTitle} style={{ ...css.card, marginBottom: 10, padding: compact ? "9px 14px" : 12 }}>
      {compact && !loadError ? <summary ref={title} style={{ cursor: "pointer", fontWeight: 600 }}>{L.pendingReviewTitle} · {rows.length}</summary>
        : <strong ref={title} tabIndex={-1}>{L.pendingReviewTitle}</strong>}
      {showEmpty && !loadError && !rows.length && <p role="status">
        {loaded ? L.pendingNoUninstallReview : busy ? L.taskBusy : L.loadingGeneric}
      </p>}
      {loadError && <p role="status">
        {L.pendingReviewLoadFailed}{" "}
        <button type="button" style={css.btnGhost} disabled={busy || resetting} onClick={() => setRetry(value => value + 1)}>{L.retry}</button>
        {loadError === "corrupt" && <button type="button" style={css.btnGhost} disabled={busy || resetting}
          onClick={() => void resetReviews()}>{L.pendingReviewReset}</button>}
      </p>}
      {rows.map((row, index) => {
        const name = names[index]!;
        const label = counts.get(name)! > 1 ? name + " · #" + row.id : name;
        const action = (text: string) => rows.length > 1 ? text + " · " + label : text;
        const key = keyOf(row);
        const status = statuses[key];
        const hidden = row.hidden || hiddenNames.has(row.name.trim().toLowerCase());
        return <div key={key} style={{ display: "flex", flexWrap: "wrap", gap: 8, alignItems: "center", marginTop: 8 }}>
          <div role="status" style={{ flex: "1 1 240px", overflowWrap: "anywhere" }}>
            <strong>{label}</strong>
            {!hidden && <div style={css.muted}>{active === row.id ? locating ? L.inventoryScanning : L.loadingGeneric : status ? labels[status] : L.pendingReviewHint}</div>}
            {!hidden && notice?.key === key && <div>{notice.text()}</div>}
          </div>
          {!hidden && <button type="button" style={css.btnGhost} disabled={busy || active !== null}
            aria-label={action(L.pendingReviewCheck)} ref={returnRef && returnRef === row.review_ref ? checkButton : undefined}
            onClick={() => void review(row, false)}>{L.pendingReviewCheck}</button>}
          {active === row.id && locating && <button onClick={cancelWithFeedback}>{L.cancel}</button>}
          {!hidden && status === "removed" && (row.has_location && row.review_ref && onLocate ?
            <button type="button" aria-label={action(L.pendingLocate)} disabled={busy || active !== null} onClick={() => void locate(row)}>{L.pendingLocate}</button> :
            <button type="button" style={css.btnGhost} aria-label={action(L.navOrphans)} onClick={onGoOrphans}>{L.navOrphans}</button>)}
          <button type="button" style={css.btnGhost} disabled={busy} aria-disabled={active !== null || undefined}
            aria-label={action(L.pendingReviewDismiss)} ref={button => { if (button) dismissButtons.current.set(row.id, button); else dismissButtons.current.delete(row.id); }}
            onClick={() => void review(row, true)}>{L.pendingReviewDismiss}</button>
          {dismissError === key && <span role="alert">{L.pendingReviewDismissFailed}</span>}
        </div>;
      })}
    </Container>
  );
}
