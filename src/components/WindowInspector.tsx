import { AppStack } from "./AppStack";
import { ToolGlyph } from "./ToolIcons";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useWindowInspector } from "../hooks/useWindowInspector";
import { t } from "../i18n";
import { api } from "../lib/api";
import { dialogLayer, useDialogFocus } from "../lib/useDialogFocus";
import type { FolderReferences, InstalledApp, WindowChoice, WindowTarget } from "../types";
import { InstallComparison, scopeLabel } from "./InstallComparison";
import "./Inspection.css";
import { WindowFeedback } from "./WindowFeedback";
import { WindowStartupPanel } from "./WindowStartupPanel";
import "./WindowInspector.css";

function describe(target: WindowTarget) {
  const L = t();
  switch (target.state) {
    case "matched": {
      const app = target.installs[0]!;
      return [app.name, L.winMatched, L.winMatches(scopeLabel(app.source), app.version || L.unknownField)];
    }
    case "ambiguous": return [L.winAmbiguous, L.installCheck.replace(/^· /, ""), L.winMany];
    case "host_only": return [L.winHost, L.winUnknown, L.winHostNote];
    case "unregistered": return [L.winNone, L.winUnknown, L.winNoneNote];
    default: return [L.winUnknown, "", L.installLimited];
  }
}

function failure(error: string) {
  const L = t();
  switch (error) {
    case "window:denied": return L.winDenied;
    case "window:changed": return L.winChange;
    case "window:gone": return L.winGone;
    case "window:expired": return L.winExpired;
    case "window:picker": return L.winPickFailed;
    default: return L.winError;
  }
}

function References({ value }: { value: FolderReferences | null }) {
  const L = t();
  if (!value) return <p role="status">{L.folderInspectFailed}</p>;
  return <section aria-label={L.folderInspectTitle}>
    {value.references.map((row,i) => <div className="inspect-record" key={i}>
      <strong>{row.name}</strong><span>{row.source === "service" ? L.folderInspectService : L.folderInspectShortcut}</span>
      <code dir="auto">{row.target}</code>
    </div>)}
    <p role="status">{value.incomplete.length || value.omitted ? L.winRefIncomplete + " " +
      value.incomplete.map(s => s === "service" ? L.folderInspectService : L.folderInspectShortcut).join(" · ")
      : !value.references.length && L.folderInspectEmpty}</p>
  </section>;
}

function useIcons(session: string, rows: WindowChoice[], gone: ReadonlySet<string>, reconciling: boolean) {
  const [icons, setIcons] = useState<Record<string,string>>({});
  const pool = useRef({ pending: new Set<string>(), queue: [] as string[], active: 0, expired: false });
  useEffect(() => {
    setIcons({});
    return () => { pool.current = { pending: new Set(), queue: [], active: 0, expired: false }; };
  }, [session]);
  useEffect(() => {
    const cache = pool.current;
    // Reconciliation temporarily withdraws every row until the native list
    // arrives. Only a committed list can evict an icon from this session.
    if (cache.expired || reconciling) return;
    const ids = new Set(rows.filter(r => !r.denied && !gone.has(r.id)).map(r => r.id));
    // The session owns both in-flight requests and completed (even empty)
    // icons. Picking a window only adds work for previously unseen IDs.
    for (const id of cache.pending) if (!ids.has(id)) cache.pending.delete(id);
    setIcons(old => Object.fromEntries(Object.entries(old).filter(([id]) => ids.has(id))));
    cache.queue = [...ids].filter(id => !cache.pending.has(id));
    async function worker() {
      cache.active++;
      try {
        while (pool.current === cache && cache.queue.length) {
          const id = cache.queue.shift()!;
          cache.pending.add(id);
          try {
            const data = await api.windowIcon(session, id);
            if (pool.current === cache && cache.pending.has(id) && data)
              setIcons(old => ({ ...old, [id]: data }));
          } catch (error) {
            const code = error instanceof Error ? error.message : String(error);
            if (code === "window:expired") {
              cache.expired = true;
              cache.queue = [];
              return;
            }
            if (!["window:gone", "window:changed", "window:denied"].includes(code)) cache.pending.delete(id);
          }
        }
      } finally { cache.active--; }
    }
    const timer = setTimeout(() => {
      while (cache.active < 2 && cache.queue.length) void worker();
    }, 60);
    return () => clearTimeout(timer);
  }, [rows,session,gone,reconciling]);
  return icons;
}

export function WindowInspector({ apps, onBack, onSelect, onManage, backLabel }: {
  backLabel?: string;
  apps: InstalledApp[]; onManage: () => void; onBack: () => void; onSelect: (app: InstalledApp, review: boolean, current?: () => boolean) => void | Promise<unknown>;
}) {
  const L = t();
  const flow = useWindowInspector(apps);
  const { reset, sessionId, phase, listing, choice, error, target, slow, references } = flow;
  const rows = listing.items;
  const [index, setIndex] = useState(0);
  const [startup, setStartup] = useState(false);
  const [writing, setWriting] = useState(false);
  const dialog = useRef<HTMLDivElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const listHeading = useRef<HTMLHeadingElement>(null);
  const buttons = useRef<(HTMLButtonElement | null)[]>([]);
  const capture = useRef<{ element: HTMLButtonElement; id: number } | null>(null);
  const [gone, setGone] = useState<Set<string>>(() => new Set());
  const icons = useIcons(sessionId,rows,gone,phase==="list");
  const [reviewing, setReviewing] = useState(false);
  const handoff = useRef(0);
  const withdraw = () => { handoff.current++; setReviewing(false); };
  const reviewButton = useRef<HTMLButtonElement>(null);
  const focusRow = (n: number, step = 1) => {
    for (let i = n; i >= 0 && i < rows.length; i += step) {
      const button = buttons.current[i];
      if (button && !button.disabled) { button.focus(); return; }
    }
    if (!buttons.current.some(button => button && !button.disabled)) listHeading.current?.focus();
  };
  const review = async () => {
    const ticket = ++handoff.current;
    const current = () => handoff.current === ticket && !!dialog.current?.isConnected;
    await flow.recheck(async app => {
      setReviewing(true);
      try { await onSelect(app, true, current); }
      finally { if (current()) setReviewing(false); }
      // A cancelled handoff leaves this inspector mounted. Verify the old
      // window before offering its actions again.
      if (current()) {
        await flow.recheck(() => {});
        requestAnimationFrame(() => { if (current()) reviewButton.current?.focus(); });
      }
    });
  };
  const release = () => {
    const held = capture.current;
    capture.current = null;
    if (held?.element.hasPointerCapture?.(held.id)) held.element.releasePointerCapture(held.id);
  };
  const leave = () => { if (writing || reviewing) return; release(); flow.retire(); onBack(); };
  const back = () => {
    withdraw(); setStartup(false); release(); flow.reset();
    const ticket = handoff.current;
    requestAnimationFrame(() => {
      if (dialog.current && handoff.current === ticket) focusRow(index);
    });
  };
  const picking = phase === "pick";
  const viewing = !!choice && error !== "window:gone";
  useDialogFocus(true, dialog, dialogLayer.popup, () => {
    if (writing) return;
    if (startup) { setStartup(false); return; }
    if (choice || picking || error) back(); else leave();
  });
  useLayoutEffect(() => {
    if (choice && !startup) heading.current?.focus();
  }, [choice, startup]);
  useLayoutEffect(() => { setGone(new Set()); }, [sessionId]);
  useLayoutEffect(() => {
    if (error !== "window:gone" || !choice) return;
    setGone(previous => new Set(previous).add(choice.id));
    const i = rows.findIndex(item => item.id === choice.id);
    const next = buttons.current.slice(i + 1).find(b => b && !b.disabled)
      ?? buttons.current.slice(0, i).reverse().find(b => b && !b.disabled);
    (next ?? listHeading.current)?.focus();
  }, [choice, error, rows]);
  useEffect(() => {
    if (!picking) { release(); return; }
    const cancel = () => reset();
    window.addEventListener("blur", cancel);
    return () => { window.removeEventListener("blur", cancel); release(); };
  }, [picking, reset]);
  const [name, badge, detail] = target ? describe(target) : [];
  const busy = !!phase || reviewing;
  const status = picking ? L.winDrag : slow ? L.winSlow :
    phase === "opening" || phase === "list" ? L.winReading : L.winVerify;

  return createPortal(<div className="inspection-layer" style={{ zIndex: dialogLayer.popup }}>
    <div className="inspection window-inspector" ref={dialog} role="dialog" aria-modal="true"
      aria-label={L.windowIdentify} data-viewing={viewing || undefined}>
      <header>
        <button type="button" disabled={writing || reviewing} onClick={leave}>← {backLabel ?? L.winBack}</button>
        <strong><ToolGlyph name="target" size={21} />{L.windowIdentify}</strong>
        <button type="button" disabled={writing || reviewing || picking} onClick={() => { withdraw(); setStartup(false); setIndex(0); flow.refresh(); }}>↻ {L.refreshEvidence}</button>
      </header>
      <div className="inspection-grid">
        <aside>
          <div className="home-overview page-summary window-prompt">
            {!viewing && <>
              <AppStack variant="window" />
              <h1>{L.winIntro}</h1>
              <p>{L.winIntroHint}</p>
            </>}
          <button type="button" className="window-pick" disabled={writing || reviewing || !sessionId || phase === "list" || picking}
            onPointerDown={e => {
              if (e.button !== 0 || !e.isPrimary || e.pointerType !== "mouse") return;
              e.preventDefault();
              e.currentTarget.focus();
              try { e.currentTarget.setPointerCapture(e.pointerId); }
              catch { flow.fail("window:picker"); return; }
              capture.current = { element: e.currentTarget, id: e.pointerId };
              withdraw(); setStartup(false); void flow.select();
            }}
            onPointerCancel={back}
            onClick={e => { if (e.detail === 0) focusRow(index); }}>
            <svg width="25" height="25" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.6">
              <circle cx="12" cy="12" r="7.5"/><circle cx="12" cy="12" r="1"/>
              <path d="M12 1v6m0 10v6M1 12h6m10 0h6"/>
            </svg>{picking ? L.winDrag : L.winPick}
          </button>
          </div>
          <h2 ref={listHeading} tabIndex={-1}>{L.winList} · {rows.length}</h2>
          {!viewing && <p className="window-keys">{L.winKeys}</p>}
          {!viewing && error && <div className="inspect-note" role="alert">{failure(error)}
            <button type="button" onClick={back}>{L.winRetry}</button>
          </div>}
          {!viewing && !error && busy && <div className="window-progress" role="status">{status}
            {phase !== "opening" && phase !== "list" && <button onClick={back}>{L.cancel}</button>}
          </div>}
          {rows.length === 0 && !busy && !error && <p>{L.winEmpty}</p>}
          <div className="window-options" role="group" aria-label={L.winList}>
            {rows.map((row,i) => <button type="button" key={row.id} ref={el => { buttons.current[i] = el; }}
              aria-pressed={choice?.id === row.id} tabIndex={index === i ? 0 : -1}
              disabled={writing || reviewing || gone.has(row.id) || error === "window:gone" && row.id === choice?.id}
              onFocus={() => setIndex(i)}
              onKeyDown={e => {
                const n = ({ArrowDown:i+1, ArrowUp:i-1, Home:0, End:rows.length-1} as Record<string,number>)[e.key];
                if (n !== undefined) { e.preventDefault(); focusRow(n, e.key === "ArrowUp" || e.key === "End" ? -1 : 1); }
              }}
              onClick={() => { withdraw(); setStartup(false); setIndex(i); void flow.select(row); }}>
              <span className="window-icon" aria-hidden="true">{icons[row.id] ? <img alt="" src={icons[row.id]} /> :
                <svg width="20" height="20" fill="none" viewBox="0 0 24 24" stroke="currentColor" strokeWidth="1.6">
                  <rect x="2" y="4" width="20" height="16" rx="3"/><path d="M2 9h20M6 7h1"/>
                </svg>}</span>
              <span><strong dir="auto">{row.label || L.unknownField}</strong>
                {(row.title || row.denied) && <small dir="auto">{row.title || L.winUnknown}</small>}</span>
            </button>)}
          </div>
          {listing.omitted > 0 && <p>{L.winOmitted(listing.omitted)}</p>}
          {!viewing && <details><summary>{L.windowPrivacyInfo}</summary><p>{L.winPrivacy}</p></details>}
        </aside>
        {viewing && <article>
          {startup && target ? <WindowStartupPanel sessionId={sessionId} target={target}
            onBack={() => setStartup(false)} onBusy={setWriting}
            onLost={e => { setStartup(false); flow.fail(e); }}
            onManage={() => { flow.retire(); onManage(); }} /> : <>
          {viewing && <button disabled={reviewing} className="window-list-back" onClick={back}>← {L.winChoose}</button>}
          <div className="window-heading">
            <div className="window-icon" aria-hidden="true">
              {choice && icons[choice.id] ? <img src={icons[choice.id]} alt="" /> : <ToolGlyph name={choice ? "apps" : "target"} size={23} />}
            </div>
            <h1 tabIndex={-1} ref={heading}>{error ? L.winUnknown : name || choice?.label || L.winIntro}</h1>
            {badge && <span data-match={target?.state === "matched"}>{target?.state === "matched" ? "✓ " : "ⓘ "}{badge}</span>}
          </div>
          {error ? <p role="alert" className="inspect-note">{failure(error)}</p> :
            <p className="window-lead" aria-live="polite">{detail || (!choice && L.winIntroHint)}</p>}
          {busy && <div className="window-progress" role="status">{status}
            {phase !== "opening" && phase !== "list" && <button onClick={back}>{L.cancel}</button>}
          </div>}
          {target && choice && <>
            <div className="window-trace">
              <div><span>{L.winWindow}</span><strong dir="auto">{choice.label}</strong></div>
              <div><span>{L.winImage}</span><code dir="auto">{target.image_path}</code></div>
            </div>
            {target.state === "host_only" ? /^(?:chrome|firefox|brave|msedge|opera|vivaldi)\.exe$/i.test(choice.label)
              && <p className="inspect-note">{L.winBrowser}</p> : <>
              {!!target.installs.length && <h2>{L.installComparison}</h2>}
              <InstallComparison view={target} />
            </>}
            {target.state === "matched" && <>
              <p>{L.winHelp}</p>
              <div className="inspect-actions window-next">
                <button className="main" disabled={busy} onClick={() => setStartup(true)}>{L.wsReview}</button>
                <button disabled={busy} onClick={() => void flow.recheck(a => onSelect(a,false))}>{L.folderInspectShowApp}</button>
                <button ref={reviewButton} disabled={busy} onClick={() => void review()}>{L.winReview}</button>
              </div>
            </>}
            {(target.state === "unregistered" || target.state === "ambiguous") && <>
              <button disabled={busy} onClick={() => void flow.checkReferences()}>{L.winCheckRef}</button>
              {references !== undefined && <References value={references} />}
            </>}
          </>}
          {target && <WindowFeedback key={target.candidate_id} state={target.state}/>}
          {error || target?.state !== "matched" && choice ? <div className="inspect-actions">
            <button className="main" onClick={back}>{L.winRetry}</button>
          </div> : null}
          </>}
          <p className="window-privacy">{L.winPrivacy}</p>
        </article>}
      </div>
    </div>
  </div>, document.body);
}
