import { useRef, type ReactNode, type RefObject } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";

/** Rows rendered when the viewport cannot be measured (tests, hidden panel). */
const FALLBACK_HEAD_ROWS = 200;

/**
 * shared windowed list for the tool panels (History / Disk / Idle).
 * Rows are absolutely positioned and measured, so variable heights stay correct
 * while only the visible window renders.
 */
export function VirtualList<T>({
  items,
  keyOf,
  renderItem,
  empty,
  height = 320,
  estimateSize = 64,
  rowGap = 6,
  listRole = false,
  ariaLabel,
  rowRole,
  viewportRef,
}: {
  items: T[];
  keyOf: (item: T, index: number) => string;
  renderItem: (item: T, index: number) => ReactNode;
  empty?: ReactNode;
  /** px or any CSS length, so a panel can shrink with the viewport. */
  height?: number | string;
  estimateSize?: number;
  rowGap?: number;
  /** expose list/listitem semantics for screen readers. */
  listRole?: boolean;
  /** Accessible name for the scrollable list region. */
  ariaLabel?: string;
  /** Per-row override, e.g. a visual group header is not a list item. */
  rowRole?: (item: T, index: number) => "listitem" | "presentation" | undefined;
  viewportRef?: RefObject<HTMLDivElement | null>;
}) {
  const localRef = useRef<HTMLDivElement | null>(null);
  const scrollRef = viewportRef ?? localRef;
  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => estimateSize,
    overscan: 8,
    getItemKey: (i) => keyOf(items[i]!, i),
  });
  if (items.length === 0) {
    return empty ? <>{empty}</> : null;
  }
  const virtualItems = virtualizer.getVirtualItems();
  // Unmeasurable viewport (jsdom, display:none) yields an empty window. Rendering
  // every row in that case turned a bounded list back into an unbounded DOM on
  // a large result set; render a bounded head instead and say so.
  const fallbackAll = virtualItems.length === 0;
  const fallbackRows = fallbackAll ? items.slice(0, FALLBACK_HEAD_ROWS) : [];
  const fallbackOmitted = fallbackAll ? Math.max(0, items.length - FALLBACK_HEAD_ROWS) : 0;
  return (
    <div
      ref={scrollRef}
      role={listRole ? "list" : undefined}
      // without a tab stop the only way through a few hundred rows was a
      // mouse wheel; a focusable scroll box takes Up/Down/PageUp/PageDown.
      tabIndex={0}
      aria-label={listRole ? ariaLabel : undefined}
      style={{ maxHeight: height, overflow: "auto", marginTop: 10 }}
    >
      <div style={{ height: fallbackAll ? undefined : virtualizer.getTotalSize(), position: "relative" }}>
        {fallbackAll
          ? fallbackRows.map((it, i) => (
              <div
                key={keyOf(it, i)}
                role={rowRole ? rowRole(it, i) : listRole ? "listitem" : undefined}
                style={{ paddingBottom: rowGap }}
              >
                {renderItem(it, i)}
              </div>
            ))
          : virtualItems.map((vr) => (
              <div
                key={vr.key}
                data-index={vr.index}
                ref={virtualizer.measureElement}
                role={rowRole ? rowRole(items[vr.index]!, vr.index) : listRole ? "listitem" : undefined}
                style={{
                  position: "absolute",
                  top: 0,
                  left: 0,
                  width: "100%",
                  transform: `translateY(${vr.start}px)`,
                  paddingBottom: rowGap,
                }}
              >
                {renderItem(items[vr.index]!, vr.index)}
              </div>
            ))}
        {fallbackOmitted > 0 && (
          <div role="note" style={{ padding: "6px 0", fontSize: 12, opacity: 0.75 }}>
            +{fallbackOmitted}
          </div>
        )}
      </div>
    </div>
  );
}
