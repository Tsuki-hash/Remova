import { AppStack } from "./AppStack";
import { requestBackupSession } from "../lib/backupSessionNavigation";
import { ToolTitle } from "./MoreToolCard";
import { useMemo, useLayoutEffect, useRef, useState } from "react";
import { BackButton } from "./ui/BackButton";
import { t } from "../i18n";
import { VirtualList } from "./ui/VirtualList";
import { cssStyles as css } from "../styles";
import { historyIndex, historyRecordDetail, historyWhen } from "../lib/historyRecord";

export type HistoryRow = {
  id: string;
  app_name: string;
  deleted: number;
  failed: number;
  skipped?: number;
  /** Rows written before these fields existed leave them undefined. */
  delayed?: number;
  aborted?: boolean;
  backup_dir: string;
  created_at?: string;
};

function dayKey(raw?: string): string {
  return historyWhen(raw).slice(0, 10);
}

export function HistoryPanel({
  primary,
  history,
  histQ,
  setHistQ,
  onDelete,
  onClearAll,
  onExport,
  onClose,
  loading,
  loadError,
  corruptRows = 0,
  mutating,
  onReload,
}: {
  primary?: boolean;
  history: HistoryRow[];
  histQ: string;
  setHistQ: (v: string) => void;
  onDelete: (id: string | string[]) => void;
  onClearAll: () => void;
  onExport?: () => void;
  onClose: () => void;
  loading?: boolean;
  loadError?: string | null;
  corruptRows?: number;
  /** A delete/clear is running; destructive controls stay disabled. */
  mutating?: boolean;
  onReload?: () => void;
}) {
  const L = t();
  const empty = history.length === 0 && corruptRows === 0;
  const q = histQ.trim().toLowerCase();
  const index = useMemo(()=>historyIndex(history,L),[history,L]);
  const rows = useMemo(() => history.filter(h => !q || h.app_name.toLowerCase().includes(q)), [history, q]);
  const [selection, setSelection] = useState<{ rows: HistoryRow[]; ids: Set<string> }>();
  // Only the displayed projection owns its selection. Search, refresh and
  // privacy changes all produce a new row set, even if names are identical.
  const picked = selection?.rows === rows ? selection.ids : undefined;
  const search = useRef<HTMLInputElement>(null);
  const viewport = useRef<HTMLDivElement>(null);
  const deleteButtons = useRef(new Map<string, HTMLButtonElement>());
  const deletionFocus = useRef<{
    id: string; index: number; opener: HTMLButtonElement; history: HistoryRow[];
  } | null>(null);

  useLayoutEffect(() => {
    const request = deletionFocus.current;
    if (!request || loading || mutating || history === request.history) return;
    deletionFocus.current = null;
    if (history.some(row => row.id === request.id)) return;
    const doc = request.opener.ownerDocument;
    if (doc.activeElement !== doc.body && doc.activeElement !== request.opener) return;
    const adjacent = rows[request.index] ?? rows.at(-1);
    const button = adjacent ? deleteButtons.current.get(adjacent.id) : undefined;
    (button ?? viewport.current ?? search.current)?.focus();
  }, [history, loading, mutating, rows]);

  const groups: { day: string; items: HistoryRow[] }[] = [];
  for (const h of rows) {
    const day = dayKey(h.created_at) || L.historyDayUnknown;
    const last = groups[groups.length - 1];
    if (last && last.day === day) last.items.push(h);
    else groups.push({ day, items: [h] });
  }
 // flatten day headers + entries into one windowed list.
  type HistoryUnit =
    | { kind: "header"; day: string; first: string }
    | { kind: "entry"; h: HistoryRow; idx: number };
  const units: HistoryUnit[] = [];
  for (const g of groups) {
    units.push({ kind: "header", day: g.day, first: g.items[0]!.id });
    g.items.forEach((h, idx) => units.push({ kind: "entry", h, idx }));
  }

  return (
    <>
    {primary && <section className="home-overview page-summary">
      <AppStack variant="report" />
      <h2>{loading ? L.loadingGeneric : loadError || corruptRows ? L.historyTitle : L.historyTotal(history.length)}</h2>
      <p>{L.historyIndependent}</p>
    </section>}
    <div style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }}>
      <div className="remova-tool-heading">
        {!primary && <ToolTitle tool="history">{L.historyTitle}</ToolTitle>}
        <input
          ref={search}
          style={{ ...css.input, maxWidth: 220, height: 32, marginRight: "auto" }}
          aria-label={L.historySearch}
          placeholder={L.historySearch}
          value={histQ}
          onChange={(e) => setHistQ(e.target.value)}
        />
        {onReload && !loadError && <button type="button" style={css.btnGhost}
          disabled={loading || mutating} onClick={onReload}>{L.manageReload}</button>}
        {picked?.size ? <button type="button" style={{...css.btnGhost,color:"var(--danger-text)"}}
          disabled={loading || mutating} onClick={()=>onDelete(rows.filter(row=>picked.has(row.id)).map(row=>row.id))}>
          {L.historyRemoveSelected(picked.size)}
        </button> : null}
        {onExport && (
          <button type="button" style={{ ...css.btnGhost, height: 30 }}
            disabled={loading || !!loadError || empty || mutating}
            onClick={onExport}>
            {L.exportHistoryAllCsv}
          </button>
        )}
        <button
          style={{
            ...css.btnGhost,
            height: 30,
            color: "var(--danger-text)",
            opacity: loading || !!loadError || empty || mutating ? 0.5 : 1,
          }}
          disabled={loading || !!loadError || empty || mutating}
          onClick={onClearAll}
        >
          {L.clearHistory}
        </button>
        {!primary && <BackButton onClick={onClose} />}
      </div>
      {!loading && !loadError && corruptRows > 0 && <p role="alert">{L.historyPartial(corruptRows)}</p>}
      {loading ? <p role="status" style={css.muted}>{L.loadingGeneric}</p>
        : loadError ? <div role="alert" style={{ marginTop: 12, overflowWrap: "anywhere" }}>
          <span>{loadError}</span>
          <button style={css.btnGhost} onClick={onReload}>{L.manageReload}</button>
        </div> : <VirtualList
        viewportRef={viewport}
        items={units}
        height={280}
        estimateSize={72}
        rowGap={6}
        listRole
        ariaLabel={L.historyTitle}
        empty={<div style={css.muted}>{histQ ? L.emptySearch : corruptRows > 0 ? L.historyUnreadable : L.noHistory}</div>}
        keyOf={(u) =>
          u.kind === "header" ? `day-${u.day}-${u.first}` : u.h.id || `${u.h.app_name}-${u.h.created_at || u.idx}`
        }
        renderItem={(u) =>
          u.kind === "header" ? (
            <div
              role="heading"
              aria-level={3}
              style={{
                fontSize: 11,
                fontWeight: 700,
                color: "var(--muted)",
                letterSpacing: 0.4,
                padding: "6px 0 4px",
              }}
            >
              {u.day}
            </div>
          ) : (
            <div
              style={{
                display: "flex",
                gap: 10,
                alignItems: "center",
                flexWrap: "wrap",
                padding: "8px 10px",
                borderRadius: 8,
                border: "1px solid var(--border)",
                background: "var(--surface-2)",
              }}
            >
              <input type="checkbox" aria-label={L.historySelect(u.h.app_name, historyRecordDetail(u.h, history, L, index))}
                checked={picked?.has(u.h.id) ?? false} disabled={mutating || loading}
                onChange={event => {
                  const ids = new Set(picked);
                  if (event.currentTarget.checked) ids.add(u.h.id);
                  else ids.delete(u.h.id);
                  setSelection({ rows, ids });
                }} />
              <div style={{ minWidth: 0, flex: 1 }}>
                <div style={{ fontWeight: 600 }}>{u.h.app_name}</div>
                <div style={{ ...css.muted, fontFamily: "var(--mono)", fontSize: 11.5 }}>
                  {historyWhen(u.h.created_at) ? `${historyWhen(u.h.created_at)} · ` : ""}
                  {L.histRow(u.h.deleted, u.h.failed)}
                  {typeof u.h.skipped === "number" && u.h.skipped > 0
                    ? ` · ${L.reportSkipped} ${u.h.skipped}`
                    : ""}
                  {/* An aborted run and a reboot-deferred one both end at 0/0;
                      without these labels the history cannot tell them apart. */}
                  {u.h.aborted ? ` · ${L.histAborted}` : ""}
                  {typeof u.h.delayed === "number" && u.h.delayed > 0
                    ? ` · ${L.histDelayed(u.h.delayed)}`
                    : ""}
                  {typeof u.h.aborted !== "boolean" && typeof u.h.delayed !== "number"
                    ? ` · ${L.histLegacy}`
                    : ""}
                </div>
              </div>
              {u.h.backup_dir?.split(/[\\/]/).filter(Boolean).at(-1) && <button type="button"
                style={css.btnGhost} disabled={mutating}
                onClick={() => requestBackupSession(u.h.backup_dir.split(/[\\/]/).filter(Boolean).at(-1)!)}>
                {L.homeShowBackup}
              </button>}
              <button
                ref={button => {
                  if (button) deleteButtons.current.set(u.h.id, button);
                  else deleteButtons.current.delete(u.h.id);
                }}
                style={{ ...css.btnGhost, height: 26, padding: "0 8px", color: "var(--danger-text)" }}
                aria-label={L.deleteHistoryFor(u.h.app_name, historyRecordDetail(u.h, history, L,index))}
                disabled={mutating}
                onClick={({ currentTarget }) => {
                  deletionFocus.current = currentTarget.ownerDocument.activeElement === currentTarget
                    ? { id: u.h.id, index: rows.indexOf(u.h), opener: currentTarget, history }
                    : null;
                  onDelete(u.h.id);
                }}
              >
                {L.deleteHistory}
              </button>
            </div>
          )
        }
      />}
    </div>
    </>
  );
}
