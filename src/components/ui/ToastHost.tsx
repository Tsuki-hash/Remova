import { useRef, useState, useSyncExternalStore } from "react";
import { CloseGlyph } from "./Glyph";
import { t } from "../../i18n";
import { cssStyles as css } from "../../styles";
import { dismissToast, getToasts, subscribeToasts, type ToastItem } from "../../lib/toast";

const KIND_COLOR: Record<ToastItem["kind"], string> = {
  success: "var(--ok-ink)",
  error: "var(--danger-text)",
  info: "var(--accent-text)",
};

const KIND_BG: Record<ToastItem["kind"], string> = {
  success: "var(--surface)",
  error: "var(--surface)",
  info: "var(--surface)",
};

export function ToastHost() {
  const items = useSyncExternalStore(subscribeToasts, getToasts, getToasts);
 // Keep the live region mounted so screen readers observe text changes.
  return (
    <div
      aria-live="polite"
      aria-atomic="false"
      style={{
        position: "fixed",
        right: 16,
        bottom: 16,
        zIndex: 900,
        display: "flex",
        flexDirection: "column-reverse",
        gap: 8,
        maxWidth: "min(420px, calc(100vw - 32px))",
        maxHeight: "calc(100vh - 32px)",
        overflowY: "auto",
        pointerEvents: "none",
      }}
    >
      {items.slice().reverse().map(item => (
        <NoticeCard key={item.copies ? "copies" : item.id} current={item} />
      ))}
    </div>
  );
}

function NoticeCard({current}: {current: ToastItem}) {
  const L = t();
  const [selected, setSelected] = useState<number>();
  const toggle = useRef<HTMLButtonElement>(null);
  const copies = current.copies;
  const count = copies?.length ?? 0;
  const selectedIndex = copies?.findIndex(entry => entry.id === selected) ?? -1;
  const expanded = count > 1 && selectedIndex >= 0;
  const index = expanded ? selectedIndex : count - 1;
  const item = copies?.[index] ?? current;
  const collapse = () => {
    setSelected(undefined);
    toggle.current?.focus();
  };
  return (
    <div
      onKeyDown={event => {
        if (expanded && event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          collapse();
        }
      }}
      style={{
        pointerEvents: "auto",
        display: "flex",
        flexShrink: 0,
        gap: 10,
        alignItems: "flex-start",
        padding: "12px 14px",
        borderRadius: 12,
        border: "1px solid var(--border)",
        borderLeft: `3px solid ${KIND_COLOR[item.kind]}`,
        background: KIND_BG[item.kind],
        boxShadow: "0 6px 24px rgba(0,0,0,.12)",
        fontSize: 13,
        lineHeight: 1.45,
      }}
    >
      <span
        style={{
          width: 8,
          height: 8,
          borderRadius: 99,
          background: KIND_COLOR[item.kind],
          marginTop: 6,
          flexShrink: 0,
        }}
      />
      <div style={{ flex: 1, minWidth: 0 }}>
        <div style={{ fontWeight: 600, color: "var(--fg)", whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>{item.message}</div>
        {item.detail && (
          <div
            // The detail often carries the actionable reason — wrap it
            // for error/sticky toasts; keep one-line ellipsis for the rest.
            className={item.kind === "error" || item.sticky ? undefined : "ell"}
            tabIndex={item.kind === "error" || item.sticky ? 0 : undefined}
            style={{
              color: "var(--muted)",
              fontSize: 12,
              marginTop: 2,
              ...(item.kind === "error" || item.sticky
                ? { whiteSpace: "pre-wrap" as const, overflowWrap: "anywhere" as const,
                    maxHeight: "min(12em, 35vh)", overflowY: "auto" as const, userSelect: "text" as const }
                : {}),
            }}
            title={item.detail}
          >
            {item.detail}
          </div>
        )}
        {copies && count > 1 && <div style={{display:"flex",gap:4,flexWrap:"wrap",marginTop:6,alignItems:"center"}}>
          <button type="button" style={css.btnGhost} ref={toggle} aria-expanded={expanded}
            onClick={() => expanded ? collapse() : setSelected(current.id)}>{L.copyReceipts(count)}</button>
          {expanded && <>
            <button type="button" style={css.btnGhost} aria-disabled={index === 0}
              onClick={() => { if (index > 0) setSelected(copies[index - 1]!.id); }}>{L.memberPrevious}</button>
            <span>{index + 1} / {count}</span>
            <button type="button" style={css.btnGhost} aria-disabled={index === count - 1}
              onClick={() => { if (index < count - 1) setSelected(copies[index + 1]!.id); }}>{L.memberNext}</button>
          </>}
        </div>}
        {item.action && <button type="button" style={{...css.btnGhost,marginTop:6}} onClick={item.action.run}>
          {item.action.label}
        </button>}
      </div>
      <button
        type="button"
        aria-label={L.errorDismiss}
        style={{
          border: "none",
          background: "transparent",
          color: "var(--muted)",
          cursor: "pointer",
          fontSize: 16,
          lineHeight: 1,
          padding: 2,
          flexShrink: 0,
        }}
        onClick={() => {
          if (expanded && copies) setSelected((copies[index - 1] ?? copies[index + 1])?.id);
          dismissToast(item.id);
        }}
      >
        <CloseGlyph />
      </button>
    </div>
  );
}
