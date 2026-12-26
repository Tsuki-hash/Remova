import { useLayoutEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { CloseGlyph } from "./ui/Glyph";
import { cssStyles as css } from "../styles";

/** Retry the read only. Keep the same focused control on a second failure
 * and announce completion in place until the user leaves that status. */
export function PathCheckError({ retry, pending, message, label }: {
  retry?: () => void;
  pending: boolean;
  message?: string;
  label?: string;
}) {
  const L = t();
  const [focused,setFocused] = useState(false);
  const status = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (focused && !pending && !retry && document.activeElement === document.body) {
      status.current?.focus({ preventScroll: true });
    }
  },[focused,pending,retry]);
  if (!retry && !focused) {
    return pending && label ? <div role="status" style={css.muted}>{L.loadingGeneric}</div> : null;
  }
  const done = !retry && !pending;
  return <div ref={status} role={retry ? "alert" : "status"} tabIndex={-1}
    onFocus={() => setFocused(true)}
    onBlur={event => { if (!event.currentTarget.contains(event.relatedTarget)) setFocused(false); }}
    style={{ ...css.card, padding: "8px 12px", flexShrink: 0 }}>
    {done ? L.ignoreLoaded : <>
      {retry && (message ?? L.inventoryRules)}{" "}
      <button type="button" aria-disabled={!retry} style={css.btnSm}
        onClick={() => retry?.()}>{retry ? (label ?? L.retry) : L.loadingGeneric}</button>
    </>}
  </div>;
}

export function ErrorBanner({ error, onDismiss }: { error: string; onDismiss: () => void }) {
  const L = t();
  return (
    <div
      style={{
        display: "flex",
        alignItems: "flex-start",
        gap: 12,
        marginBottom: 12,
        padding: "10px 12px",
        borderRadius: 10,
        border: "1px solid #fca5a5",
        background: "var(--surface)",
        color: "var(--danger)",
        fontSize: 13,
        lineHeight: 1.45,
        flexShrink: 0,
        flexBasis: "auto",
        minHeight: 40,
        overflow: "visible",
      }}
      role="alert"
    >
      <span style={{ flex: 1 }}>{error}</span>
      <button
        style={{
          ...css.btnGhost,
          height: 28,
          padding: "0 10px",
          color: "var(--danger)",
          flexShrink: 0,
        }}
        onClick={onDismiss}
      >
        {L.errorDismiss}
      </button>
    </div>
  );
}

export function AiRiskBanner({ risk, onDismiss }: { risk: string; onDismiss: () => void }) {
  const L = t();
  return (
    <div
      style={{
        marginBottom: 8,
        padding: "8px 12px",
        borderRadius: 8,
        background: "var(--accent-soft)",
        color: "var(--fg)",
        fontSize: 13,
        lineHeight: 1.5,
        flexShrink: 0,
      }}
    >
      <strong>{L.aiRiskTitle}: </strong>
      {risk}
      <span style={{ color: "var(--muted)", marginLeft: 8 }}>· {L.aiDisclaimer}</span>
      <button style={{ ...css.btnSm, marginLeft: 10, height: 24 }} onClick={onDismiss} aria-label={L.panelClose}>
        <CloseGlyph />
      </button>
    </div>
  );
}
