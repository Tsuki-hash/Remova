import { useLayoutEffect, useSyncExternalStore, type RefObject } from "react";
import { moveReloadFocus } from "./ToolPage";
import { t, type Strings } from "../i18n";
import { cssStyles as css } from "../styles";

type Outcome = {
  subject: string;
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
  // Each target owns at most its most recent read-only receipt. A later write
  // supersedes callbacks from older operations, never another target's unread result.
  const receipts = new Map<string | undefined, { content: Content; id: number; presented: boolean }>();
  const listeners = new Set<() => void>();
  const subscribe = (listener: () => void) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
      // Unrelated subscribers can leave without ever seeing this operation.
      if (!listeners.size) {
        for (const [scope, receipt] of receipts) {
          if (receipt.presented) receipts.delete(scope);
        }
      }
    };
  };
  let generation = 0;
  let dismissed = 0;
  const show = (result: Content | null, scope?: string) => {
    if (result === null) {
      const receipt = receipts.get(scope);
      if (receipt?.id === generation) dismissed = generation;
      receipts.delete(scope);
    } else {
      receipts.set(scope, { content: result, presented: false, id: generation });
    }
    listeners.forEach(listener => listener());
  };
  // The result and any later recheck belong to one confirmed operation.
  // A newer operation or explicit dismissal supersedes both.
  const begin = (scope?: string) => {
    const id = ++generation;
    return (result: Content, terminal = false) => {
      if (id !== generation || (!terminal && id === dismissed)) return false;
      show(result, scope);
      return true;
    };
  };
  const markPresented = (content: Content, scope?: string) => {
    const receipt = receipts.get(scope);
    if (receipt?.content === content) receipt.presented = true;
  };
  const read = (scope?: string) => receipts.get(scope)?.content ?? null;
  return { subscribe, show, begin, read, markPresented };
}

export function useActionReceipt<T>(source: {
  subscribe: (listener: () => void) => () => void;
  read: (scope?: string) => ((labels: Strings) => T) | null;
  markPresented: (content: (labels: Strings) => T, scope?: string) => void;
}, scope?: string) {
  const content = useSyncExternalStore(source.subscribe, () => source.read(scope));
  useLayoutEffect(() => {
    if (content) source.markPresented(content, scope);
  }, [source, content, scope]);
  return content;
}

export function ActionResult({ source, scope, returnTo }: {
  source: ReturnType<typeof actionResults<Outcome>>;
  scope?: string;
  returnTo: RefObject<HTMLElement | null>;
}) {
  const content = useActionReceipt(source, scope);
  if (!content) return null;
  const L = t();
  const outcome = content(L);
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
        <button type="button" style={css.btnGhost} onClick={event => {
          moveReloadFocus(event, returnTo.current);
          source.show(null, scope);
        }}>{L.actionDismiss}</button>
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
