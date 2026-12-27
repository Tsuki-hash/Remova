import { targetLabel } from "../lib/batchSession";
import { memo, useEffect, useLayoutEffect, useRef, useState } from "react";
import { usePopupMenu } from "../hooks/usePopupMenu";
import { Deco } from "./ui/Glyph";
import { createPortal } from "react-dom";
import type { InstalledApp } from "../types";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import { InstalledAppIcon } from "./AppIcon";
import { prettyAppName, prettyPublisher, sourceLabel } from "../lib/format";
import { decisionChips, formatInstallDate, type DecisionChip } from "../lib/decision";
import { dialogLayer } from "../lib/useDialogFocus";
import { RelativeSizeBar } from "./ui/RelativeSizeBar";

const rowChip = {
  height: "auto", minHeight: 17, maxWidth: "100%", padding: "1px 5px",
  fontFamily: "inherit", fontSize: 11, lineHeight: 1.3, overflowWrap: "anywhere",
} as const;

function chipStyle(c: DecisionChip) {
  if (c.tone === "accent") return { ...css.chipAccent, fontFamily: "inherit" as const };
  if (c.tone === "danger") return { ...css.chipDanger, fontFamily: "inherit" as const };
  if (c.tone === "warn") {
    return {
      ...css.chip,
      fontFamily: "inherit" as const,
      color: "var(--warn-ink)",
      borderColor: "var(--warn)",
    };
  }
  if (c.tone === "ok") {
    return { ...css.chip, fontFamily: "inherit" as const, color: "var(--ok-ink)" };
  }
  return { ...css.chip, fontFamily: "inherit" as const };
}

type Props = {
  app: InstalledApp;
  rowKey: string;
  labels?: ReturnType<typeof t>;
  compactDates?: boolean;
  multipleRows?: boolean;
  selected: boolean;
  checked: boolean;
  batchMode?: boolean;
  sizeText: string;
  sizeKb: number;
  largestRegisteredSize?: number;
  /** Count of rows sharing this display name (1 = single install). */
  variantCount?: number;
  uninstalling: boolean;
  onSelect: (app: InstalledApp) => void;
  onUninstall: (app: InstalledApp) => void;
  onAnalyze: (app: InstalledApp) => void;
  onForceClean: (app: InstalledApp) => void;
  onIgnoreApp: (app: InstalledApp) => void;
  onIgnorePub: (app: InstalledApp) => void;
  onToggleMulti: (key: string) => void;
  onEnsureSelected: (app: InstalledApp) => void;
  /** Virtualizer plumbing: data-index + measure ref. */
  index: number;
  rowRef?: (el: HTMLTableRowElement | null) => void;
};

function RowMenu({
  app,
  target,
  onAnalyze,
  onForceClean,
  onIgnoreApp,
  onIgnorePub,
}: {
  app: InstalledApp;
  target?: string;
  onAnalyze: (a: InstalledApp) => void;
  onForceClean: (a: InstalledApp) => void;
  onIgnoreApp: (a: InstalledApp) => void;
  onIgnorePub: (a: InstalledApp) => void;
}) {
  const L = t();
  const [open, setOpen] = useState(false);
  const btnRef = useRef<HTMLButtonElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const [pos, setPos] = useState<{ top: number; left: number; minWidth: number } | null>(null);

  const items = [
    { id: "analyze", label: L.rowAnalyze, fn: onAnalyze },
    { id: "force", label: L.rowForceClean, fn: onForceClean },
    { id: "ignore-app", label: L.rowIgnoreApp, fn: onIgnoreApp },
    ...(app.publisher
      ? [{ id: "ignore-pub", label: L.rowIgnorePub, fn: onIgnorePub }]
      : []),
  ];

 // Fixed + portal so virtualized list overflow does not clip the menu.
  useLayoutEffect(() => {
    if (!open || !btnRef.current) return;
    const r = btnRef.current.getBoundingClientRect();
    const menuH = 40 + items.length * 34;
    const spaceBelow = window.innerHeight - r.bottom;
    const flip = spaceBelow < menuH + 8 && r.top > menuH + 8;
    const top = flip ? r.top - menuH - 4 : r.bottom + 4;
    const minWidth = 168;
    const left = Math.max(8, Math.min(r.right - minWidth, window.innerWidth - minWidth - 8));
    setPos({ top, left, minWidth });
  }, [open, items.length]);

 // shared focus management — open lands on the first item,
 // arrows roam, Escape restores focus to the trigger, outside click closes.
  usePopupMenu({
    open: open && pos !== null,
    menuRef,
    triggerRef: btnRef,
    onClose: (restoreFocus) => {
      setOpen(false);
      if (restoreFocus) btnRef.current?.focus();
    },
  });
  useEffect(() => {
    if (!open) return;
    const onScroll = () => setOpen(false);
    window.addEventListener("resize", onScroll);
 // Scroll closes menu — re-open on the new row position.
    document.addEventListener("scroll", onScroll, true);
    return () => {
      window.removeEventListener("resize", onScroll);
      document.removeEventListener("scroll", onScroll, true);
    };
  }, [open]);

  return (
    <div style={{ position: "relative", display: "inline-block" }}>
      <button
        ref={btnRef}
        style={{
          ...css.btnSm,
          width: 32,
          height: 30,
          padding: 0,
          color: "var(--muted)",
        }}
        title={L.rowMore}
        aria-label={target ? L.rowMore + " · " + target : L.rowMore}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={(e) => {
          e.stopPropagation();
          setOpen((v) => !v);
        }}
      >
        <Deco ch="⋯" />
      </button>
      {open &&
        pos &&
        createPortal(
          <div
            ref={menuRef}
            role="menu"
            style={{
              position: "fixed",
              top: pos.top,
              left: pos.left,
              zIndex: dialogLayer.popup,
              minWidth: pos.minWidth,
              background: "var(--surface-elevated)",
              border: "1px solid var(--border)",
              borderRadius: 10,
              boxShadow: "var(--shadow-float)",
              padding: 4,
            }}
          >
            {items.map((it) => (
              <button
                key={it.id}
                role="menuitem"
                style={{
                  display: "block",
                  width: "100%",
                  textAlign: "left" as const,
                  border: "none",
                  background: "transparent",
                  color: "var(--fg)",
                  padding: "8px 10px",
                  borderRadius: 6,
                  fontSize: 13,
                  cursor: "pointer",
                  whiteSpace: "nowrap" as const,
                }}
                onClick={(e) => {
                  e.stopPropagation();
                  setOpen(false);
                  btnRef.current?.focus();
                  it.fn(app);
                }}
              >
                {it.label}
              </button>
            ))}
          </div>,
          document.body,
        )}
    </div>
  );
}

function AppRowImpl({
  app,
  labels,
  compactDates = false,
  multipleRows,
  rowKey,
  selected,
  checked,
  batchMode = true,
  sizeText,
  sizeKb,
  largestRegisteredSize = 0,
  variantCount = 1,
  uninstalling,
  onSelect,
  onUninstall,
  onAnalyze,
  onForceClean,
  onIgnoreApp,
  onIgnorePub,
  onToggleMulti,
  onEnsureSelected,
  index,
  rowRef,
}: Props) {
  const L = labels ?? t();
  const a = app;
  const date = formatInstallDate(a.install_date);
  const name = variantCount > 1 ? targetLabel(a) : prettyAppName(a.name, a.source);
  const target = multipleRows || variantCount > 1 ? (index + 1) + " · " + name : undefined;
  const hasUninstall = Boolean(
    (a.quiet_uninstall_string || a.uninstall_string || "").trim(),
  );
  const action = uninstalling ? L.uninstalling : hasUninstall ? L.uninstall : L.inspectApp;
  const chips = decisionChips(a, sizeKb, L, { compact: true }).filter(chip => chip.id !== "large" && chip.id !== "recent");
  return (
    <tr
      ref={rowRef}
      data-index={index}
      tabIndex={0}
      aria-selected={selected}
      onClick={() => onSelect(a)}
      onKeyDown={(e) => {
        // Only the row itself activates on Enter/Space. Keys that bubble from
        // the checkbox, uninstall button or row menu belong to those controls —
        // cancelling their default action replaced it with row selection.
        if (e.target !== e.currentTarget) return;
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          onSelect(a);
        }
      }}
      title={[
        prettyAppName(a.name, a.source),
        a.version && `${L.detailVersion}: ${a.version}`,
        a.publisher && `${L.detailPublisher}: ${a.publisher}`,
        date && `${L.detailDate}: ${date}`,
        a.install_location && `${L.detailPath}: ${a.install_location}`,
        a.registry_key && `${L.colRegKey}: ${a.registry_key}`,
      ]
        .filter(Boolean)
        .join("\n") || undefined}
      style={{
        cursor: "pointer",
        background: selected ? "var(--row-selected)" : undefined,
        boxShadow: selected ? "inset 2px 0 0 var(--accent)" : undefined,
      }}
    >
      {batchMode && <td style={{ ...css.td, width: 40, textAlign: "center" as const, paddingTop: 12, paddingBottom: 12 }}>
        <input
          type="checkbox"
          checked={checked}
          onChange={() => {
            const next = !checked;
            onToggleMulti(rowKey);
            if (next && !selected) onEnsureSelected(a);
          }}
          onClick={(e) => e.stopPropagation()}
          style={{ accentColor: "var(--accent)", cursor: "pointer", margin: 0 }}
          aria-label={variantCount > 1 ? target : name}
        />
      </td>}
      <td style={{ ...css.td, paddingTop: 9, paddingBottom: 9 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 10, minWidth: 0 }}>
          <span className="software-badge"><InstalledAppIcon app={a} /></span>
          <div style={{ minWidth: 0, flex: 1 }}>
            <div
              className="ell app-display-name"
              style={{ fontWeight: 600, minWidth: 0, fontSize: 14 }}
              title={a.name}
            >
              {prettyAppName(a.name, a.source)}
            </div>
            <div
              className="ell"
              style={{ fontSize: 12, color: "var(--muted)", marginTop: 3 }}
              title={a.publisher}
            >
              {[
                prettyPublisher(a.publisher),
                variantCount > 1 ? sourceLabel(a.source, L) : a.source === "Store" ? L.chipStore : "",
                a.version,
              ]
                .filter((s) => s && s !== "—")
                .join(" · ")}
            </div>
            {(chips.length > 0 || variantCount > 1) && (
              <div style={{ display: "flex", gap: 4, flexWrap: "wrap", marginTop: 2 }}>
                {variantCount > 1 && (
                  <span
                    title={L.multiInstallHint}
                    style={{
                      ...css.chip,
                      ...rowChip,
                      color: "var(--warn-ink)",
                      borderColor: "var(--warn)",
                    }}
                  >
                    {L.multiInstallChip(variantCount)}
                  </span>
                )}
                {chips.map((c) => (
                  <span
                    key={c.id}
                    title={c.title}
                    style={{ ...chipStyle(c), ...rowChip }}
                  >
                    {c.label}
                  </span>
                ))}
              </div>
            )}
            {compactDates && date && (
              <div className="app-install-date">{L.detailDate} <time dateTime={date}>{date}</time></div>
            )}
          </div>
        </div>
      </td>
      {!compactDates && (
        <td className="app-install-date" style={{ ...css.td, textAlign: "right" }}>
          {date ? <time dateTime={date}>{date}</time>
            : <span aria-label={L.installDateMissing} title={L.installDateMissing}>—</span>}
        </td>
      )}
      <td
        style={{
          ...css.td,
          ...css.mono,
          textAlign: "right" as const,
          whiteSpace: "nowrap",
          width: 100,
          paddingTop: 6,
          paddingBottom: 6,
          color: sizeText === "—" ? "var(--muted)" : "var(--fg)",
        }}
      >
        <span title={L.detailRegisteredSize}>{sizeText}</span>
        <RelativeSizeBar sizeKb={a.estimated_size_kb} maxKb={largestRegisteredSize} />
      </td>
      <td style={{ ...css.td, width: 120, textAlign: "right" as const, paddingTop: 4, paddingBottom: 4 }}>
        <div style={{ display: "inline-flex", gap: 4, alignItems: "center" }}>
          <button
            className="remova-row-uninstall"
            aria-label={target ? action + " · " + target : action}
            style={{
              ...css.btnSm,
              height: 28,
              color: "var(--accent-text)",
              borderColor: "var(--border)",
              background: "var(--accent-soft)",
              fontWeight: 550,
              opacity: uninstalling ? 0.6 : 1,
            }}
            disabled={uninstalling}
            title={hasUninstall ? L.uninstallConfirm(prettyAppName(a.name, a.source)) : L.uninstallNoCmd}
            onClick={(e) => {
              e.stopPropagation();
              if (hasUninstall) onUninstall(a);
              else onSelect(a);
            }}
          >
            {action}
          </button>
          <RowMenu
            app={a}
            target={target}
            onAnalyze={(x) => {
              onAnalyze(x);
            }}
            onForceClean={(x) => {
              onForceClean(x);
            }}
            onIgnoreApp={(x) => {
              onIgnoreApp(x);
            }}
            onIgnorePub={(x) => {
              onIgnorePub(x);
            }}
          />
        </div>
      </td>
    </tr>
  );
}

export const AppRow = memo(AppRowImpl);
