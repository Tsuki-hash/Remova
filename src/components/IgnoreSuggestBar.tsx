import { useState } from "react";
import { orderedIgnoreRequest } from "../lib/ignoreApps";
import { api, type IgnoreLists } from "../lib/api";
import { CloseGlyph } from "./ui/Glyph";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import { formatError } from "../lib/format";
import { toast } from "../lib/toast";
import type { IgnoreSuggestion } from "../types";

export function IgnoreSuggestBar({
  suggestions,
  expected,
  onApplied,
  onDismiss,
}: {
  suggestions: IgnoreSuggestion[];
  expected?: IgnoreLists;
  onApplied: (p: string[], n: string[], paths: string[]) => void;
  onDismiss: () => void;
}) {
  const L = t();
  const [pending,setPending] = useState(false);
  if (!suggestions.length) return null;
  return (
    <div
      style={{
        marginBottom: 8,
        padding: "8px 12px",
        borderRadius: 8,
        border: "1px solid var(--border)",
        background: "var(--surface-2)",
        fontSize: 13,
        display: "flex",
        gap: 10,
        flexWrap: "wrap",
        alignItems: "center",
        flexShrink: 0,
      }}
    >
      <strong>{L.ignoreSuggestTitle}</strong>
      <span style={{ color: "var(--muted)", flex: "1 1 180px" }}>
        {suggestions
          .map((s) => {
            const reason =
              s.reason === "shared_root"
                ? L.ignoreSuggestSharedRoot
                : s.reason === "publisher_shared_paths"
                  ? L.ignoreSuggestPublisher
                  : s.reason;
            return `${s.value} (${reason})`;
          })
          .join("; ")}
      </span>
      <button
        style={css.btnSm}
        disabled={pending}
        onClick={() => {
          setPending(true);
          void (async () => {
            try {
              const ig = await orderedIgnoreRequest(() => api.applyIgnoreSuggestions(suggestions, expected));
              onApplied(ig.publishers || [], ig.names || [], ig.paths || []);
              toast.success(L.ignoreSuggestDone);
            } catch (e) {
              toast.error(formatError(e));
            } finally {
              setPending(false);
            }
          })();
        }}
      >
        {L.ignoreSuggestApply}
      </button>
      <button style={css.btnSm} onClick={onDismiss} aria-label={L.panelClose}>
        <CloseGlyph />
      </button>
    </div>
  );
}
