import { AppStack } from "./AppStack";
import { ToolGlyph } from "./ToolIcons";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useDiagnostic } from "../hooks/useDiagnostic";
import { scanCancelled, useAssociationScan } from "../hooks/useAssociationScan";
import { useRequestSeq } from "../hooks/useRequestSeq";
import { currentLang, t } from "../i18n";
import { lookupFailure } from "../lib/scopedScan";
import { sourceLabel } from "../lib/format";
import { api } from "../lib/api";
import { requestConfirm } from "../lib/confirm";
import { dialogLayer, useDialogFocus } from "../lib/useDialogFocus";
import type { InstalledApp, InventoryAnchor, InventoryComparison, InventoryEntry, PreviousMatch } from "../types";
import "./Inspection.css";

function date(seconds: number | null) {
  return seconds ? new Date(seconds * 1000).toLocaleString(currentLang()) : t().unknownField;
}

function message(error: unknown) {
  const L = t();
  switch (String(error)) {
    case "inventory:limit": return L.inventoryLimit;
    case "inventory:rules": return L.inventoryRules;
    case "inventory:sources": return L.inventorySources;
    default: return L.inventoryRetry;
  }
}

export function matchesEntry(app: InstalledApp, entry: InventoryEntry) {
  return app.name === entry.name && app.publisher === entry.publisher &&
    app.version === entry.version && app.install_location === entry.location &&
    ((app.source === entry.source && app.registry_key === entry.registry_key) ||
      entry.aliases.includes(app.registry_key));
}

function currentInstallations(apps: InstalledApp[], view?: InventoryComparison) {
  const byKey = new Map<string, InstalledApp[]>();
  for (const app of apps) {
    const group = byKey.get(app.registry_key);
    if (group) group.push(app);
    else byKey.set(app.registry_key, [app]);
  }
  return view?.changes.map(({after,kind}) => {
    if (!after || kind === "review") return;
    for (const key of [after.registry_key, ...after.aliases]) {
      const app = byKey.get(key)?.find(candidate => matchesEntry(candidate, after));
      if (app) return app;
    }
  });
}

function Entry({ item }: { item: InventoryEntry }) {
  const L = t();
  const [expanded, setExpanded] = useState(false);
  const version = item.version && !item.name.includes(item.version) ? item.version : "";
  return <div className="inspect-record">
    <button className="inventory-entry" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
      <strong>{item.name}{version && " · " + version}</strong>
      <span>{item.publisher || (item.source === "HKCU" ? L.scopeUser : L.scopeMachine)}</span>
    </button>
    {expanded && <div className="inventory-meta">
      <code>{item.location || L.unknownField}</code>
      <small>{item.source === "HKCU" ? L.scopeUser : L.scopeMachine} · {sourceLabel(item.source,L)} · {item.registry_key.split("\\").pop()}</small>
    </div>}
  </div>;
}

function restoreRow(view: InventoryComparison, anchor: InventoryAnchor) {
  if (view.previous !== anchor.previous || view.state !== "ready" || view.coverage.status !== "complete") return -1;
  const entry = anchor.entry;
  const rows = view.changes.flatMap(({ kind, before }, i) =>
    kind === "missing" && before && before.source === entry.source && before.name === entry.name &&
    before.publisher === entry.publisher && before.registry_key === entry.registry_key && before.version === entry.version &&
    before.location === entry.location && before.aliases.length === entry.aliases.length &&
    before.aliases.every((alias, index) => alias === entry.aliases[index]) ? [i] : []);
  return rows.length === 1 ? rows[0] ?? -1 : -1;
}

export function InventoryWorkspace({ onBack, onOrphans, onSelect, apps, backLabel, onLocate, anchor }: {
  onLocate?: (id: string, anchor: InventoryAnchor) => void;
  anchor?: InventoryAnchor;
  backLabel?: string;
  onBack: () => void; onOrphans: () => void; onSelect: (app: InstalledApp) => void; apps: InstalledApp[];
}) {
  const L = t();
  const dialog = useRef<HTMLDivElement>(null);
  const session = useRef<string | null>(null);
  const writing = useRef(false);
  const [view, setView] = useState<InventoryComparison>();
  const [limit, setLimit] = useState(50);
  const [snapshotLimit, setSnapshotLimit] = useState(50);
  const [showSnapshot, setShowSnapshot] = useState(false);
  const [showStorage, setShowStorage] = useState(false);
  const installations = useMemo(() => currentInstallations(apps, view), [apps, view]);
  const [match, setMatch] = useState<{ row: number; result: PreviousMatch }>();
  const [busy, setBusy] = useState<"read" | "match" | "write" | null>("read");
  const [error, setError] = useDiagnostic();
  const { runReadOnly, cancelWithFeedback } = useAssociationScan();
  const pending = useRef<string | null>(null);
  const restore = useRef(anchor);
  const target = useRef<HTMLButtonElement>(null);
  const [returnRow, setReturnRow] = useState<number>();
  useLayoutEffect(() => {
    if (returnRow === undefined || busy || !restore.current) return;
    restore.current = undefined;
    const focus = document.activeElement;
    if (focus !== document.body && focus !== dialog.current && focus !== dialog.current?.querySelector("button")) return;
    (target.current ?? dialog.current?.querySelector("h1"))?.focus();
  }, [busy, returnRow]);
  const release = useCallback(() => {
    if (pending.current) void api.closeLeftoverLocator(pending.current).catch(() => {});
    pending.current = null;
  }, []);
  const { next, isCurrent, invalidate } = useRequestSeq();
  useDialogFocus(true, dialog, dialogLayer.overview, () => { if (!writing.current) onBack(); });
  const retire = useCallback(() => {
    release();
    if (session.current) void api.closeInventory(session.current).catch(() => {});
    session.current = null;
  }, [release]);
  const refresh = useCallback(async () => {
    const seq = next();
    retire();
    setView(undefined);
    setError(null);
    setLimit(50);
    setReturnRow(undefined);
    setSnapshotLimit(50);
    setShowStorage(false);
    setMatch(undefined);
    setBusy("read");
    try {
      const data = await runReadOnly(async id => {
        const result = await api.compareInventory(id);
        if (isCurrent(seq)) session.current = result.id;
        else void api.closeInventory(result.id).catch(() => {});
        return result;
      }, result => result.items.length);
      if (isCurrent(seq)) {
        if (restore.current) {
          const index = restoreRow(data, restore.current);
          setLimit(Math.max(50, index + 1));
          setReturnRow(index);
        }
        setShowSnapshot(false);
        setView(data);
      }
    } catch (e) {
      if (isCurrent(seq)) setError(() => message(e));
    } finally {
      if (isCurrent(seq)) setBusy(null);
    }
  }, [isCurrent, next, retire, runReadOnly, setError]);
  useEffect(() => {
    void refresh();
    return () => { invalidate(); retire(); };
  }, [invalidate, refresh, retire]);

  const missing = view?.state === "ready" ? view.changes.filter(c => c.kind === "missing").length : L.unknownField;
  const saveLabel = view?.state === "first" ? L.inventoryFirst : view?.state === "ready" ? L.inventoryReplace : L.inventoryRebuild;
  async function update(clear: boolean) {
    if (!view || busy || writing.current) return;
    const label = clear ? L.inventoryClear : saveLabel;
    if (!await requestConfirm({
      title: label, confirmLabel: label, cancelLabel: L.inventoryReviewBack,
      message: [view.state !== "first" && L.inventoryPrior + " · " + date(view.previous),
        view.state !== "first" && L.inventoryLost + " · " + missing,
        !clear && L.inventoryPrivacy, view.path].filter(Boolean).join("\n"),
    }) || view.id !== session.current || writing.current) return;
    writing.current = true;
    setBusy("write");
    const seq = next();
    try {
      await api.updateBaseline(view.id, clear);
      if (isCurrent(seq)) void refresh();
    } catch (e) {
      if (isCurrent(seq)) { retire(); setView(undefined); setError(() => message(e)); setBusy(null); }
    } finally { writing.current = false; }
  }
  async function check(row: number) {
    if (busy || !view) return;
    const seq = next();
    release();
    setBusy("match");
    setError(null);
    setMatch(undefined);
    try {
      const result = await runReadOnly(async id => {
        const value = await api.matchPrevious(view.id, row, id);
        if (typeof value === "object") {
          if (isCurrent(seq)) pending.current = value.match.candidate_id;
          else void api.closeLeftoverLocator(value.match.candidate_id).catch(() => {});
        }
        return value;
      }, () => 0);
      if (isCurrent(seq)) setMatch({ row, result });
    } catch (e) {
      if (isCurrent(seq)) {
        release();
        if (scanCancelled(e)) setError(() => t().scanCancelledIncomplete);
        else if (lookupFailure(e) === "busy") setError(() => t().taskBusy);
        else { retire(); setView(undefined); setError(() => message(e)); }
      }
    } finally { if (isCurrent(seq)) setBusy(null); }
  }
  const labels = { new: L.inventoryNew, changed: L.inventoryChanged, missing: L.inventoryMissing,
    information: L.inventoryInformation, review: L.inventoryReview };
  return createPortal(<div className="inspection-layer" style={{ zIndex: dialogLayer.overview }}>
    <div ref={dialog} className="inspection inventory-workspace" data-first={view?.state === "first" || undefined} role="dialog" aria-modal="true" aria-label={L.inventoryTitle}>
      <header><button disabled={busy === "write"} onClick={onBack}>← {backLabel ?? L.backSoftware}</button>
        <strong><ToolGlyph name="compare" size={21} />{L.inventoryTitle}</strong>
        <button disabled={!!busy} onClick={() => void refresh()}>{L.refreshEvidence}</button>
      </header>
      <div className="inventory-body">
        <article>
          <div role="status">{busy === "write" ? L.inventoryWriting : busy === "read" ? L.inventoryBusy :
            busy === "match" ? L.inventoryScanning : ""}</div>
          {busy === "match" && <button onClick={cancelWithFeedback}>{L.cancel}</button>}
          {returnRow === -1 && <p role="status">{L.inventoryRefreshed}</p>}
          {error && <p role="alert" className="inspect-note">{error}</p>}
          {view && <>
            <div className="home-overview page-summary inventory-intro">
              <AppStack variant="report" />
            {view.state === "first" ? <>
              <h1 tabIndex={-1}>{L.inventoryPurpose}</h1>
              <p>{L.inventoryFirstHint}</p>
            </> : <h1 tabIndex={-1}>{L.inventoryCompare}</h1>}
            {view.previous && <p>{L.inventoryPrior} · {date(view.previous)} → {date(view.captured_at)}</p>}
            {view.coverage.status !== "complete" && <p className="inspect-note">{L.inventoryStorePartial}</p>}
            {view.state !== "ready" && view.state !== "first" &&
              <p className="inspect-note">{view.state === "different" ? L.inventoryDifferent : L.inventoryDamaged}</p>}
            <div className="inventory-actions">
              <button className="main" disabled={!!busy} onClick={() => void update(false)}>{saveLabel}</button>
              {view.state !== "first" && <button disabled={!!busy} onClick={() => void update(true)}>{L.inventoryClear}</button>}
              <button disabled={busy === "write"} onClick={onOrphans}>{L.inventoryOrphans} →</button>
            </div>
            </div>
            {view.state === "ready" && <>
              {!!view.changes.length && <div className="inspect-counts">{Object.entries(labels).map(([kind, label]) => {
                const count = view.changes.filter(c => c.kind === kind).length;
                return count ? <span key={kind}>{label} · {count}</span> : null;
              })}</div>}
              {!view.changes.length && <p>{L.inventorySame}</p>}
              {view.changes.slice(0, limit).map((change, row) => {
                const app = installations?.[row];
                return <section className="inspect-block" key={row}>
                  <h2>{change.kind === "changed" ? [change.version_changed && L.inventoryVersion, change.moved && L.inventoryMoved].filter(Boolean).join(" · ") : labels[change.kind]}</h2>
                  {change.before && change.after && change.kind === "changed" ? <>
                    <Entry item={change.after} />
                    {change.version_changed && <p>{change.before.version || L.unknownField} → {change.after.version || L.unknownField}</p>}
                    {change.moved && <code>{change.before.location || L.unknownField} → {change.after.location || L.unknownField}</code>}
                  </> : <>
                    {change.before && <Entry item={change.before} />}
                    {change.after && <Entry item={change.after} />}
                  </>}
                  {app && <button disabled={!!busy} onClick={() => onSelect(app)}>{L.inventoryCurrentDetails}</button>}
                  {change.kind === "missing" && change.before?.location && view.coverage.status === "complete" &&
                    <button ref={returnRow === row ? target : undefined} disabled={!!busy} onClick={() => void check(row)}>{L.inventoryMatch}</button>}
                  {match?.row === row && <p role="status" className="inspect-note">{typeof match.result === "object" ?
                    L.inventoryMatchOk : match.result === "no_match" ? L.inventoryNoMatch :
                    match.result === "occupied" ? L.inventoryOccupied : L.inventoryIncomplete}</p>}
                  {onLocate && match?.row === row && typeof match.result === "object" &&
                    <button className="main" disabled={!!busy} onClick={() => {
                      if (!pending.current || !view.previous || !change.before) return;
                      const id = pending.current;
                      pending.current = null;
                      onLocate(id, { previous: view.previous, entry: change.before });
                    }}>{L.locateLeftover}</button>}
                </section>;
              })}
            </>}
            <details open={showSnapshot} onToggle={event => setShowSnapshot(event.currentTarget.open)}>
              <summary>{L.inventorySnapshot} · {view.items.length}</summary>
              <p>{date(view.captured_at)}</p>
              {showSnapshot && view.items.slice(0, snapshotLimit).map((item, i) => <Entry item={item} key={i} />)}
              {showSnapshot && view.items.length > snapshotLimit &&
                <button onClick={() => setSnapshotLimit(n => n + 100)}>{L.inventoryNext}</button>}
            </details>
            {view.changes.length > limit &&
              <button onClick={() => setLimit(n => n + 100)}>{L.inventoryNext}</button>}
            <details className="inventory-explainer" onToggle={e => setShowStorage(e.currentTarget.open)}>
              <summary>{L.inventoryStorage}</summary>
              <p>{L.inventoryScope}</p>
              <p>{L.inventoryPrivacy}</p>
              {showStorage && <code>{view.path}</code>}
            </details>
          </>}
        </article>
      </div>
    </div>
  </div>, document.body);
}
