import { useEffect, useState } from "react";
import { useAssociationScan } from "../hooks/useAssociationScan";
import { t } from "../i18n";
import { sourceLabel } from "../lib/format";
import { api } from "../lib/api";
import type { InstallComparisonView } from "../types";
import "./InstallComparison.css";

export function scopeLabel(source: string) {
  const L = t();
  if (source === "HKCU") return L.scopeUser;
  if (source === "HKLM32" || source === "HKLM64") return L.scopeMachine;
  return source || L.unknownField;
}

function PathDifference({ path, paths }: { path: string; paths: string[][] }) {
  const segments = path.split(/([\\/])/);
  return <code dir="auto">{segments.map((s, i) =>
    i % 2 === 0 && paths.some(p => p[i]?.toLowerCase() !== s.toLowerCase())
      ? <mark key={i}>{s}</mark> : s)}</code>;
}

export function InstallComparison({ view }: { view: InstallComparisonView }) {
  const L = t();
  const labels = { matches: L.installMatch, other: L.installOther, conflict: L.installConflict, selected: L.installSelected };
  const paths = view.installs.map(a => a.location.split(/([\\/])/));
  return <div className="install-compare">
    {view.installs.map((a, index) =>
      <div className="install-record" key={index} data-relation={a.relation}>
        <div><strong dir="auto">{a.name} {a.version || L.unknownField}</strong>
          <span>{labels[a.relation]}</span></div>
        <small>{scopeLabel(a.source)} · {a.publisher || L.unknownField}</small>
        <PathDifference path={a.location || L.unknownField} paths={paths} />
        <small>{sourceLabel(a.source, L)} · {a.registration || L.unknownField}</small>
      </div>)}
    {view.hidden_conflict && <p>{L.installHidden}</p>}
    {view.unresolved && <p>{L.installLimited} {view.coverage.failed_roots.join(" · ")}</p>}
  </div>;
}

export function DetailComparison({ rowKey }: { rowKey: string }) {
  const L = t();
  const { runReadOnly } = useAssociationScan();
  const [view, setView] = useState<InstallComparisonView | null>();
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    let live = true;
    // A quick arrow-key pass across the list must not launch a scan per row.
    const timer = setTimeout(() => {
      void runReadOnly(id => api.compareInstallations(rowKey, id), r => r.installs.length)
        .then(r => { if (live) setView(r); }, () => { if (live) setView(null); });
    }, 250);
    return () => { live = false; clearTimeout(timer); };
  }, [rowKey, retry, runReadOnly]);
  if (!view) return <div className="install-progress" role="status">{view === null
    ? <><span>{L.installLimited}</span> <button type="button" className="inspect-tool" onClick={() => {
      setView(undefined); setRetry(n => n + 1);
    }}>{L.retry}</button></> : L.installReading}</div>;
  return <details className="install-expand" open={view.installs.length > 1 || view.hidden_conflict}>
    <summary>{L.installComparison} · {view.installs.length} {view.unresolved && L.installCheck}</summary>
    <InstallComparison view={view} />
  </details>;
}
