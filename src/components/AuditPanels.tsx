import { ToolPageHeader, useToolReload } from "./ToolPage";
import { ToolEmpty } from "./MoreToolCard";
import { BackButton } from "./ui/BackButton";
import { useCallback, useEffect, useState } from "react";
import { api } from "../lib/api";
import { t, formatSize } from "../i18n";
import { cssStyles as css } from "../styles";
import { diagnostic, useDiagnostic } from "../hooks/useDiagnostic";
import { formatError } from "../lib/format";
import { backendErrorText } from "../lib/backendText";
import { ScanCompletenessNotice } from "./ScanCompletenessNotice";
import { LocalItemIcon } from "./AppIcon";
import type { InventoryScan, MsiConsistencyReport, ProductFamily, ScanCompleteness } from "../types";
import { normalizeScan } from "../lib/scopedScan";
import { usePanelRequest } from "../hooks/useRequestSeq";

const FAMILIES_PER_PAGE = 100;
// Rows of one MSI diagnosis page. A large inventory used to mount every row,
// and its collapsed product code, before the first frame.
const MSI_PRODUCTS_PER_PAGE = 100;

function VectorFamily({ family, rulesUnavailable }: { family: ProductFamily; rulesUnavailable?: boolean }) {
  const L = t();
  const hidden = rulesUnavailable ? L.hiddenName : L.backendAppIgnored;
  const [open, setOpen] = useState(false);
  return (
    <details style={{ marginTop: 6, borderTop: "1px solid var(--border)", paddingTop: 6 }}
      onToggle={event => setOpen(event.currentTarget.open)}>
      <summary style={{ cursor: "pointer", fontWeight: 600 }}>
        {family.family || hidden}{" "}
        <span style={css.muted}>{L.vectorsVectorCount(family.vectors.length)}</span>
      </summary>
      {open && family.vectors.map((v) => (
        <div
          key={v.vector_id}
          style={{
            display: "flex",
            gap: 10,
            padding: "6px 8px",
            borderBottom: "1px solid var(--border)",
            fontSize: 12,
            alignItems: "center",
            flexWrap: "wrap",
          }}
        >
          {v.install_location && <LocalItemIcon path={v.install_location} kind="dir" />}
          <span style={{ ...css.mono, flexShrink: 0 }}>{v.source}</span>
          <span>{v.version}</span>
          <span className="ell" style={{ ...css.muted, flex: 1, minWidth: 120 }} title={v.install_location}>
            {v.name ? v.install_location || L.vectorsNoLocation : hidden}
          </span>
          {v.estimated_size_kb > 0 && (
            <span style={{ ...css.mono, color: "var(--muted)" }}>{formatSize(v.estimated_size_kb)}</span>
          )}
          {v.per_user && <span style={{ ...css.muted, fontSize: 11 }}>{L.vectorsPerUser}</span>}
        </div>
      ))}
    </details>
  );
}

/**
 * M4E.2 (read-only): product families with one row per install vector, so a
 * product installed per-machine AND per-user (or as an MSIX / CLI twin) is
 * visible as what it is. Grouping is display-only — each row is still
 * uninstalled through its own record.
 */
export function VectorsPanel({ onClose }: { onClose: () => void }) {
  const L = t();
  const [result, setResult] = useState<(InventoryScan<ProductFamily> & {rulesUnavailable?: boolean}) | null>(null);
  const families = result?.items;
  const [page, setPage] = useState(0);
  const pageCount = Math.ceil((families?.length ?? 0) / FAMILIES_PER_PAGE);
  const [loadError, setLoadError] = useDiagnostic();
  const { next, isCurrent, invalidate } = usePanelRequest();

  const load = useCallback(async () => {
    const request = next();
    setResult(null);
    setPage(0);
    setLoadError(null);
    try {
      const raw = await api.installVectors(request);
      if (isCurrent(request)) setResult({...normalizeScan(raw),rulesUnavailable: !Array.isArray(raw) && raw?.rules_unavailable});
    } catch (e) {
      if (isCurrent(request)) setLoadError(diagnostic(e));
    }
  }, [next, isCurrent, setLoadError]);
  const { heading, reload } = useToolReload(load);
  useEffect(() => {
    void load();
    return invalidate;
  }, [load, invalidate]);

  return (
    <section style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }} aria-label={L.vectorsTitle}
      data-scan-state={loadError ? "failed" : result?.rulesUnavailable && result.completeness.status==="complete" ? "partial" : result?.completeness.status ?? "pending"}>
      <ToolPageHeader tool="vectors" titleRef={heading} title={L.vectorsTitle}
        headline={L.introVectors}
        hint={L.introVectorsHint} art="apps"
        back={<BackButton onClick={onClose} />}>
        <span style={css.muted}>{L.toolReadOnly}</span>
        <button type="button" style={{ ...css.btnGhost, marginLeft: "auto" }}
          disabled={!result && !loadError} onClick={reload}>{L.manageReload}</button>
      </ToolPageHeader>

      {loadError && (
        <div role="alert" style={{ color: "var(--danger-text)", marginBottom: 8 }}>{loadError}</div>
      )}
      {!families && !loadError && <p style={css.muted}>{L.loadingGeneric}</p>}
      {result?.rulesUnavailable && <p role="alert" style={{color:"var(--danger-text)"}}>{L.inventoryRules}</p>}
      {result && <ScanCompletenessNotice completeness={result.completeness} />}
      {!result?.rulesUnavailable && result?.completeness.status === "complete" && families?.length === 0 && <ToolEmpty>{L.vectorsEmpty}</ToolEmpty>}
      {families && families.length > 0 && (
        <p style={{ ...css.muted, fontSize: 12 }}>{L.vectorsFamilies(families.length)}</p>
      )}

      {pageCount > 1 && (
        <nav aria-label={L.vectorsTitle} style={css.toolbar}>
          <button type="button" style={{ ...css.btnGhost, opacity: page === 0 ? 0.5 : 1 }} aria-disabled={page === 0}
            onClick={() => setPage(p => Math.max(0, p - 1))}>{L.vectorsPreviousPage}</button>
          <span role="status" style={css.muted}>{L.vectorsPage(page + 1, pageCount)}</span>
          <button type="button" style={{ ...css.btnGhost, opacity: page + 1 >= pageCount ? 0.5 : 1 }} aria-disabled={page + 1 >= pageCount}
            onClick={() => setPage(p => Math.min(pageCount - 1, p + 1))}>{L.vectorsNextPage}</button>
        </nav>
      )}
      {families?.slice(page * FAMILIES_PER_PAGE, (page + 1) * FAMILIES_PER_PAGE).map(family => (
        <VectorFamily key={family.family || family.vectors[0]?.vector_id} family={family} rulesUnavailable={result?.rulesUnavailable} />
      ))}
    </section>
  );
}

/**
 * M4E.3 (read-only): MSI database cross-check. Each row names which of the
 * three views (Uninstall record / Installer key / product database) answered,
 * and what that means — the class is the diagnosis, not a deletion offer.
 */
export function MsiPanel({ onClose }: { onClose: () => void }) {
  const L = t();
  const [report, setReport] = useState<MsiConsistencyReport | null>(null);
  const [loadError, setLoadError] = useDiagnostic();
  const [page, setPage] = useState(0);
  const { next, isCurrent, invalidate } = usePanelRequest();

  // The loading state, the report and the error belong to one request. A
  // refresh clears the previous conclusion first, so a failed one cannot leave
  // it on screen as if it were the new result, and a late answer from an
  // older request cannot replace a newer one.
  const scan = useCallback(async () => {
    const request = next();
    setReport(null);
    setPage(0);
    setLoadError(null);
    try {
      const response = await api.msiConsistency(request);
      if (isCurrent(request)) setReport(response);
    } catch (e) {
      if (isCurrent(request)) setLoadError(() => backendErrorText(formatError(e)));
    }
  }, [next, isCurrent, setLoadError]);
  const { heading, reload } = useToolReload(scan);
  useEffect(() => {
    void scan();
    return invalidate;
  }, [scan, invalidate]);

  // A report without completeness comes from an older backend: nothing in it
  // can be treated as a complete view.
  const completeness: ScanCompleteness = report?.completeness ?? {
    status: "unknown",
    roots_scanned: 0,
    failed_roots: ["legacy_payload"],
  };
  const products = report?.products ?? [];
  const pageCount = Math.ceil(products.length / MSI_PRODUCTS_PER_PAGE);
  const loading = report === null && loadError === null;

  const classLabel = (cls: string): string =>
    ({
      consistent: L.msiClassConsistent,
      missing_location: L.msiClassMissingLocation,
      record_only: L.msiClassRecordOnly,
      key_only: L.msiClassKeyOnly,
      db_only: L.msiClassDbOnly,
      db_missing: L.msiClassDbMissing,
      inconclusive: L.msiClassInconclusive,
    })[cls] ?? L.msiClassUnknown(cls);

  // Notes describe one collection source, not the result of all three views.
  // Keep unknown/legacy notes neutral instead of guessing an MSI API failure.
  const noteLabel = (note: string): string => {
    if (note === "uninstall_ok") return L.msiUninstallOk;
    if (note === "installer_keys_ok") return L.msiInstallerKeysOk;
    if (note === "msi_db_ok") return L.msiDbOk;
    if (note === "uninstall_unavailable:inventory_completeness_unknown") return L.msiUninstallUnknown;
    if (note.startsWith("uninstall_unavailable:")) return L.msiUninstallUnavailable;
    if (note.startsWith("installer_keys_unavailable:") || note.startsWith("installer_keys_unreadable:")) {
      return L.msiInstallerKeysUnavailable;
    }
    if (note.startsWith("msi_db_unavailable:")) return L.msiDbUnavailable;
    return L.msiSourceUnknown;
  };

  return (
    <section style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }} aria-label={L.msiTitle}
      data-scan-state={loading ? "pending" : loadError ? "failed" : report?.rules_unavailable && completeness.status==="complete" ? "partial" : completeness.status}>
      <ToolPageHeader tool="msi" titleRef={heading} title={L.msiTitle}
        headline={L.introMsi}
        hint={L.introMsiHint} art="report"
        back={<BackButton onClick={onClose} />}>
        <span style={css.muted}>{L.toolReadOnly}</span>
        <div style={{ marginLeft: "auto", display: "flex", gap: 8 }}>
          <button style={{ ...css.btnGhost, height: 28 }} disabled={loading} onClick={reload}>
            {loading ? L.loadingGeneric : L.manageReload}
          </button>
        </div>
      </ToolPageHeader>
      {loading && <p role="status" style={css.muted}>{L.loadingGeneric}</p>}
      {loadError && (
        <div role="alert" style={{ color: "var(--danger-text)", marginBottom: 8 }}>
          <div>{loadError}</div>
          <div style={css.muted}>{L.msiRefreshFailed}</div>
        </div>
      )}
      {report && (
        <>
          {report.rules_unavailable && <p role="alert" style={{color:"var(--danger-text)"}}>{L.inventoryRules}</p>}
          <ScanCompletenessNotice completeness={completeness} />
          {report.notes.length > 0 && (
            <details className="remova-tool-disclosure">
              <summary>{L.msiSources}</summary>
              <div className="remova-tool-note">
                {report.notes.map((n) => (
                  <div key={n}>{noteLabel(n)}</div>
                ))}
              </div>
            </details>
          )}
          {products.length === 0 && !report.rules_unavailable && (completeness.status === "complete"
            ? <ToolEmpty>{L.msiEmpty}</ToolEmpty>
            : <p role="note" style={css.muted}>{L.msiEmptyIncomplete}</p>)}
          {products.length > 0 && (
            <>
              <p style={{ ...css.muted, fontSize: 12 }}>{L.msiProducts(products.length)}</p>
              {pageCount > 1 && (
                <nav aria-label={L.msiTitle} style={css.toolbar}>
                  <button type="button" style={{ ...css.btnGhost, opacity: page === 0 ? 0.5 : 1 }} aria-disabled={page === 0}
                    onClick={() => setPage(p => Math.max(0, p - 1))}>{L.vectorsPreviousPage}</button>
                  <span role="status" style={css.muted}>{L.vectorsPage(page + 1, pageCount)}</span>
                  <button type="button" style={{ ...css.btnGhost, opacity: page + 1 >= pageCount ? 0.5 : 1 }} aria-disabled={page + 1 >= pageCount}
                    onClick={() => setPage(p => Math.min(pageCount - 1, p + 1))}>{L.vectorsNextPage}</button>
                </nav>
              )}
              <div role="list" aria-label={L.msiTitle}
                style={{ border: "1px solid var(--border)", borderRadius: 8, maxHeight: 260, overflow: "auto" }}>
                {products.slice(page * MSI_PRODUCTS_PER_PAGE, (page + 1) * MSI_PRODUCTS_PER_PAGE).map((d) => (
                  <div
                    role="listitem"
                    key={d.product_code}
                    style={{ display: "flex", gap: 8, padding: "6px 8px", borderBottom: "1px solid var(--border)", fontSize: 12, alignItems: "center", flexWrap: "wrap" }}
                  >
                    <strong style={{ flex: "1 1 180px" }}>{d.hidden ? (report.rules_unavailable ? L.hiddenName : L.backendAppIgnored) : d.display_name || L.msiUnnamed}</strong>
                    <span style={css.muted}>{classLabel(d.class)}</span>
                    <details className="remova-tool-row-detail">
                      <summary>{L.brokenInstallsGuid}</summary>
                      <span>{d.product_code}</span>
                    </details>
                  </div>
                ))}
              </div>
            </>
          )}
          {products.length > 0 && <p className="remova-tool-note" style={{ marginTop: 10 }}>{L.msiNote}</p>}
        </>
      )}
    </section>
  );
}
