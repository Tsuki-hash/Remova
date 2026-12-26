import { cleanupItemKey, cleanupKindLabel } from "../lib/cleanupPlan";
import { memo, useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { CloseGlyph, Deco } from "./ui/Glyph";
import { useVirtualizer } from "@tanstack/react-virtual";
import { currentLang, t } from "../i18n";
import { cssStyles as css } from "../styles";
import { LeftoverSummaryBar } from "./LeftoverSummaryBar";
import { LocalItemIcon } from "./AppIcon";
import { OrphanOriginGroups } from "./OrphanOriginGroups";
import {
  bucketItem,
  canSelectCleanup,
  groupByOrigin,
  isKeepItem,
  isSuggestItem,
  leftoverReasonLine,
  summarizeLeftovers,
} from "../lib/decision";
import { filterItemsByBucket, linkedBucketLabelKey } from "../lib/linkedItems";
import { backendText } from "../lib/backendText";
import { api } from "../lib/api";
import { formatError } from "../lib/format";
import { toast } from "../lib/toast";
import { evidenceText } from "../lib/evidenceText";
import type { LinkedBucketId } from "../lib/linkedItems";
import type { CleanupItem, InstalledApp, ScanResult } from "../types";
import "./SoftwareDetails.css";
import { useListViewportHeight } from "../hooks/useListViewportHeight";

type LeftoverRowProps = {
  language: ReturnType<typeof currentLang>;
  it: CleanupItem;
  checked: boolean;
  disabled: boolean;
  note: string | undefined;
  onTogglePath: (path: string) => void;
  evidenceExpanded: boolean;
  evidenceId: string;
  onEvidence: (key: string, trigger: HTMLButtonElement) => void;
};

/** Memoized row so virtual-list parent re-renders skip unchanged items. */
const LeftoverRow = memo(function LeftoverRow({
  it,
  checked,
  disabled,
  note,
  onTogglePath,
  evidenceExpanded,
  evidenceId,
  onEvidence,
}: LeftoverRowProps) {
  const L = t();
  const reasonLine = leftoverReasonLine(it, L);
  const noted = Boolean(note);
  return (
    <div
      className="software-leftover-row"
      onClick={(event) => {
        const selection = window.getSelection();
        if (disabled || (event.target as Element).closest("input,button,a,label") || (selection && !selection.isCollapsed)) return;
        onTogglePath(cleanupItemKey(it));
      }}
      style={{
        display: "grid",
        gridTemplateColumns: "28px 20px minmax(0, 1fr) var(--leftover-columns)",
        gap: 8,
        alignItems: "start",
        padding: "12px 14px",
        borderBottom: "1px solid var(--border)",
        boxShadow: it.risk === "high"
          ? "inset 3px 0 0 var(--danger)"
          : noted
            ? "inset 3px 0 0 var(--accent)"
            : undefined,
        background: noted ? "var(--accent-soft)" : undefined,
        cursor: disabled ? undefined : "pointer",
      }}
    >
      <div>
        <input
          type="checkbox"
          aria-label={it.kind === "path" ? [cleanupKindLabel(it, L), it.path].join(" · ") : it.path}
          checked={checked}
          disabled={disabled}
          onChange={() => { if (!disabled) onTogglePath(cleanupItemKey(it)); }}
        />
      </div>
      <LocalItemIcon path={it.path} kind={it.kind} size={20} />
      <div style={{ minWidth: 0, overflow: "hidden" }}>
        <span
          className="ell"
          style={{
            display: "block",
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
            fontSize: 13,
          }}
          title={it.path}
        >
          {it.path}
        </span>
        <div style={{ fontSize: 11.5, color: "var(--muted)", marginTop: 2, lineHeight: 1.4 }}>
          {reasonLine}
          {it.reason ? ` · ${backendText(it.reason, "scan")}` : ""}
        </div>
        {note && (
          <div
            style={{
              fontSize: 11.5,
              color: "var(--accent-text)",
              marginTop: 2,
              lineHeight: 1.4,
              fontWeight: 500,
            }}
          >
            <Deco ch="✦" /> {note}
            <span style={{ color: "var(--muted)" }}> · {L.aiDisclaimer}</span>
          </div>
        )}
      </div>
      <div className="software-leftover-types">
        <span style={css.sourceBadge}>{cleanupKindLabel(it, L)}</span>
        {it.shared && (
          <span
            style={{
              ...css.sourceBadge,
              marginLeft: 6,
              color: "var(--warn-ink)",
              borderColor: "var(--warn)",
            }}
            title={L.sharedHint}
          >
            {L.badgeShared}
          </span>
        )}
        {it.user_data && (
          <span
            style={{
              ...css.sourceBadge,
              marginLeft: 6,
              color: "var(--danger-text)",
              borderColor: "var(--danger)",
            }}
            title={L.userDataHint}
          >
            {L.badgeUserData}
          </span>
        )}
        {it.user_library && (
          <span
            style={{
              ...css.sourceBadge,
              marginLeft: 6,
 // `--mid` never existed — the fallback amber was
 // unreadable on light panels as text (≈1.75:1).
              color: "var(--warn-ink)",
              borderColor: "var(--warn)",
            }}
            title={L.userLibraryHint}
          >
            {L.badgeUserLibrary}
          </span>
        )}
      </div>
      <div
        className="software-leftover-status"
        style={{
          color:
            it.risk === "high"
              ? "var(--danger-text)"
              : it.risk === "medium" || it.confidence !== "confirmed"
                ? "var(--warn-ink)"
                : "var(--muted)",
          fontWeight: 500,
          fontSize: 11.5,
        }}
      >
        <span className="software-leftover-dot" aria-hidden style={{ background: it.risk === "high" ? "var(--danger-text)" : it.risk === "medium" || it.confidence !== "confirmed" ? "var(--warn-ink)" : "var(--ok-ink)" }} />
        {it.risk === "high"
          ? L.riskHigh
          : it.risk === "medium"
            ? L.riskMedium
            : it.confidence === "confirmed"
              ? L.confirmed
              : it.score >= 30
                ? L.suspected
                : L.low}
      </div>
      <div style={{ display: "flex", justifyContent: "center" }}>
        <button
          style={{ ...css.btnGhost, display: "inline-flex", alignItems: "center", justifyContent: "center", height: 20, width: 32, padding: 0, borderColor: "transparent", color: "var(--muted)" }}
          aria-label={`${L.orphanEvidenceTitle}: ${cleanupKindLabel(it,L)} — ${it.path}`}
          aria-expanded={evidenceExpanded}
          aria-controls={evidenceId}
          onClick={(event) => onEvidence(cleanupItemKey(it), event.currentTarget)}
        >
          <Deco ch="ⓘ" />
        </button>
      </div>
    </div>
  );
});

type Props = {
  scan: ScanResult;
  scanning: boolean;
  selectedPaths: Set<string>;
  evidence: string | null;
  aiNotes: Record<string, string>;
  orphanLabel: string;
  onTogglePath: (path: string) => void;
  onSelectVisible?: (paths: string[], selected: boolean) => void;
  onEvidence: (key: string | null) => void;
  /** Filter leftovers by linked bucket (detail-panel drill-down). */
  kindFilter?: LinkedBucketId | null;
  filterApp?: InstalledApp | null;
  onClearKindFilter?: () => void;
  riskFilter?: "confirm" | "keep" | null;
  onSelectSafe?: () => void;
  onShowConfirm?: () => void;
  onShowKeep?: () => void;
};

/** Leftover list + summary + optional orphan origin groups (virtualized). */
export function ScanLeftoversView({
  scan,
  scanning,
  selectedPaths,
  evidence,
  aiNotes,
  orphanLabel,
  onTogglePath,
  onSelectVisible,
  onEvidence,
  kindFilter,
  filterApp,
  onClearKindFilter,
  riskFilter,
  onSelectSafe,
  onShowConfirm,
  onShowKeep,
}: Props) {
  const L = t();
  const scrollRef = useRef<HTMLDivElement | null>(null);
  useListViewportHeight(scrollRef);
  const [onlySelected, setOnlySelected] = useState(false);
  const [collapsed, setCollapsed] = useState({ safe: false, keep: true });
  const isOrphan = scan.app_name === orphanLabel;
  const baseItems = scan.items;
  const bucketItems = useMemo(
    () =>
      !isOrphan && kindFilter && filterApp
        ? filterItemsByBucket(baseItems, filterApp, kindFilter)
        : baseItems,
    [isOrphan, kindFilter, filterApp, baseItems],
  );
  const riskItems = useMemo(
    () =>
      !riskFilter
        ? bucketItems
        : bucketItems.filter((it) =>
            riskFilter === "keep" ? isKeepItem(it) : isSuggestItem(it),
          ),
    [riskFilter, bucketItems],
  );
  const matchingItems = useMemo(() => onlySelected ? riskItems.filter(item => selectedPaths.has(cleanupItemKey(item))) : riskItems,
    [onlySelected, riskItems, selectedPaths]);
  const collapsedSafe = !onlySelected && collapsed.safe;
  const collapsedKeep = !onlySelected && riskFilter !== "keep" && collapsed.keep;
  const displayItems = useMemo(() => matchingItems.filter(item => {
    const bucket = bucketItem(item);
    return !(bucket === "safe" && collapsedSafe) && !(bucket === "keep" && collapsedKeep);
  }), [matchingItems, collapsedSafe, collapsedKeep]);
  const displayGroups = useMemo(
    () => (isOrphan ? groupByOrigin(displayItems) : []),
    [isOrphan, displayItems],
  );
  const rows = useMemo(() => {
    type Bucket = ReturnType<typeof bucketItem>;
    type Row = { bucket: Bucket; count: number; collapsed: boolean } | { item: CleanupItem };
    const buckets: Record<Bucket, CleanupItem[]> = { suggest: [], safe: [], keep: [] };
    for (const item of matchingItems) buckets[bucketItem(item)].push(item);
    return (["suggest", "safe", "keep"] as const).flatMap((bucket): Row[] => {
      const items = buckets[bucket];
      if (!items.length) return [];
      const hidden = bucket === "safe" ? collapsedSafe : bucket === "keep" && collapsedKeep;
      const heading = { bucket, count: items.length, collapsed: hidden };
      return hidden ? [heading] : [heading, ...items.map(item => ({ item }))];
    });
  }, [matchingItems, collapsedSafe, collapsedKeep]);
  const selectable = useMemo(() => displayItems.filter(canSelectCleanup), [displayItems]);
  const { selectedCount, hiddenSelected, visibleSelected, allVisibleSelected } = useMemo(() => {
    const selected = scan.items.filter(item => canSelectCleanup(item) && selectedPaths.has(cleanupItemKey(item))).length;
    const visible = selectable.filter(item => selectedPaths.has(cleanupItemKey(item))).length;
    return {
      selectedCount: selected,
      hiddenSelected: selected - visible,
      visibleSelected: visible,
      allVisibleSelected: selectable.length > 0 && visible === selectable.length,
    };
  }, [scan.items, selectable, selectedPaths]);
  const leftoverSummary = useMemo(() => summarizeLeftovers(scan.items), [scan.items]);
  const selectAllRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (selectAllRef.current) selectAllRef.current.indeterminate = visibleSelected > 0 && !allVisibleSelected;
  }, [visibleSelected, allVisibleSelected]);
  const selectVisible = () => {
    if (!scanning && selectable.length) onSelectVisible?.(selectable.map(cleanupItemKey), !allVisibleSelected);
  };
  const filterLabel = useMemo(() => {
    if (!kindFilter) return null;
    const key = linkedBucketLabelKey(kindFilter);
    return L[key];
  }, [kindFilter, L]);

 // The list starts below the column header and (for orphans) the origin-group
 // block — tell the virtualizer where item 0 actually sits.
  const listRef = useRef<HTMLDivElement | null>(null);
  const [listMargin, setListMargin] = useState(0);
  const evidenceRef = useRef<HTMLDivElement | null>(null);
  const evidenceTrigger = useRef<HTMLButtonElement | null>(null);
  const evidenceId = useId();
  const evidenceItem = displayItems.find(item => cleanupItemKey(item) === evidence);
  const displayedEvidenceKey = evidenceItem ? evidence : null;
  // The evidence block sits below the (capped) list at the bottom of a
  // page-scrolled view — without scrolling it into view a click looks dead.
  useEffect(() => {
    if (!displayedEvidenceKey) return;
    const detail = evidenceRef.current;
    detail?.focus({ preventScroll: true });
    const reducedMotion = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    detail?.scrollIntoView?.({ behavior: reducedMotion ? "auto" : "smooth", block: "nearest" });
  }, [displayedEvidenceKey]);
  const closeEvidence = () => {
    onEvidence(null);
    const trigger = evidenceTrigger.current;
    if (trigger?.isConnected) trigger.focus();
    else scrollRef.current?.focus();
  };
  // Same row's ⓘ toggles: open, then close on a second click.
  const showEvidence = useCallback(
    (key: string, trigger: HTMLButtonElement) => {
      evidenceTrigger.current = trigger;
      onEvidence(evidence === key ? null : key);
    },
    [evidence, onEvidence],
  );
  useLayoutEffect(() => {
    const el = listRef.current;
    const sc = scrollRef.current;
    if (!el || !sc) return;
    const next = Math.max(
      0,
      Math.round(el.getBoundingClientRect().top - sc.getBoundingClientRect().top + sc.scrollTop),
    );
    setListMargin((m) => (Math.abs(m - next) > 0.5 ? next : m));
  }, [displayItems.length, kindFilter]);
  const rowVirtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (index) => {
      const row = rows[index];
      return row && "bucket" in row ? 34 : 72;
    },
    overscan: 8,
    scrollMargin: listMargin,
    getItemKey: (index) => {
      const row = rows[index];
      if (!row) return index;
      return "item" in row ? cleanupItemKey(row.item) : `bucket-${row.bucket}`;
    },
  });
  const virtualRows = rowVirtualizer.getVirtualItems();
  const totalSize = rowVirtualizer.getTotalSize();

  return (
    <div className="software-leftovers" style={{ ...css.card, flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}>
      <LeftoverSummaryBar
        summary={leftoverSummary}
        scanning={scanning}
        riskFilter={riskFilter}
        onSelectSafe={onSelectSafe}
        onShowConfirm={onShowConfirm}
        onShowKeep={onShowKeep}
      />
      <div style={{ display: "flex", flexWrap: "wrap", gap: 8, alignItems: "center", padding: "8px 14px", fontSize: 12 }}>
        <span style={{ ...css.muted, flex: "1 1 160px" }}>{L.scanSelectionScope(displayItems.length, selectedCount, hiddenSelected)}</span>
        {onSelectVisible && <button style={{ ...css.btnGhost, height: 28 }} disabled={scanning || selectable.length === 0}
          title={L.selectVisibleHint} onClick={selectVisible}>{allVisibleSelected ? L.deselectVisible : L.selectVisible}</button>}
        <button style={{ ...css.btnGhost, height: 28 }} disabled={scanning} aria-pressed={onlySelected}
          title={L.onlySelectedHint} onClick={() => setOnlySelected(value => !value)}>{L.onlySelected}</button>
      </div>
      {!isOrphan && kindFilter && filterLabel && (
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: 8,
            padding: "8px 14px",
            borderBottom: "1px solid var(--border)",
            fontSize: 12,
            flexShrink: 0,
          }}
        >
          <span style={css.chip}>{L.filterOnly(filterLabel)}</span>
          <button style={{ ...css.btnGhost, height: 26 }} onClick={onClearKindFilter}>
            {L.showAllLeftovers}
          </button>
        </div>
      )}
      <div
        ref={scrollRef}
        tabIndex={-1}
        style={{
          ...css.scroll,
          position: "relative",
        }}
      >
        {isOrphan && displayItems.length > 0 && (
          <div style={{ padding: "10px 14px 0" }}>
            <OrphanOriginGroups
              groups={displayGroups}
              selectedPaths={selectedPaths}
              onToggle={onTogglePath}
            />
          </div>
        )}
        <div
          style={{
            fontWeight: 600,
            fontSize: 11,
            color: "var(--muted)",
            display: "grid",
            // minmax(0,1fr): an unbreakable long path must shrink to the
            // track (ellipsis via .ell), not push the 来源/判定 columns over.
            gridTemplateColumns: "28px minmax(0, 1fr) var(--leftover-columns)",
            gap: 8,
            padding: "8px 14px",
            borderBottom: "1px solid var(--border)",
          }}
        >
          {onSelectVisible ? <label style={{ display: "flex", padding: "4px 0", cursor: "pointer" }} title={L.selectVisibleHint}>
            <input ref={selectAllRef} type="checkbox" aria-label={L.selectVisible} checked={allVisibleSelected}
              disabled={scanning || selectable.length === 0} onChange={selectVisible} />
          </label> : <Deco ch="✓" />}
          <span>{L.colLocation}</span>
          <span>{L.colSource}</span>
          <span>{L.colConfidence}</span>
          <span style={{ display: "flex", justifyContent: "center" }}><Deco ch="ⓘ" /></span>
        </div>
        {rows.length === 0 ? (
          <div role="status" style={{ padding: 16, color: "var(--muted)", fontSize: 12 }}>
            {onlySelected ? L.selectedFilterEmpty : baseItems.length ? L.leftoverFilterEmpty : L.leftoversNone}
          </div>
        ) : (
          <div
            ref={listRef}
 // getTotalSize() already excludes scrollMargin (TanStack v3) —
 // subtracting listMargin here double-counted and clipped the tail.
            style={{ height: totalSize, position: "relative" }}
          >
            {virtualRows.map((vr) => {
              const row = rows[vr.index];
              if (!row) return null;
              const it = "item" in row ? row.item : null;
              return (
                <div
                  key={vr.key}
                  ref={rowVirtualizer.measureElement}
                  data-index={vr.index}
                  style={{
                    position: "absolute",
                    top: 0,
                    left: 0,
                    right: 0,
                    transform: `translateY(${vr.start - listMargin}px)`,
                  }}
                >
                  {it ? <LeftoverRow
                    language={currentLang()}
                    it={it}
                    checked={canSelectCleanup(it) && selectedPaths.has(cleanupItemKey(it))}
                    disabled={scanning || !canSelectCleanup(it)}
                    note={aiNotes[it.path]}
                    onTogglePath={onTogglePath}
                    evidenceExpanded={evidence === cleanupItemKey(it)}
                    evidenceId={evidenceId}
                    onEvidence={showEvidence}
                  /> : "bucket" in row && (() => {
                    const { bucket, collapsed: hidden, count } = row;
                    const label = `${{ safe: L.bucketSafe, suggest: L.bucketSuggest, keep: L.bucketKeep }[bucket]} · ${count}`;
                    const icon = <span aria-hidden="true">{bucket === "safe" ? "✓" : bucket === "suggest" ? "!" : "–"}</span>;
                    const canCollapse = bucket !== "suggest" && !onlySelected && riskFilter !== "keep";
                    return <h3 className="software-leftover-group" data-risk={bucket}>
                      {canCollapse ? <button type="button" aria-expanded={!hidden}
                        onClick={() => setCollapsed(value => ({ ...value, [bucket]: !value[bucket] }))}>
                        {icon} {label} <span aria-hidden="true">{hidden ? "›" : "⌄"}</span>
                      </button> : <span>{icon} {label}</span>}
                    </h3>;
                  })()}
                </div>
              );
            })}
          </div>
        )}
      </div>
        <div
          id={evidenceId}
          ref={evidenceRef}
          role="region"
          aria-label={evidenceItem ? `${L.orphanEvidenceTitle}: ${cleanupKindLabel(evidenceItem,L)} — ${evidenceItem.path}` : L.orphanEvidenceTitle}
          hidden={!evidenceItem}
          tabIndex={-1}
          onKeyDown={event => {
            if (event.key !== "Escape") return;
            event.stopPropagation();
            closeEvidence();
          }}
          style={{
            padding: 12,
            borderTop: "1px solid var(--border)",
            fontSize: 13,
            whiteSpace: "pre-wrap",
            background: "var(--th-bg)",
            flexShrink: 0,
          }}
        >
          {evidenceItem?.evidence
            .map(raw => ({ ...raw, ...evidenceText(raw) }))
            .map(e => `${e.label} (${e.weight})${e.detail ? " — " + e.detail : ""}`)
            .join("\n") || evidenceItem?.reason}{" "}
          {evidenceItem?.kind === "dir" && (
            <button type="button" style={{ ...css.btnGhost, height: 28 }}
              onClick={() => void api.openPath(evidenceItem.path).catch(error => toast.error(formatError(error)))}>
              {L.openLocation}
            </button>
          )}
          <button style={{ ...css.btnGhost, height: 28 }} onClick={closeEvidence} aria-label={L.panelClose}>
            <CloseGlyph />
          </button>
        </div>
    </div>
  );
}
