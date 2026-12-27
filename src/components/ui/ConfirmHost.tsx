import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore, type CSSProperties, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { t } from "../../i18n";
import { cssStyles as css } from "../../styles";
import { dialogLayer, useDialogFocus } from "../../lib/useDialogFocus";
import {
  getConfirm,
  getConfirmChecked,
  setConfirmChecked,
  settleConfirm,
  subscribeConfirm,
} from "../../lib/confirm";

type HoldInput = { pointerId: number } | { key: string };

// Two Windows entries can differ by a single space. Keep exactly the text
// being confirmed, including in the controls for narrowing the selection.
const exactText: CSSProperties = { whiteSpace: "pre-wrap", overflowWrap: "anywhere" };
const exactTarget: CSSProperties = { ...exactText, fontFamily: "var(--mono)", userSelect: "text" };

function preventRepeatedActivation(event: KeyboardEvent<HTMLButtonElement>) {
  // Focus moves between steps, so a held Enter must not activate both.
  if (event.repeat && (event.key === "Enter" || event.key === " ")) event.preventDefault();
}

function actionButtonStyle(danger: boolean, disabled: boolean): CSSProperties {
  return {
    padding: "0 16px",
    borderRadius: 8,
    border: "1px solid transparent",
    fontWeight: 600,
    fontSize: 13,
    cursor: disabled ? "not-allowed" : "pointer",
    position: "relative",
    overflow: "hidden",
    opacity: disabled ? 0.45 : 1,
    // --danger-text doubles as the AA-safe button background: light #B91C1C
    // with surface text ≈5.9:1, dark #F87171 with dark text ≈7.1:1.
    background: danger ? "var(--danger-text)" : "var(--accent)",
    color: danger ? "var(--surface)" : "var(--accent-ink)",
    minWidth: 108,
    maxWidth: "100%", minHeight: 36, height: "auto", paddingBlock: 6, whiteSpace: "normal", overflowWrap: "anywhere",
  };
}

function HoldButton({
  label,
  holdLabel,
  holdMs,
  danger,
  disabled,
  alternative,
  onDone,
}: {
  label: string;
  holdLabel?: string;
  holdMs: number;
  danger?: boolean;
  disabled?: boolean;
  alternative?: ReactNode;
  onDone: () => void;
}) {
  const [progress, setProgress] = useState(0);
  const [hold, setHold] = useState<HoldInput | null>(null);
  const activeHold = useRef<HoldInput | null>(null);
  /** Set when a keyboard hold was released before the bar filled. */
  const [keyAborted, setKeyAborted] = useState(false);

  function startHold(input: HoldInput) {
    if (activeHold.current) return;
    activeHold.current = input;
    setKeyAborted(false);
    setHold(input);
  }

  const cancelHold = useCallback(() => {
    activeHold.current = null;
    setHold(null);
    setProgress(0);
  }, []);

  function endPointerHold(event: PointerEvent<HTMLButtonElement>) {
    const input = activeHold.current;
    if (input && "pointerId" in input && input.pointerId === event.pointerId) cancelHold();
  }

  useEffect(() => {
    if (!hold) return;
    const start = performance.now();
    let raf = 0;
    let current = true;
    const onVis = () => {
      if (document.visibilityState !== "visible") cancelHold();
    };
    window.addEventListener("blur", cancelHold);
    document.addEventListener("visibilitychange", onVis);
    const tick = (now: number) => {
      if (!current || activeHold.current !== hold) return;
      const p = Math.min(1, (now - start) / holdMs);
      if (p >= 1) {
        cancelHold();
        onDone();
        return;
      }
      setProgress(p);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => {
      current = false;
      window.removeEventListener("blur", cancelHold);
      document.removeEventListener("visibilitychange", onVis);
      cancelAnimationFrame(raf);
    };
  }, [hold, holdMs, onDone, cancelHold]);

  const buttonLabel = holdMs > 0 ? holdLabel ?? (hold ? t().confirmHoldHint : t().confirmHoldStart) : label;
  const base = actionButtonStyle(Boolean(danger), Boolean(disabled));

  return (
    <>
      {holdMs > 0 && (
        <span role="status" className={keyAborted ? undefined : "confirm-key-help"} style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.5, flexBasis: "100%", textAlign: "right" }}>
          {keyAborted ? t().confirmHoldKeyboardAborted : t().confirmHoldKeyboard}
        </span>
      )}
      {alternative}
      <button
        type="button"
        style={base}
        disabled={disabled}
        aria-keyshortcuts={holdMs > 0 ? "Enter Space" : undefined}
        onPointerDown={(event) => {
          if (holdMs > 0 && !disabled && event.isPrimary && event.button === 0) {
            startHold({ pointerId: event.pointerId });
          }
        }}
        onPointerUp={endPointerHold}
        onPointerMove={(event) => {
          if ((event.buttons & 1) === 0) endPointerHold(event);
        }}
        onPointerLeave={endPointerHold}
        // A cancelled pointer or a focus change means the user is no longer
        // deliberately holding this button; finishing the countdown anyway would
        // turn "press and hold" into "press once, walk away".
        onPointerCancel={endPointerHold}
        onLostPointerCapture={endPointerHold}
        onBlur={cancelHold}
        onKeyDown={(event) => {
          if (holdMs > 0 && !disabled && (event.key === "Enter" || event.key === " ")) {
            event.preventDefault();
            if (!event.repeat) startHold({ key: event.key });
          }
        }}
        onKeyUp={(event) => {
          const input = activeHold.current;
          if (!input || !("key" in input) || input.key !== event.key) return;
          // Releasing before the bar fills is a real, reportable outcome — never a
          // silent no-op the user has to guess at.
          setKeyAborted(true);
          cancelHold();
        }}
        onClick={() => {
          // This hold button ignores clicks; the separate two-step control
          // handles standard activation.
          if (holdMs <= 0 && !disabled) onDone();
        }}
      >
        {progress > 0 && (
          <span
            style={{
              position: "absolute",
              left: 0,
              top: 0,
              bottom: 0,
              width: `${progress * 100}%`,
              background: "rgba(0,0,0,.18)",
              pointerEvents: "none",
            }}
          />
        )}
        <span style={{ position: "relative" }}>{buttonLabel}</span>
      </button>
    </>
  );
}

function ConfirmBody({ opts }: { opts: NonNullable<ReturnType<typeof getConfirm>> }) {
  const L = t();
  const descriptionId = useId();
  const finalHintId = useId();
  const dialogRef = useRef<HTMLDivElement>(null);
  useDialogFocus(true, dialogRef, dialogLayer.confirm, () => settleConfirm(false, opts.id));
  const holdMs = opts.danger && (opts.holdMs ?? 600) > 0 ? (opts.holdMs ?? 600) : 0;
  const [checked, setChecked] = useState(getConfirmChecked());
  const [step, setStep] = useState<"hold" | "final" | "back">("hold");
  const twoStepRef = useRef<HTMLButtonElement>(null);
  const backRef = useRef<HTMLButtonElement>(null);
  const [toggle, setToggle] = useState(opts.toggle?.initial ?? false);
  const locked = step === "final";
  const confirm = useCallback(() => settleConfirm(true, opts.id), [opts.id]);
  const label = opts.confirmLabel || L.confirmOk;
  useLayoutEffect(() => {
    if (step === "final") backRef.current?.focus();
    if (step === "back") twoStepRef.current?.focus();
  }, [step]);
  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={opts.title}
      aria-describedby={opts.message ? descriptionId : undefined}
      tabIndex={-1}
      ref={dialogRef}
      style={{
        outline: "none",
        width: opts.sections ? "min(660px, calc(100vw - 32px))" : "min(440px, calc(100vw - 32px))",
        boxSizing: "border-box",
        maxHeight: "calc(100dvh - 32px)",
        overflow: "auto",
        overflowWrap: "anywhere",
        background: "var(--surface-elevated)",
        border: "1px solid var(--border)",
        borderRadius: 16,
        boxShadow: "var(--shadow-float)",
        padding: "24px",
        display: "flex",
        flexDirection: "column",
        gap: 12,
      }}
    >
      <div style={{ ...exactText, font: "650 19px/1.35 var(--display)", color: opts.danger ? "var(--danger-text)" : "var(--fg)" }}>{opts.title}</div>
      {opts.message && (
        <div
          id={descriptionId}
          tabIndex={opts.sections ? 0 : undefined}
          style={{
            fontSize: 13,
            lineHeight: 1.55,
            color: "var(--muted)",
            whiteSpace: "pre-wrap" as const,
            ...(opts.sections && { maxHeight: "22dvh", overflow: "auto", flexShrink: 0 }),
          }}
        >
          {opts.message}
        </div>
      )}
      <div role={opts.sections ? "region" : undefined} aria-label={opts.sections ? opts.title : undefined}
        tabIndex={opts.sections ? 0 : undefined}
        style={opts.sections ? { display: "flex", flexDirection: "column", gap: 12,
        overflow: "auto", minHeight: 0, padding: 3 } : {display:"contents"}}>
      {opts.sections && <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(min(245px, 100%), 1fr))", gap: 10 }}>
        {opts.sections.map(({ heading, text, caution }) => <section key={heading}
          style={{ background: caution ? "color-mix(in srgb, var(--warn) 9%, var(--surface))" : "var(--surface-2)", border: "1px solid var(--border)", borderRadius: 10, padding: "10px 12px",
            fontSize: 13, lineHeight: 1.55, whiteSpace: "pre-wrap", userSelect: "text" }}>
          <strong style={{ display: "block", marginBottom: 4, color: caution ? "var(--warn-ink)" : "var(--fg)" }}>
            {caution && "ⓘ "}{heading}
          </strong>
          {text}
        </section>)}
      </div>}
      {!!opts.targets?.length && <details className="confirm-targets">
        <summary>{opts.targetsLabel ?? L.cleanupReviewList(opts.targets.length)}</summary>
        {opts.targetContext && <div><bdi style={exactTarget}>{opts.targetContext}</bdi></div>}
        <ol>{opts.targets.map((path, i) => <li key={i}><bdi style={exactTarget}>{path}</bdi></li>)}</ol>
      </details>}
      {!!opts.retained?.length && <details className="confirm-targets">
        <summary>{L.reviewVendorFound} ({opts.retained.length})</summary>
        <ul>{opts.retained.map((item, i) => <li key={i}><bdi style={exactTarget}>{item}</bdi></li>)}</ul>
      </details>}
      {opts.remove && opts.remove.length > 1 && (
        <details style={{ fontSize: 12 }}>
          <summary style={{ cursor: "pointer" }}>{L.batchRemoveOne}</summary>
          {opts.remove.map((choice, i) => (
            <button key={i} type="button" style={{ ...css.btnGhost, ...exactText, textAlign: "left", height: "auto", maxWidth: "100%" }}
              disabled={locked} onClick={() => { choice.run(); settleConfirm(false, opts.id); }}>
              {L.batchRemoveOne} · <bdi style={exactText}>{choice.label}</bdi>
            </button>
          ))}
        </details>
      )}
      {opts.toggle && <label style={{ display: "flex", gap: 8, alignItems: "center", fontSize: 13 }}>
        <input type="checkbox" disabled={locked} checked={toggle} onChange={event => {
          if (locked) return;
          setToggle(event.currentTarget.checked);
          opts.toggle?.onChange(event.currentTarget.checked);
        }} />
        {opts.toggle.label}
      </label>}
      {opts.actions?.map((action, i) => (
        <button key={i} type="button" onClick={action.run}
          style={{ ...css.btnGhost, ...exactText, height: "auto", flex: "0 0 auto", display: "block", minWidth: 0, minHeight: 32, paddingBlock: 6, textAlign: "left" }}>
          {action.label}
        </button>
      ))}
      {opts.checkbox && (
        <label
          style={{
            display: "flex",
            alignItems: "flex-start",
            gap: 8,
            fontSize: 13,
            color: "var(--fg)",
            cursor: "pointer",
            userSelect: "none" as const,
          }}
        >
          <input
            type="checkbox"
            disabled={locked}
            checked={checked}
            onChange={(event) => {
              if (locked) return;
              setChecked(event.target.checked);
              setConfirmChecked(event.target.checked, opts.id);
            }}
            style={{ marginTop: 2, accentColor: "var(--accent)" }}
          />
          <span style={{ lineHeight: 1.45 }}>{opts.checkbox.label}</span>
        </label>
      )}
      {opts.checkbox?.status && <div role="status" style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.5 }}>
        {opts.checkbox.status(checked)}
      </div>}
      </div>
      <div className="confirm-actions"
        style={{
          flexShrink: 0,
          display: "flex",
          justifyContent: "flex-end",
          flexWrap: "wrap",
          gap: 8,
          marginTop: 4,
        }}
      >
        <button
          type="button"
          style={css.btnGhost}
          data-initial-focus={opts.danger || opts.actions || opts.sections ? "" : undefined}
          onClick={() => settleConfirm(false, opts.id)}
        >
          {opts.cancelLabel || L.cancel}
        </button>
        {step === "final" ? (
          <>
            <span id={finalHintId} role="status" style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.5, flexBasis: "100%", textAlign: "right" }}>
              {L.confirmTwoStepArmed}
            </span>
            <button type="button" ref={backRef} style={css.btnGhost} onClick={() => setStep("back")} onKeyDown={preventRepeatedActivation}>
              {L.confirmTwoStepBack}
            </button>
            <button
              type="button"
              style={actionButtonStyle(true, false)}
              aria-describedby={finalHintId}
              onClick={(event) => {
                // A rapid double-click on the entry must not spill into confirmation.
                if (event.detail <= 1) confirm();
              }}
              onKeyDown={preventRepeatedActivation}
            >
              {label}
            </button>
          </>
        ) : (
          <>
            <HoldButton
              key={String(checked) + String(toggle)}
              label={label}
              holdLabel={opts.holdLabel}
              holdMs={holdMs}
              danger={opts.danger}
              onDone={confirm}
              alternative={holdMs > 0 && (
                <button
                  type="button"
                  ref={twoStepRef}
                  style={css.btnGhost}
                  onClick={() => setStep("final")}
                  onKeyDown={preventRepeatedActivation}
                >
                  {L.confirmTwoStepStart}
                </button>
              )}
            />
          </>
        )}
      </div>
    </div>
  );
}

export function ConfirmHost() {
  const opts = useSyncExternalStore(subscribeConfirm, getConfirm, getConfirm);
  if (!opts) return null;
  return (
    <div
      style={{
        position: "fixed",
        animation: "remova-fade-in var(--dur-float) var(--ease-standard)",
        inset: 0,
        zIndex: dialogLayer.confirm,
        background: "rgba(15,23,42,.42)",
        display: "grid",
        placeItems: "center",
        padding: 16,
        backdropFilter: "blur(2px)",
      }}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) settleConfirm(false, opts.id);
      }}
    >
      <ConfirmBody key={opts.id} opts={opts} />
    </div>
  );
}
