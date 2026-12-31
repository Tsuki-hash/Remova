import { useState } from "react";
import { t } from "../i18n";
import { appKey } from "../lib/appKey";
import { selectedApps } from "../lib/batchSelection";
import { cssStyles as css } from "../styles";
import type { InstalledApp } from "../types";

export function BatchActionBar({ apps, filtered, multi, batching, blocked, onCancelOrClear, onRemove, onStart, returnFocus }: {
  apps: InstalledApp[];
  filtered: InstalledApp[];
  multi: Set<string>;
  batching: boolean;
  blocked: boolean;
  onCancelOrClear: () => void;
  onRemove: (key: string) => void;
  onStart: (includeOutside: boolean) => void;
  returnFocus?: () => void;
}) {
  const L = t();
  const { all, current, included, outside } = selectedApps(apps, filtered, multi);
  // Explicit consent to include hidden selections lasts for this exact result only.
  const [scope, setScope] = useState<{ filtered: InstalledApp[]; multi: Set<string> }>();
  const includeOutside = outside > 0 && scope?.filtered === filtered && scope.multi === multi;
  const count = includeOutside ? all.length : current.length;
  const names = new Set<string>();
  const duplicates = new Set<string>();
  for (const app of all) {
    if (names.has(app.name)) duplicates.add(app.name);
    names.add(app.name);
  }
  const busy = batching || blocked;
  return <section className="software-batch" style={{ padding: "10px 14px",
    maxHeight: "44%", overflow: "auto", flexShrink: 0 }} aria-label={L.batchUninstall}>
    <details>
      <summary style={{cursor: "pointer", fontWeight: 600}}>{L.batchSelected(all.length, outside)}</summary>
      {all.map((app,index) => <div key={appKey(app)} style={{ display:"flex", gap:8, alignItems:"center", marginTop:6 }}>
        <span style={{ flex:1, overflowWrap:"anywhere" }}>
          <b>{app.name}</b> · {app.version} · {app.source} · {app.install_location || app.registry_key}
          {!included.has(appKey(app)) && <strong> · {L.batchOutside}</strong>}
        </span>
        <button style={css.btnGhost} disabled={busy} aria-label={[L.batchRemove, app.name, app.version,
            ...(duplicates.has(app.name) ? [app.source, app.install_location, app.registry_key.split("\\").at(-1)] : [])].filter(Boolean).join(" ")}
          onClick={event => {
            const button = event.currentTarget;
            if (document.activeElement === button) {
              const peers = button.closest("details")?.querySelectorAll<HTMLButtonElement>("button");
              const next = peers?.[index+1] ?? peers?.[index-1];
              if (next) next.focus();
              else returnFocus?.();
            }
            onRemove(appKey(app));
          }}>{L.batchRemove}</button>
      </div>)}
    </details>
    <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap:"wrap", marginTop:6 }}>
      {outside > 0 && <select aria-label={L.batchScope} value={includeOutside ? "all" : "current"}
        style={{ ...css.btnGhost, maxWidth:"100%" }} disabled={busy}
        onChange={e => setScope(e.target.value === "all" ? { filtered, multi } : undefined)}>
        <option value="current">{L.batchCurrentOnly} ({current.length})</option>
        <option value="all">{L.batchAllSelected} ({all.length})</option>
      </select>}
      <span style={{ color: "var(--muted)", fontSize: 12 }} title={L.dangerScopeHint}>
        {count ? L.dangerScope(count) : L.batchEmptyScope}
      </span>
      <button style={css.btnGhost} onClick={event => {
        if (!batching && document.activeElement === event.currentTarget) returnFocus?.();
        onCancelOrClear();
      }} disabled={!batching && blocked}>
        {batching ? L.batchCancel : L.batchDismiss}
      </button>
      <button data-batch-start="" style={{ ...css.btn, marginLeft: "auto", background: "var(--danger-text)", color: "var(--surface)" }}
          disabled={busy || !count} title={L.dangerScopeHint}
          onClick={() => { setScope(undefined); onStart(includeOutside); }}>
        {L.batchUninstall + " (" + count + ")"}
      </button>
    </div>
  </section>;
}
