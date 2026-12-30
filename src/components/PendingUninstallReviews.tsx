import { useEffect, useMemo, useRef, useState } from "react";
import { t } from "../i18n";
import { api, type PendingUninstallReview, type PendingUninstallReviewStatus } from "../lib/api";
import { cssStyles as css } from "../styles";
import { requestConfirmEx } from "../lib/confirm";
import { toast } from "../lib/toast";

import { sharePendingRead, usePendingScope } from "../lib/pendingSources";

export const readReviews = sharePendingRead(async () => api.pendingUninstallReviews());

type Props = {
  busy: boolean;
  onGoOrphans: () => void;
  showEmpty?: boolean;
  compact?: boolean;
  rules?: import("../lib/api").IgnoreLists;
};

export function PendingUninstallReviews(props: Props) {
  // Clear the preceding projection synchronously, including when a reload
  // has to wait for an operation to finish. Never send rule text to the DOM.
  const projection = useMemo(() => JSON.stringify(props.rules), [props.rules]);
  return <ReminderList key={projection} {...props} />;
}

function ReminderList({ busy, onGoOrphans, compact, showEmpty = false, rules }: Props) {
  const L = t();
  const [rows, setRows] = useState<PendingUninstallReview[]>([]);
  const [statuses, setStatuses] = useState<Record<number, PendingUninstallReviewStatus>>({});
  const [active, setActive] = useState<number | null>(null);
  const [loadError, setLoadError] = useState<"unavailable" | "corrupt" | null>(null);
  const [resetting, setResetting] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const scope = usePendingScope(rules);
  const hiddenNames = useMemo(() => new Set(rules?.names.map(name => name.trim().toLowerCase())), [rules]);
  const [retry, setRetry] = useState(0);
  const operation = useRef(false);
  useEffect(() => {
    if (busy || active !== null || resetting) return;
    let live = true;
    void (async () => {
      try {
        const data = await readReviews(scope);
        if (!live) return;
        setRows(data ?? []);
        setLoadError(null);
      } catch (error) {
        if (!live) return;
        setRows([]);
        setStatuses({});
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

  async function review(id: number, dismiss: boolean) {
    if (busy || operation.current) return;
    operation.current = true;
    setActive(id);
    try {
      if (dismiss) {
        await api.dismissPendingUninstallReview(id);
        setRows(current => current.filter(row => row.id !== id));
        setStatuses(current => {
          const rest = { ...current };
          delete rest[id];
          return rest;
        });
      } else {
        const status = await api.checkPendingUninstallReview(id);
        setStatuses(current => ({ ...current, [id]: status }));
      }
    } catch {
      setStatuses(current => ({ ...current, [id]: "unverified" }));
    } finally {
      operation.current = false;
      setActive(null);
    }
  }

  if (!rows.length && !loadError && !showEmpty) return null;
  const labels: Record<PendingUninstallReviewStatus, string> = {
    awaiting_restart: L.pendingReviewAwaitRestart,
    installed: L.pendingReviewInstalled,
    removed: L.pendingReviewRemoved,
    unverified: L.pendingReviewUnverified,
  };
  const Container = compact && !loadError ? "details" : "section";
  return (
    <Container aria-label={L.pendingReviewTitle} style={{ ...css.card, marginBottom: 10, padding: compact ? "9px 14px" : 12 }}>
      {compact && !loadError ? <summary style={{ cursor: "pointer", fontWeight: 600 }}>{L.pendingReviewTitle} · {rows.length}</summary>
        : <strong>{L.pendingReviewTitle}</strong>}
      {showEmpty && !loadError && !rows.length && <p role="status">
        {loaded ? L.pendingNoUninstallReview : busy ? L.taskBusy : L.loadingGeneric}
      </p>}
      {loadError && <p role="status">
        {L.pendingReviewLoadFailed}{" "}
        <button type="button" style={css.btnGhost} disabled={busy || resetting} onClick={() => setRetry(value => value + 1)}>{L.retry}</button>
        {loadError === "corrupt" && <button type="button" style={css.btnGhost} disabled={busy || resetting}
          onClick={() => void resetReviews()}>{L.pendingReviewReset}</button>}
      </p>}
      {rows.map(row => {
        const status = statuses[row.id];
        const hidden = row.hidden || hiddenNames.has(row.name.trim().toLowerCase());
        return <div key={row.id} style={{ display: "flex", flexWrap: "wrap", gap: 8, alignItems: "center", marginTop: 8 }}>
          <div role="status" style={{ flex: "1 1 240px", overflowWrap: "anywhere" }}>
            <strong>{hidden ? L.backendAppIgnored : [row.name, row.version].filter(Boolean).join(" · ")}</strong>
            <div style={css.muted}>{active === row.id ? L.loadingGeneric : status ? labels[status] : L.pendingReviewHint}</div>
          </div>
          <button type="button" style={css.btnGhost} disabled={busy || active !== null}
            onClick={() => void review(row.id, false)}>{L.pendingReviewCheck}</button>
          {status === "removed" && <button type="button" style={css.btnGhost} onClick={onGoOrphans}>{L.navOrphans}</button>}
          <button type="button" style={css.btnGhost} disabled={busy || active !== null}
            onClick={() => void review(row.id, true)}>{L.pendingReviewDismiss}</button>
        </div>;
      })}
    </Container>
  );
}
