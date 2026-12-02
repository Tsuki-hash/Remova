import { BackButton } from "./ui/BackButton";
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../lib/api";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import { formatError } from "../lib/format";
import { toast } from "../lib/toast";
import { LocalItemIcon } from "./AppIcon";
import { useRequestSeq } from "../hooks/useRequestSeq";
import { loadPortableCatalog, portableCatalogKey, savePortableCatalog } from "../lib/portableCatalog";
import { ScanCompletenessNotice } from "./ScanCompletenessNotice";

function useTraceSource<T>(read: () => Promise<T>) {
  const [state, setState] = useState<{ result: T | null; loading: boolean; error?: string }>({ result: null, loading: true });
  const { next, isCurrent, invalidate } = useRequestSeq();
  const refresh = useCallback(async () => {
    const request = next();
    setState({ result: null, loading: true });
    try {
      const result = await read();
      if (isCurrent(request)) setState({ result, loading: false });
    } catch (error) {
      if (isCurrent(request)) setState({ result: null, loading: false, error: formatError(error) });
    }
  }, [read, next, isCurrent]);
  useEffect(() => { void refresh(); return invalidate; }, [refresh, invalidate]);
  return { ...state, refresh };
}

/**
 * Read-only system-trace and portable-candidate report. Both scans are
 * evaluation-gated: only the classes whose structure admits precise matching
 * are listed, and nothing here offers deletion. Each row can still reveal the
 * file or copy the path, so the panel is not a dead end for a new user.
 */
export function TracesPanel({ onClose }: { onClose: () => void }) {
  const L = t();
  const heading = useRef<HTMLHeadingElement>(null);
  const consent = useTraceSource(api.consentOrphans);
  const candidates = useTraceSource(api.portableCandidates);
  const associations = useTraceSource(api.shellAssocOrphans);
  const { result: traces } = consent;
  const { result: portable } = candidates;
  const { result: shellAssoc } = associations;
  const completeness = traces?.completeness ?? { status: "unknown" as const, roots_scanned: 0, failed_roots: ["legacy_payload"] };
  const [catalog, setCatalog] = useState(loadPortableCatalog);
  const busy = consent.loading || candidates.loading || associations.loading;
  const scan = () => Promise.all([consent.refresh(), candidates.refresh(), associations.refresh()]);

  const copyPath = (path: string) => {
    if (!navigator.clipboard) return;
    void navigator.clipboard.writeText(path).then(
      () => toast.success(L.pathCopied),
      () => toast.error(L.pathCopyFailed),
    );
  };
  const reveal = (path: string) => {
    void api.openPath(path).catch((e) => toast.error(formatError(e)));
  };
  const openPrivacySettings = () => reveal("ms-settings:privacy");
  const updateCatalog = (entries: ReturnType<typeof loadPortableCatalog>) => {
    if (savePortableCatalog(entries)) setCatalog(entries);
    else toast.error(L.tracesPortableSaveFailed);
  };
  const registered = new Set(catalog.map(entry => portableCatalogKey(entry.exe_path)));

  return (
    <section style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }} aria-label={L.tracesTitle}>
      <div className="remova-tool-heading">
        <h2 ref={heading} tabIndex={-1}>{L.tracesTitle}</h2>
        <div style={{ marginLeft: "auto", display: "flex", gap: 8 }}>
          <button style={{ ...css.btnGhost, height: 28 }} disabled={busy} onClick={() => void scan()}>
            {busy ? L.loadingGeneric : L.manageReload}
          </button>
          <BackButton onClick={onClose} />
        </div>
      </div>

      <p className="remova-tool-note">{L.tracesIntro}</p>

      {[
        { source: consent, label: L.tracesConsent },
        { source: candidates, label: L.tracesPortable },
        { source: associations, label: L.shellAssocFailed },
      ].map(({ source, label }) => source.error !== undefined && (
        <div key={label} role="alert" style={{ color: "var(--danger-text)", marginBottom: 8 }}>
          <span>{label}</span>{" "}{source.error}{" "}
          <button type="button" style={css.btnGhost} aria-label={`${L.manageReload} · ${label}`} onClick={event => {
            if (document.activeElement === event.currentTarget) heading.current?.focus();
            void source.refresh();
          }}>{L.manageReload}</button>
        </div>
      ))}
      {busy && <p role="status" style={css.muted}>{L.loadingGeneric}</p>}
      {traces && <ScanCompletenessNotice completeness={completeness} />}

      {traces && (
        <>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <div style={{ fontWeight: 600 }}>{L.tracesConsent}</div>
            {traces.consent_orphans.length > 0 && (
              <button
                type="button"
                style={{ ...css.btnGhost, height: 26, marginLeft: "auto" }}
                onClick={openPrivacySettings}
              >
                {L.tracesConsentSettings}
              </button>
            )}
          </div>
          <div style={{ ...css.muted, fontSize: 12, margin: "4px 0 6px" }}>{L.tracesConsentHint}</div>
          {traces.consent_orphans.length === 0 ? (
            <p style={css.muted}>
              {completeness.status === "complete" ? L.tracesConsentEmpty : L.scanEmptyNone}
            </p>
          ) : (
            <div style={{ border: "1px solid var(--border)", borderRadius: 8, maxHeight: 180, overflow: "auto" }}>
              {traces.consent_orphans.map((o) => (
                <div
                  key={`${o.key}|${o.exe_path}`}
                  style={{
                    display: "flex",
                    gap: 8,
                    padding: "6px 8px",
                    borderBottom: "1px solid var(--border)",
                    fontSize: 12,
                  }}
                >
                  <LocalItemIcon path={o.exe_path} />
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div className="ell" style={{ fontFamily: "var(--mono)", fontSize: 11.5 }} title={o.exe_path}>
                      {o.exe_path}
                    </div>
                    <div style={{ ...css.muted, fontSize: 11 }}>
                      {L.tracesCapabilityPrefix}
                      {o.capability}
                    </div>
                  </div>
                  <button
                    type="button"
                    style={{ ...css.btnGhost, height: 26, padding: "0 8px", flexShrink: 0, alignSelf: "flex-start" }}
                    aria-label={`${L.copyPath}: ${o.exe_path}`}
                    onClick={() => copyPath(o.exe_path)}
                  >
                    {L.copyPath}
                  </button>
                </div>
              ))}
            </div>
          )}
          {traces.omitted > 0 && (
            <div style={{ ...css.muted, fontSize: 12, marginTop: 4 }}>{L.scanOmitted(traces.omitted)}</div>
          )}
        </>
      )}

      {portable && (
        <>
          <div style={{ fontWeight: 600, marginTop: 12 }}>{L.tracesPortable}</div>
          <div style={{ ...css.muted, fontSize: 12, margin: "4px 0 6px" }}>{L.tracesPortableHint}</div>
          {portable.candidates.length === 0 ? (
            <p style={css.muted}>{portable.incomplete ? L.scanEmptyNone : L.tracesPortableEmpty}</p>
          ) : (
            <div style={{ border: "1px solid var(--border)", borderRadius: 8, maxHeight: 180, overflow: "auto" }}>
              {portable.candidates.map((c) => (
                <div
                  key={c.exe_path}
                  style={{
                    display: "flex",
                    gap: 8,
                    padding: "6px 8px",
                    borderBottom: "1px solid var(--border)",
                    fontSize: 12,
                  }}
                >
                  <LocalItemIcon path={c.exe_path} />
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div className="ell" style={{ fontFamily: "var(--mono)", fontSize: 11.5 }} title={c.exe_path}>
                      {c.exe_path}
                    </div>
                    <div style={{ ...css.muted, fontSize: 11 }}>
                      {L.tracesRulePrefix}
                      {c.rule_name}
                    </div>
                  </div>
                  <button
                    type="button"
                    style={{ ...css.btnGhost, height: 26, padding: "0 8px", flexShrink: 0, alignSelf: "flex-start" }}
                    aria-label={`${L.openLocation}: ${c.exe_path}`}
                    onClick={() => reveal(c.exe_path)}
                  >
                    {L.openLocation}
                  </button>
                  <button
                    type="button"
                    style={{ ...css.btnGhost, height: 26, padding: "0 8px", flexShrink: 0, alignSelf: "flex-start" }}
                    aria-label={`${L.copyPath}: ${c.exe_path}`}
                    onClick={() => copyPath(c.exe_path)}
                  >
                    {L.copyPath}
                  </button>
                  <button type="button" style={{ ...css.btnGhost, height: 26, flexShrink: 0 }}
                    disabled={registered.has(portableCatalogKey(c.exe_path))}
                    aria-label={`${registered.has(portableCatalogKey(c.exe_path)) ? L.tracesPortableRegistered : L.tracesPortableRegister}: ${c.exe_path}`}
                    onClick={() => updateCatalog([...catalog, c])}>
                    {registered.has(portableCatalogKey(c.exe_path)) ? L.tracesPortableRegistered : L.tracesPortableRegister}
                  </button>
                </div>
              ))}
            </div>
          )}
          {portable.incomplete && <p role="status">{L.scanIncompleteNotice}</p>}
          {!portable.incomplete && portable.omitted > 0 && (
            <div style={{ ...css.muted, fontSize: 12, marginTop: 4 }}>{L.scanOmitted(portable.omitted)}</div>
          )}
        </>
      )}

      {!!catalog.length && (
        <details className="remova-tool-disclosure">
          <summary>{L.tracesPortableCatalog(catalog.length)}</summary>
          <p className="remova-tool-note">{L.tracesPortableLocalOnly}</p>
          <ul style={{ paddingInlineStart: 16 }}>
            {catalog.map(entry => (
              <li key={portableCatalogKey(entry.exe_path)} style={{ marginBottom: 6, overflowWrap: "anywhere" }}>
                <code>{entry.exe_path}</code>{" "}
                <button type="button" style={css.btnGhost} aria-label={`${L.openLocation}: ${entry.exe_path}`}
                  onClick={() => reveal(entry.exe_path)}>{L.openLocation}</button>{" "}
                <button type="button" style={css.btnGhost}
                  aria-label={`${L.tracesPortableForget}: ${entry.exe_path}`}
                  onClick={() => updateCatalog(catalog.filter(saved => saved !== entry))}>{L.tracesPortableForget}</button>
              </li>
            ))}
          </ul>
        </details>
      )}

      {shellAssoc && (
        <ScanCompletenessNotice completeness={shellAssoc.completeness} />
      )}

      <details className="remova-tool-disclosure">
        <summary>{L.tracesTechSummary}</summary>
        <div style={{ ...css.muted, fontSize: 12, marginTop: 4 }}>

  {shellAssoc && shellAssoc.omitted > 0 && (
    <div style={{ ...css.muted, fontSize: 12 }}>{L.orphanOmitted(shellAssoc.omitted)}</div>
  )}
  {shellAssoc && shellAssoc.orphans.length > 0 && (
    <div role="note" style={{ marginTop: 10, borderTop: "1px solid var(--border)", paddingTop: 8 }}>
      <div style={{ fontWeight: 600 }}>{L.shellAssocTitle}</div>
      <div style={{ fontSize: 12, margin: "4px 0 6px" }}>{L.shellAssocHint}</div>
      <div style={{ border: "1px solid var(--border)", borderRadius: 8, maxHeight: 180, overflow: "auto" }}>
        {shellAssoc.orphans.map((o) => (
          <div key={o.class + "|" + o.exe_path} style={{ display: "flex", gap: 8, padding: "6px 8px", borderBottom: "1px solid var(--border)", fontSize: 12, alignItems: "center" }}>
            <LocalItemIcon path={o.exe_path} />
            <span style={{ ...css.mono, fontSize: 11, flexShrink: 0 }}>{o.class}</span>
            <span className="ell" style={{ ...css.mono, fontSize: 11, flex: 1 }} title={o.exe_path}>{o.exe_path}</span>
            <button type="button" style={{ ...css.btnGhost, height: 24, padding: "0 8px", flexShrink: 0 }} aria-label={L.copyPath + ": " + o.exe_path} onClick={() => copyPath(o.exe_path)}>
              {L.copyPath}
            </button>
          </div>
        ))}
      </div>
      <div style={{ fontSize: 11, marginTop: 4 }}>{L.shellAssocNote}</div>
    </div>
  )}

</div>
        <div style={{ ...css.muted, fontSize: 12, marginTop: 4 }}>{L.tracesNote}</div>
      </details>
    </section>
  );
}
