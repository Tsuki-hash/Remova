import { useCallback, useId, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Deco } from "./ui/Glyph";
import { useVirtualizer } from "@tanstack/react-virtual";
import type { InstalledApp } from "../types";
import { formatSize, t } from "../i18n";
import { prettyAppName } from "../lib/format";
import { cssStyles as css } from "../styles";
import { AppRow } from "./AppRow";
import { useListViewportHeight } from "../hooks/useListViewportHeight";
import type { SortCol, CategoryId } from "../lib/categories";

// Use the same displayed name and whitespace rules as the checkbox.
const spokenName = (app: InstalledApp) =>
  prettyAppName(app.name, app.source).replace(/\s+/g, " ").trim().toLowerCase();

export function SoftwareListTable({
  filtered,
  returnRow,
  focusSearch,
  allApps,
  loading,
  q,
  category,
  onResetSearch,
  sortCol,
  sortDesc,
  selected,
  multi,
  batchMode = true,
  uninstallingKey,
  appKey,
  sizeOf,
  sortBy,
  selectApp,
  startUninstall,
  analyze,
  forceClean,
  doIgnoreApp,
  doIgnorePublisher,
  toggleMulti,
  setSelected,
}: {
  filtered: InstalledApp[];
  returnRow?: {current:string | null};
  focusSearch?: () => void;
  /** Unfiltered list — variant badges must not disappear with a search. */
  allApps?: InstalledApp[];
  loading: boolean;
  q: string;
  category: CategoryId;
  onResetSearch: () => void;
  sortCol: SortCol;
  sortDesc: boolean;
  selected: InstalledApp | null;
  multi: Set<string>;
  batchMode?: boolean;
  uninstallingKey: string | null;
  appKey: (a: InstalledApp) => string;
  sizeOf: (a: InstalledApp) => number;
  sortBy: (col: NonNullable<SortCol>) => void;
  selectApp: (a: InstalledApp) => void;
  startUninstall: (a: InstalledApp) => void;
  analyze: (a: InstalledApp) => void;
  forceClean: (a: InstalledApp) => void;
  doIgnoreApp: (a: InstalledApp) => void;
  doIgnorePublisher: (a: InstalledApp) => void;
  toggleMulti: (key: string) => void;
  setSelected: (a: InstalledApp | null) => void;
}) {
  const L = t();
  const listScrollRef = useRef<HTMLDivElement | null>(null);
  useListViewportHeight(listScrollRef);
  const [compactDates, setCompactDates] = useState(false);
  const [dateHelp, setDateHelp] = useState(false);
  const hintId = useId();
  // The details pane can change the table width without a window resize.
  useLayoutEffect(() => {
    const list = listScrollRef.current;
    if (!list) return;
    const measure = () => {
      const narrow = list.clientWidth > 0 && list.clientWidth <= 720;
      setCompactDates(narrow);
      if (narrow) setDateHelp(false);
    };
    measure();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(list);
    return () => observer?.disconnect();
  }, []);
  const columns = 3 + Number(batchMode) + Number(!compactDates);
 // Read `selected` via ref so `ensureSelected` stays referentially stable
 // and does not punch a hole through AppRow's memo when selection changes.
  const selectedRef = useRef(selected);
  selectedRef.current = selected;
  const ensureSelected = useCallback(
    (app: InstalledApp) => {
      // In the single-pane layout, selecting a row replaces the list.
      // A batch checkbox must leave both the viewport and focus in place.
      if (!selectedRef.current && !window.matchMedia?.("(max-width: 1020px)").matches) setSelected(app);
    },
    [setSelected],
  );
  const rowVirtualizer = useVirtualizer({
    count: filtered.length,
    getScrollElement: () => listScrollRef.current,
    estimateSize: () => 65,
    overscan: 12,
    getItemKey: (index) => filtered[index] ? appKey(filtered[index]) : index,
  });
  const virtualRows = rowVirtualizer.getVirtualItems();
  const totalSize = rowVirtualizer.getTotalSize();
  const pendingFocus = useRef<{ index: number; key: string; returning?:boolean } | null>(null);
  const returned = useRef<{ key: string; row: HTMLTableRowElement; list: InstalledApp[] } | null>(null);
  useLayoutEffect(() => {
    const release = (event: FocusEvent) => {
      if (returned.current && event.target !== returned.current.row) {
        returned.current = null;
        if (pendingFocus.current?.returning) pendingFocus.current = null;
      }
    };
    document.addEventListener("focusin", release);
    return () => document.removeEventListener("focusin", release);
  }, []);
  const focusRow = (index: number, app: InstalledApp) => {
    const row = listScrollRef.current?.querySelector<HTMLTableRowElement>(`tbody tr[data-index="${index}"]`);
    if (!row) return false;
    const returning=pendingFocus.current?.returning;
    pendingFocus.current = null;
    if (returning) {
      returned.current = { key: appKey(app), row, list: filtered };
      row.scrollIntoView?.({ block: "nearest" });
    }
    row.focus();
    if (returning) return true;
    if (!window.matchMedia?.("(max-width: 1020px)").matches && (!selected || appKey(selected) !== appKey(app))) {
      selectApp(app);
    }
    return true;
  };
  useLayoutEffect(() => {
    if (returnRow && returnRow.current!==null) {
      const key=returnRow.current;
      returnRow.current=null;
      pendingFocus.current={key,index:-1,returning:true};
    }
    // A refresh can land after the first focus restoration. Track the
    // installation through reordering, until focus moves elsewhere.
    const prior = returned.current;
    if (prior && prior.list !== filtered && !pendingFocus.current &&
        (document.activeElement === prior.row || !prior.row.isConnected && document.activeElement === document.body)) {
      pendingFocus.current = { key: prior.key, index: -1, returning: true };
    }
    const pending = pendingFocus.current;
    if (!pending) return;
    if (pending.returning) {
      const index=filtered.findIndex(row=>appKey(row)===pending.key);
      if (index<0) {
        pendingFocus.current=null;
        returned.current = null;
        focusSearch?.();
        return;
      }
      if (pending.index!==index) {
        pending.index=index;
        rowVirtualizer.scrollToIndex(index,{align:"auto"});
      }
    }
    const app = filtered[pending.index];
    if (!app || appKey(app) !== pending.key) {
      pendingFocus.current = null;
      return;
    }
    focusRow(pending.index, app);
  });
  const moveRow = (event: KeyboardEvent<HTMLTableSectionElement>) => {
    if (!(event.target instanceof HTMLTableRowElement) || event.target.dataset.index === undefined) return;
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    const index = Number(event.target.dataset.index) + (event.key === "ArrowUp" ? -1 : 1);
    const app = filtered[index];
    if (!app || focusRow(index, app)) return;
    pendingFocus.current = { index, key: appKey(app) };
    rowVirtualizer.scrollToIndex(index, { align: "auto" });
  };
  const selectedKey = selected && appKey(selected);
  const hasFilter = Boolean(q.trim() || category !== "all" || (allApps?.length && !filtered.length));
  // Same display name with a different registry record = multiple
  // install vectors. Rows stay separate (delete semantics unchanged); the
  // badge only tells the user why the same name appears twice.
  const variantSource = allApps ?? filtered;
  const variantCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const app of variantSource) {
      const name = spokenName(app);
      counts.set(name, (counts.get(name) ?? 0) + 1);
    }
    return counts;
  }, [variantSource]);
  const largestRegisteredSize = useMemo(
    () => filtered.reduce((largest, app) => Math.max(largest, app.estimated_size_kb), 0),
    [filtered],
  );

  const renderRow = (a: InstalledApp, index: number) => {
    const key = appKey(a);
    return (
      <AppRow
        key={key}
        index={index}
        rowRef={rowVirtualizer.measureElement}
        labels={L}
        multipleRows={filtered.length > 1}
        app={a}
        rowKey={key}
        selected={selectedKey === key}
        batchMode={batchMode}
        compactDates={compactDates}
        checked={multi.has(key)}
        sizeText={a.estimated_size_kb > 0 ? formatSize(a.estimated_size_kb) : "—"}
        sizeKb={sizeOf(a)}
        largestRegisteredSize={largestRegisteredSize}
        variantCount={variantCounts.get(spokenName(a)) ?? 1}
        uninstalling={uninstallingKey === key}
        onSelect={selectApp}
        onUninstall={startUninstall}
        onAnalyze={analyze}
        onForceClean={forceClean}
        onIgnoreApp={doIgnoreApp}
        onIgnorePub={doIgnorePublisher}
        onToggleMulti={toggleMulti}
        onEnsureSelected={ensureSelected}
      />
    );
  };

  return (
    <div ref={listScrollRef} style={css.scroll}>
      {loading && filtered.length === 0 && (
        <div style={{ padding: "12px 16px", display: "flex", flexDirection: "column", gap: 10 }}>
          {Array.from({ length: 8 }).map((_, i) => (
            <div key={i} className="remova-skeleton" style={{ height: 48, opacity: 1 - i * 0.08 }} />
          ))}
        </div>
      )}
      <table className="software-table" data-compact-dates={compactDates || undefined} style={css.table}>
        <colgroup>
          {batchMode && <col style={{ width: 40 }} />}
          <col />
          {!compactDates && <col style={{ width: 140 }} />}
          <col style={{ width: 116 }} />
          <col style={{ width: 138 }} />
        </colgroup>
        <thead>
          <tr>
            {batchMode && <th style={css.th} title={L.colSelected}>
              <Deco ch="✓" label={L.colSelected} />
            </th>}
            <th
              style={{ ...css.th, cursor: "pointer" }}
              onClick={() => sortBy("name")}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  sortBy("name");
                }
              }}
              tabIndex={0}
              aria-sort={sortCol === "name" ? (sortDesc ? "descending" : "ascending") : undefined}
              title={L.colName}
            >
              {L.colName} {sortCol === "name" ? (sortDesc ? "↓" : "↑") : ""}
            </th>
            {!compactDates && (
              <th scope="col" style={{ ...css.th, textAlign: "right", overflow: "visible" }}
                aria-sort={sortCol === "date" ? (sortDesc ? "descending" : "ascending") : undefined}>
                <button type="button" className="date-sort" onClick={() => sortBy("date")}>
                  {L.detailDate}<span aria-hidden="true">{sortCol === "date" ? (sortDesc ? " ↓" : " ↑") : ""}</span>
                </button>
                <button type="button" className="date-info" aria-label={L.installDateInfo}
                  aria-expanded={dateHelp} aria-controls={dateHelp ? hintId : undefined}
                  onClick={() => setDateHelp(open => !open)}
                  onBlur={() => setDateHelp(false)}
                  onKeyDown={event => {
                    if (event.key === "Escape" && dateHelp) {
                      event.stopPropagation();
                      setDateHelp(false);
                    }
                  }}>i</button>
                {dateHelp && <span id={hintId} role="note" className="date-hint">{L.installDateHint}</span>}
              </th>
            )}
            <th
              style={{ ...css.th, cursor: "pointer", textAlign: "right" as const }}
              onClick={() => sortBy("size")}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  sortBy("size");
                }
              }}
              tabIndex={0}
              aria-sort={sortCol === "size" ? (sortDesc ? "descending" : "ascending") : undefined}
            >
              {L.detailRegisteredSize} {sortCol === "size" ? (sortDesc ? "↓" : "↑") : ""}
            </th>
            <th style={{ ...css.th, textAlign: "right" as const }}>{L.actionCol}</th>
          </tr>
        </thead>
        <tbody onKeyDown={moveRow}>
          {filtered.length === 0 && !loading && (
            <tr>
              <td
                colSpan={columns}
                style={{ ...css.td, color: "var(--muted)", textAlign: "center" as const, padding: 28 }}
              >
                {hasFilter ? L.emptySearch : L.emptyList}
                {hasFilter && (
                  <div style={{ marginTop: 8 }}><button type="button" style={css.btnGhost} onClick={onResetSearch}>
                    {L.clearSoftwareSearch}
                  </button></div>
                )}
              </td>
            </tr>
          )}
          {virtualRows.length > 0 && (
            <>
              {virtualRows[0] && virtualRows[0].start > 0 && (
                <tr aria-hidden style={{ height: virtualRows[0].start }}>
                  <td colSpan={columns} style={{ padding: 0, border: "none" }} />
                </tr>
              )}
              {virtualRows.map((vr) => {
                const app = filtered[vr.index];
                return app ? renderRow(app, vr.index) : null;
              })}
              {(() => {
                const last = virtualRows[virtualRows.length - 1];
                if (!last) return null;
                const pad = totalSize - last.end;
                return pad > 0 ? (
                  <tr aria-hidden style={{ height: pad }}>
                    <td colSpan={columns} style={{ padding: 0, border: "none" }} />
                  </tr>
                ) : null;
              })()}
            </>
          )}
        </tbody>
      </table>
    </div>
  );
}
