import { useState } from "react";
import { api } from "../lib/api";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import { diagnostic, useDiagnostic } from "../hooks/useDiagnostic";
import type { RegistryCheckResult } from "../types";

/** Explicit, read-only deep key search. Never offers a delete control. */
export function DeepRegistryCheck({ appName }: { appName: string }) {
  const L = t();
  const [result, setResult] = useState<RegistryCheckResult | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useDiagnostic();

  const run = async () => {
    setBusy(true);
    setError(null);
    setResult(null);
    try {
      setResult(await api.deepRegistryCheck(appName));
    } catch (e) {
      const message = diagnostic(e);
      setError(() => {
        const reason = message();
        if (reason.includes("deep_registry_too_generic")) return t().deepRegistryTooGeneric;
        if (reason.includes("deep_registry_invalid_name")) return t().deepRegistryInvalidName;
        return reason;
      });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div style={{ marginTop: 10, fontSize: 12 }}>
      <div style={{ display: "flex", gap: 8, alignItems: "center", justifyContent: "flex-end" }}>
        <span style={{ ...css.muted }}>{L.deepRegistryReadOnly}</span>
        <button
          style={{ ...css.btn, height: 30 }}
          disabled={busy}
          onClick={() => void run()}
        >
          {busy ? L.deepRegistryChecking : L.deepRegistryCheck}
        </button>
      </div>
      {error && (
        <div role="alert" style={{ marginTop: 6, color: "var(--danger-text)" }}>
          {L.deepRegistryFailed(error)}
        </div>
      )}
      {result && (
        <div style={{ marginTop: 6 }}>
          <div style={{ fontWeight: 600 }}>{L.deepRegistryHits(result.hits.length)}</div>
          {result.truncated && <div style={css.muted}>{L.deepRegistryTruncated}</div>}
          {result.timed_out && <div style={css.muted}>{L.deepRegistryTimedOut}</div>}
          {result.sources?.filter(s => s.state !== "complete").map(s => <div key={s.root}>{s.root} · {s.scanned} · {L.rvRescanIncomplete}</div>)}
          {result.hits.length === 0 ? (
            result.truncated || result.timed_out || result.sources?.some(s=>s.state !== "complete") ? null :
            <div style={css.muted}>{L.deepRegistryEmpty}</div>
          ) : (
            <ul style={{ margin: "4px 0 0", paddingLeft: 18 }}>
              {result.hits.map((hit) => (
                <li key={hit.key} style={{ overflowWrap: "anywhere" }}>
                  <code>{hit.key}</code>
                  <span style={css.muted}>
                    {" · "}
                    {hit.detail === "top_level"
                      ? L.deepRegistryTopLevel
                      : hit.detail === "nested"
                        ? L.deepRegistryNested
                        : hit.detail === "nested_weak"
                          ? L.deepRegistryNestedWeak
                          : hit.detail}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </div>
  );
}
