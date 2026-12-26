import { useSyncExternalStore } from "react";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";

type Outcome = {
  subject: string;
  message?: string;
  error?: boolean;
  detail?: string;
  report?: { removed: string[]; failed: string[]; backup_dir: string };
};

// Writes can finish in the panel that initiated them or in a newly opened
// panel. Keep results separate from inventory reads and out of persistence.
export function actionResults() {
  let current: Outcome | null = null;
  const listeners = new Set<() => void>();
  const subscribe = (listener: () => void) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
      if (!listeners.size) current = null;
    };
  };
  const show = (result: Outcome | null) => {
    current = result;
    listeners.forEach(listener => listener());
  };
  return { subscribe, show, read: () => current };
}

export function ActionResult({ source }: { source: ReturnType<typeof actionResults> }) {
  const outcome = useSyncExternalStore(source.subscribe, source.read);
  if (!outcome) return null;
  const L = t();
  const { subject, message, detail, report } = outcome;
  const error = outcome.error || !!report?.failed.length;
  return (
    <div role={error ? "alert" : "status"} aria-label={L.actionResult}
      style={{ padding:"10px 12px", marginBottom:12, border:"1px solid var(--border)", borderRadius:10,
        overflowWrap:"anywhere", background:"var(--surface-2)" }}>
      <div style={{display:"flex", alignItems:"baseline", gap:8}}>
        <strong style={{flex:1, color:error ? "var(--danger-text)" : undefined}}>
          {subject} · {report ? L.actionTotals(report.removed.length, report.failed.length) : message}
        </strong>
        <button type="button" style={css.btnGhost} onClick={() => source.show(null)}>{L.actionDismiss}</button>
      </div>
      {error && <div style={css.muted}>{L.actionRecheck}</div>}
      {(report || detail) && <details>
        <summary style={{cursor:"pointer"}}>{report?.backup_dir ? L.actionBackup : L.actionDetails}</summary>
        <div style={{maxHeight:160, overflow:"auto", whiteSpace:"pre-wrap"}}>
          {report?.backup_dir && <div>{report.backup_dir}</div>}
          {report?.failed.map((row, index) => <div key={index}>{L.actionFailure} · {row}</div>)}
          {report?.removed.map((row, index) => <div key={index}>{L.actionRemoved} · {row}</div>)}
          {detail && <div>{detail}</div>}
        </div>
      </details>}
    </div>
  );
}
