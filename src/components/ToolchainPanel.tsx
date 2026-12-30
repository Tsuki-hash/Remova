import { ToolPageHeader, useToolReload } from "./ToolPage";
import { usePanelRequest } from "../hooks/useRequestSeq";
import { BackButton } from "./ui/BackButton";
import { useCallback, useEffect, useState } from "react";
import { api } from "../lib/api";
import { LocalItemIcon } from "./AppIcon";
import { t, formatSize } from "../i18n";
import { cssStyles as css } from "../styles";
import { diagnostic, useDiagnostic } from "../hooks/useDiagnostic";
import { formatError } from "../lib/format";
import { toast } from "../lib/toast";
import { ScanCompletenessNotice } from "./ScanCompletenessNotice";

/**
 * M4E.6 (read-only): Visual Studio family audit — every instance (not just
 * -latest), workload probes from the filesystem, sizes, and a bounded
 * project-consumer search under user-chosen roots. Nothing here updates or
 * uninstalls; the functional build probe stays out of this panel.
 */
export function ToolchainPanel({ onClose }: { onClose: () => void }) {
  const L = t();
  const [result, setResult] = useState<import("../types").ToolchainAuditResult | null>(null);
  const [loadError, setLoadError] = useDiagnostic();
  const [busy, setBusy] = useState(true);
  const [rootsText, setRootsText] = useState("");
  const [consumers, setConsumers] = useState<import("../types").ConsumerSearchResult | null>(null);
  const [consumerBusy, setConsumerBusy] = useState(false);

  const { next: nextScan, isCurrent: currentScan, invalidate: stopScan } = usePanelRequest();
  const scan = useCallback(async () => {
    const request = nextScan();
    setBusy(true);
    setResult(null);
    setLoadError(null);
    try {
      const r = await api.auditToolchains(request);
      if (currentScan(request)) setResult(r);
    } catch (e) {
      if (currentScan(request)) setLoadError(diagnostic(e));
    } finally {
      if (currentScan(request)) setBusy(false);
    }
  }, [nextScan, currentScan, setLoadError]);

  useEffect(() => {
    void scan();
    return stopScan;
  }, [scan, stopScan]);

  const { next, isCurrent, invalidate } = usePanelRequest();
  useEffect(() => invalidate, [invalidate]);

  const searchConsumers = async () => {
    const roots = rootsText
      .split("\n")
      .map((r) => r.trim())
      .filter(Boolean);
    if (!roots.length || consumerBusy) return;
    const request = next();
    setConsumers(null);
    setConsumerBusy(true);
    try {
      const found = await api.findProjectConsumers(roots, request);
      if (isCurrent(request)) setConsumers(found);
    } catch (e) {
      if (isCurrent(request)) toast.error(formatError(e));
    } finally {
      if (isCurrent(request)) setConsumerBusy(false);
    }
  };

  const { heading, reload } = useToolReload(scan);
  return (
    <section style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }} aria-label={L.toolchainTitle}
      data-scan-state={busy ? "pending" : loadError ? "failed" : result?.completeness?.status ?? "unknown"}>
      <ToolPageHeader titleRef={heading} tool="toolaudit" title={L.toolchainTitle}
        headline={L.introToolchain}
        hint={L.introToolchainHint} art="terminal"
        back={<BackButton onClick={onClose} />}>
        <span style={css.muted}>{L.toolReadOnly}</span>
        <div style={{ marginLeft: "auto", display: "flex", gap: 8 }}>
          <button style={{ ...css.btnGhost, height: 28 }} disabled={busy} onClick={reload}>
            {busy ? L.loadingGeneric : L.manageReload}
          </button>
        </div>
      </ToolPageHeader>
      {busy && <p role="status" style={css.muted}>{L.loadingGeneric}</p>}
      {result && <ScanCompletenessNotice completeness={result.completeness ?? {
        status: "unknown", roots_scanned: 0, failed_roots: [],
      }} />}
      {loadError && <div role="alert" style={{ color: "var(--danger-text)", margin: "6px 0" }}>{loadError}</div>}
      {result && !result.vswhere_available && (
        <div style={{ ...css.muted, fontSize: 12, margin: "6px 0" }}>{result.notes?.includes("vswhere_missing") ? L.toolchainVswhereMissing
          : result.notes?.includes("vswhere_timeout") ? L.toolchainTimedOut : L.toolchainReadFailed}</div>
      )}
      {result && result.instances.length === 0 && result.vswhere_available && (
        <p style={css.muted}>{L.toolchainNoInstances}</p>
      )}
      {result && (result.sdks?.length ?? 0) > 0 && (
        <div className="tool-sheet">
          <strong>{L.toolchainSdks}</strong>
          <span style={css.muted}> · {L.introProgress} {result.sdks?.length}</span>
          <div className="tool-data">
            {(result.sdks ?? []).map((sdk) => (
              <div key={sdk.tool} title={sdk.detail || undefined}>
                <span>{sdk.tool}</span><strong>{sdk.present ? sdk.detail || L.toolchainSdkPresent : sdk.incomplete ? L.toolchainSdkUnknown : L.toolchainSdkAbsent}</strong>
              </div>
            ))}
          </div>
        </div>
      )}
      {result && result.package_cache_kb > 0 && (
        <div style={{ ...css.muted, fontSize: 12, margin: "4px 0" }}>
          {L.toolchainPackageCache(
            formatSize(result.package_cache_kb),
            result.package_cache_capped,
          )}
        </div>
      )}
      {result &&
        result.instances.map((inst) => (
          <div key={inst.installation_path} style={{ borderTop: "1px solid var(--border)", padding: "6px 0" }}>
            <div style={{ display: "flex", gap: 8, alignItems: "center", fontWeight: 600 }}>
              <LocalItemIcon path={inst.installation_path} kind="dir" />
              {inst.display_name} <span style={{ ...css.mono, ...css.muted, fontSize: 11 }}>{inst.installation_version}</span>
            </div>
            <div className="ell" style={{ ...css.muted, fontSize: 11.5 }} title={inst.installation_path}>
              {inst.installation_path} · {formatSize(inst.size_kb)}
              {inst.size_capped ? " ≥" : ""}
            </div>
            <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginTop: 4 }}>
              <span style={{ ...css.muted, fontSize: 11 }}>
                {L.toolchainWorkload(L.toolchainMsvc, inst.has_msvc)}
              </span>
              <span style={{ ...css.muted, fontSize: 11 }}>
                {L.toolchainWorkload(L.toolchainMsbuild, inst.has_msbuild)}
              </span>
              <span style={{ ...css.muted, fontSize: 11 }}>
                {L.toolchainWorkload(L.toolchainIde, inst.has_ide)}
              </span>
            </div>
          </div>
        ))}

      <details className="tool-sheet">
        <summary>{L.toolchainConsumers}</summary>
        <p className="remova-tool-note">{L.toolchainConsumersHint}</p>
        <textarea
          style={{ ...css.input, width: "100%", minHeight: 56, fontFamily: "var(--mono)", fontSize: 11.5 }}
          placeholder={"D:\\projects\nC:\\code"}
          value={rootsText}
          onChange={(e) => {
            invalidate();
            setConsumerBusy(false);
            setConsumers(null);
            setRootsText(e.target.value);
          }}
          aria-label={L.toolchainConsumersRoots}
        />
        <button
          type="button"
          style={{ ...css.btnGhost, height: 28, marginTop: 4 }}
          disabled={consumerBusy || !rootsText.trim()}
          onClick={() => void searchConsumers()}
        >
          {consumerBusy ? L.loadingGeneric : L.toolchainSearchConsumers}
        </button>
        {consumers && (
          <div style={{ marginTop: 6 }}>
            <div style={{ ...css.muted, fontSize: 12 }}>
              {L.toolchainConsumerFound(consumers.hits.length)}
              {consumers.omitted > 0 ? ` · ${L.scanOmitted(consumers.omitted)}` : ""}
              {/* "0 found" only means "none" when every root was read. */}
              {(consumers.completeness?.status ?? "complete") !== "complete"
                ? ` · ${L.scanIncompleteNotice}`
                : ""}
            </div>
            {(consumers.completeness?.failed_roots?.length ?? 0) > 0 && (
              <div role="status" style={{ ...css.muted, fontSize: 11, marginTop: 4 }}>
                {L.scanFailedRoots(consumers.completeness.failed_roots.join(", "))}
              </div>
            )}
            <div style={{ maxHeight: 160, overflow: "auto", border: "1px solid var(--border)", borderRadius: 8 }}>
              {consumers.hits.map((h) => (
                <div key={h.path} className="ell" style={{ ...css.mono, fontSize: 11, padding: "3px 8px" }} title={h.path}>
                  {h.path}
                </div>
              ))}
            </div>
          </div>
        )}
      </details>
    </section>
  );
}
