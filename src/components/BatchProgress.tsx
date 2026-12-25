import { useLayoutEffect, useRef } from "react";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";

export function BatchProgress({
  index,
  total,
  current,
  onCancel,
}: {
  onCancel?: () => void;
  index: number;
  total: number;
  current: string;
}) {
  const L = t();
  const cancel = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    // The opener unmounts during preflight. Do not take focus back from a
    // dialog or from someone already using another control.
    if (document.activeElement === document.body) cancel.current?.focus();
  }, [current]);
  return (
    <div style={{ ...css.card, minWidth: 0, marginBottom: 12, padding: "10px 14px", fontSize: 13 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 12 }}>
        <span className="ell" title={current} style={{ flex: "1 1 0", minWidth: 0 }}>
          {index}/{total} · {current}
        </span>
        <span style={{ ...css.muted, maxWidth: "45%", overflowWrap: "anywhere" }}>{L.batchCancelHint}</span>
        {onCancel && <button type="button" ref={cancel} style={{ ...css.btnGhost, flexShrink: 0 }}
          onClick={onCancel}>{L.batchCancel}</button>}
      </div>
      <div
        role="progressbar"
        aria-label={L.batchProgressLabel}
        aria-valuemin={0}
        aria-valuemax={Math.max(total, 1)}
        aria-valuenow={index}
        aria-valuetext={`${index}/${total}`}
        style={{
          marginTop: 8,
          height: 6,
          borderRadius: 3,
          background: "var(--th-bg)",
          overflow: "hidden",
        }}
      >
        <div
          style={{
            width: `${total ? (index / total) * 100 : 0}%`,
            height: "100%",
            background: "var(--accent)",
            transition: "width 0.2s",
          }}
        />
      </div>
    </div>
  );
}
