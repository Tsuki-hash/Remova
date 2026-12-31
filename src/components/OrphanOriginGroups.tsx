import { cleanupItemKey } from "../lib/cleanupPlan";
import { useEffect, useId, useRef, useState } from "react";
import { t, formatSize } from "../i18n";
import { cssStyles as css } from "../styles";
import type { OriginGroup } from "../lib/decision";
import { bucketItem, canSelectCleanup, defaultSelectable, leftoverReasonLine, scopeBlock } from "../lib/decision";
import { evidenceText } from "../lib/evidenceText";
import type { CleanupItem } from "../types";
import { ToolGlyph } from "./ToolIcons";
import { LocalItemIcon } from "./AppIcon";

function rowDecision(it: CleanupItem, L: ReturnType<typeof t>) {
  const bucket = bucketItem(it);
  if (bucket === "keep") {
    const reasons = [
      it.evidence.some((evidence) => evidence.code === "orphan_recent") && L.orphanSkipRecent,
      scopeBlock(it) && leftoverReasonLine(it, L),
      it.shared && L.orphanSkipShared,
      it.service_bound && L.orphanSkipService,
      it.user_data && L.orphanSkipUserData,
    ].filter(Boolean);
    return { label: L.orphanSkip, color: "var(--fg)", reason: reasons.join(" · ") || L.orphanSkipHighRisk };
  }
  const reason = /orphan|leftover/i.test(it.reason || "") ? L.orphanReasonDefault : it.reason || L.orphanNoOwnerHint;
  return bucket === "safe"
    ? { label: L.bucketSafe, color: "var(--ok-ink)", reason }
    : { label: L.bucketSuggest, color: "var(--warn-ink)", reason };
}

/** Orphan results grouped by suspected folder origin (no invented product names). */
export function OrphanOriginGroups({
  groups,
  selectedPaths,
  onToggle,
  onToggleMany,
  compact = false, focusKey, focusLabel,
}: {
  groups: OriginGroup[];
  selectedPaths: Set<string>;
  onToggle?: (path: string) => void;
  onToggleMany?: (paths: string[], select: boolean) => void;
  compact?: boolean;
  focusKey?: string;
  focusLabel?: string;
}) {
  const L = t();
  const rowId = useId();
  const focus = useRef<HTMLButtonElement>(null);
  const [openPath, setOpenPath] = useState<string | null>(() =>
    focusKey ? groups.flatMap(g => g.items).find(item => cleanupItemKey(item) === focusKey)?.path ?? null : null);
  useEffect(() => {
    if (!focus.current || document.activeElement !== document.body) return;
    focus.current.scrollIntoView?.({ block: "center" });
    focus.current.focus({ preventScroll: true });
  }, [focusKey]);
 // per-group expansion — the 8-item cap must not hide reachable paths.
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set(
    focusKey ? groups.filter(g => g.items.some(item => cleanupItemKey(item) === focusKey)).map(g => g.origin) : []));
  if (groups.length === 0) return null;
  return (
    <div className={compact ? "remova-orphan-groups" : undefined} style={compact ? undefined : { display: "flex", flexDirection: "column", gap: 8, marginBottom: 10 }}>
      {groups.map((g, groupIndex) => {
        const selectablePaths = g.items
          .filter(defaultSelectable)
          .map(cleanupItemKey);
        const isOpen = expanded.has(g.origin);
        const shown = isOpen ? g.items : g.items.slice(0, 8);
        return (
          <div key={g.origin} className="remova-orphan-group" style={compact ? undefined : { ...css.card, padding: "10px 12px", fontSize: 13 }}>
            <div className="remova-orphan-group-head" style={compact ? undefined : { display: "flex", gap: 10, alignItems: "center", flexWrap: "wrap", paddingBottom: 10, borderBottom: "1px solid var(--border)" }}>
              {compact && <ToolGlyph name="folder" size={21} />}
              <strong>{g.origin}</strong>
              {(!compact || g.count > 1) && <span style={css.muted}>
                {compact ? L.orphanGroupCount(g.count) : L.orphanGroupMeta(g.count, g.safe, g.suggest, g.keep)}
              </span>}
              <div style={{ marginLeft: "auto", display: "flex", gap: 6 }}>
                {selectablePaths.length > 0 && onToggleMany && (
                  <button
                    type="button"
                    style={{ ...css.btnGhost, height: 28, fontSize: 12 }}
                    title={L.orphanSelectAllHint}
                    onClick={() => onToggleMany(selectablePaths, true)}
                  >
                    {L.cleanupLowRisk}
                  </button>
                )}
              </div>
            </div>
            <div style={compact ? undefined : { marginTop: 10, display: "flex", flexDirection: "column", gap: 6 }}>
              {shown.map((it, index) => {
                const decision = rowDecision(it, L);
                const descriptionId = `${rowId}-${groupIndex}-${index}`;
                const open = openPath === it.path;
                const located = focusKey === cleanupItemKey(it);
                return (
                  <div key={cleanupItemKey(it)} className="remova-orphan-item"
                    data-selected={selectedPaths.has(cleanupItemKey(it)) || undefined}
                    style={compact ? undefined : { borderBottom: "1px solid var(--border)", padding: "6px 0" }}>
                    <div className="remova-orphan-row" style={compact ? undefined : { display: "flex", gap: 8, alignItems: "flex-start" }}>
                    <label
                      style={{
                        display: "flex",
                        gap: 8,
                        alignItems: "flex-start",
                        flex: 1,
                        minWidth: 0,
                        cursor: onToggle && canSelectCleanup(it) ? "pointer" : undefined,
                        color: "var(--muted)",
                      }}
                    >
                      <input
                        type="checkbox"
                        checked={canSelectCleanup(it) && selectedPaths.has(cleanupItemKey(it))}
                        disabled={!onToggle || !canSelectCleanup(it)}
                        onChange={() => onToggle?.(cleanupItemKey(it))}
                        aria-label={it.path}
                        aria-describedby={descriptionId}
                        style={{ marginTop: 2, accentColor: "var(--accent)" }}
                      />
                      <LocalItemIcon path={it.path} kind={it.kind} size={20} />
                      <span style={{ minWidth: 0, flex: 1 }}>
                        <span
                          className={located ? undefined : "ell"}
                          style={located ? { display: "block", overflowWrap: "anywhere", whiteSpace: "pre-wrap" } : compact ? { whiteSpace: "pre" } : {
                            whiteSpace: "pre",
                            display: "block",
                            fontFamily: "var(--mono)",
                            fontSize: 11.5,
                            color: "var(--fg)",
                          }}
                          title={it.path}
                        >
                          {it.path}
                        </span>
                        {located && <strong style={{ display: "block", color: "var(--accent-text)" }}>{focusLabel}</strong>}
                        <span id={descriptionId} style={{ fontSize: 11.5 }}>
                          <span
                            style={{ color: decision.color, fontWeight: 650, marginRight: 8 }}>
                            {decision.label}
                          </span>{" "}
                          {decision.reason}
                        </span>
                      </span>
                    </label>
                    {compact && typeof it.size_kb === "number" && it.size_kb > 0 && (
                      <span className="remova-orphan-item-size">{formatSize(it.size_kb)}</span>
                    )}
                    <button
                      type="button"
                      style={{ ...css.btnGhost, height: 26, fontSize: 11.5, flexShrink: 0, alignSelf: "flex-start", borderColor: "transparent", color: "var(--accent-text)" }}
                      ref={located ? focus : undefined}
                      aria-label={located ? [open ? L.orphanCollapseEvidence : L.orphanExpandEvidence, focusLabel, it.path].join(" · ") : undefined}
                      onClick={() => setOpenPath(open ? null : it.path)}
                      aria-expanded={open}
                    >
                      {open ? L.orphanCollapseEvidence : L.orphanExpandEvidence}
                    </button>
                    </div>
                    {open && (
                      <div className="remova-orphan-evidence"
                        style={compact ? undefined : {
                          marginTop: 6,
                          marginLeft: 22,
                          padding: "8px 10px",
                          background: "var(--surface-2)",
                          borderRadius: 6,
                          fontSize: 12,
                          color: "var(--fg)",
                        }}
                      >
                        <div style={{ fontWeight: 650, marginBottom: 4 }}>
                          {L.orphanEvidenceTitle}
                        </div>
                        {compact && <div className="remova-orphan-full-path" style={{whiteSpace:"pre-wrap"}}>{it.path}</div>}
                        {it.evidence && it.evidence.length > 0 ? (
                          <ul style={{ margin: 0, paddingLeft: 16, color: "var(--muted)" }}>
                            {it.evidence.map(raw => ({ ...raw, ...evidenceText(raw) })).map((ev) => (
                              <li key={ev.code || ev.detail || ev.label} style={{ marginBottom: 2 }}>
                                <strong style={{ color: "var(--fg)" }}>{ev.label}</strong>
                                {ev.detail ? ` — ${ev.detail}` : ""}
                              </li>
                            ))}
                          </ul>
                        ) : (
                          <div style={{ color: "var(--muted)" }}>{L.orphanNoEvidence}</div>
                        )}
                        {it.evidence.length > 0 && <details style={{ marginTop: 6 }}>
                          <summary>{L.backendTechnicalDetails}</summary>
                          <pre style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere", fontSize: 11 }}>
                            {it.evidence.map(ev => `${ev.code}: ${ev.label} — ${ev.detail}`).join("\n")}
                          </pre>
                        </details>}
                        <div style={{ marginTop: 6, color: "var(--muted)" }}>
                          {L.orphanRiskLabel}:{" "}
                          {it.risk === "low"
                            ? L.orphanRiskLow
                            : it.risk === "high"
                              ? L.orphanRiskHigh
                              : L.orphanRiskMedium}
                          {it.kind ? ` · ${L.kindLabel(it.kind)}` : ""}
                        </div>
                      </div>
                    )}
                  </div>
                );
              })}
              {g.items.length > 8 && (
                <button
                  type="button"
                  aria-expanded={isOpen}
                  className="remova-orphan-show-all"
                  style={{ ...css.btnGhost, height: 24, fontSize: 11, alignSelf: "flex-start" }}
                  onClick={() =>
                    setExpanded((prev) => {
                      const next = new Set(prev);
                      if (next.has(g.origin)) {
                        next.delete(g.origin);
                      } else {
                        next.add(g.origin);
                      }
                      return next;
                    })
                  }
                >
                  {isOpen ? L.orphanShowLess : L.orphanShowAll(g.items.length)}
                </button>
              )}
            </div>
          </div>
        );
      })}
    </div>
  );
}
