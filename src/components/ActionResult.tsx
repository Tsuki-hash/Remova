import { useSyncExternalStore } from "react";
import { t, type Strings } from "../i18n";
import { cssStyles as css } from "../styles";

type Outcome = {
  subject: string;
  scope?: string;
  message?: string;
  error?: boolean;
  restart?: boolean;
  detail?: string;
  report?: { removed: string[]; failed: string[]; backup_dir: string };
};

// Writes can finish in the panel that initiated them or in a newly opened
// panel. Keep results separate from inventory reads and out of persistence.
export function actionResults<T = Outcome>() {
  type Content = (labels: Strings) => T;
  let current: Content | null = null;
  const listeners = new Set<() => void>();
  const subscribe = (listener: () => void) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
      if (!listeners.size) current = null;
    };
  };
  let generation = 0;
  let visible = 0;
  let dismissed = 0;
  const show = (result: Content | null) => {
    if (result === null) dismissed = visible;
    else visible = generation;
    current = result;
    listeners.forEach(listener => listener());
  };
  // The result and any later recheck belong to one confirmed operation.
  // A newer operation or explicit dismissal supersedes both.
  const begin = () => {
    const id = ++generation;
    return (result: Content, terminal = false) => {
      if (id !== generation || (!terminal && id === dismissed)) return false;
      show(result);
      return true;
    };
  };
  return { subscribe, show, begin, read: () => current };
}

export function ActionResult({ source, scope }: { source: ReturnType<typeof actionResults<Outcome>>; scope?: string }) {
  const content = useSyncExternalStore(source.subscribe, source.read);
  if (!content) return null;
  const L = t();
  const outcome = content(L);
  if (scope !== outcome.scope) return null;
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
      {error && !outcome.restart && <div style={css.muted}>{L.actionRecheck}</div>}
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
