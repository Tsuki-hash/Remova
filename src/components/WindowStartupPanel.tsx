import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useAssociationScan } from "../hooks/useAssociationScan";
import { t } from "../i18n";
import { api } from "../lib/api";
import { requestConfirm } from "../lib/confirm";
import type { StartupEntry, StartupOutcome, WindowStartup, WindowTarget } from "../types";

export function WindowStartupPanel({ sessionId, target, onBack, onManage, onLost, onBusy }: {
  sessionId: string; target: WindowTarget;
  onBack: () => void; onManage: () => void; onLost: (e: unknown) => void; onBusy: (busy: boolean) => void;
}) {
  const L = t();
  const heading = useRef<HTMLHeadingElement>(null);
  const [view, setView] = useState<WindowStartup>();
  const [revision, setRevision] = useState(0);
  const [message, setMessage] = useState("");
  const [stale, setStale] = useState(false);
  const [writing, setWriting] = useState(false);
  const [loading, setLoading] = useState(true);
  const { runReadOnly } = useAssociationScan();
  const guard = useRef(false);
  const mounted = useRef(false);
  const lost = useRef(onLost);
  useLayoutEffect(() => { lost.current = onLost; }, [onLost]);
  useLayoutEffect(() => {
    mounted.current = true;
    heading.current?.focus();
    return () => { mounted.current = false; };
  }, []);
  useEffect(() => {
    let active = true;
    void runReadOnly(id => api.windowStartupEntries(sessionId, target.candidate_id, id), r => r.entries.length)
      .then(data => {
        if (active) { setView(data); setStale(false); setLoading(false); guard.current = false; }
      }, e => { if (active) lost.current(e); });
    return () => { active = false; };
  }, [revision, runReadOnly, sessionId, target.candidate_id]);
  const refresh = (notice = "") => {
    setLoading(true);
    setMessage(notice);
    setRevision(n => n + 1);
  };
  const reasons = (labels: ReturnType<typeof t>) => ({ denied: labels.wsDenied, missing: labels.wsMissing, invalid: labels.wsInvalid });
  const toggle = async (item: StartupEntry) => {
    if (!item.id || item.enabled === null || guard.current || stale || loading) return;
    guard.current = true;
    const next = !item.enabled;
    const label = next ? L.manageEnable : L.wsDisabled;
    const approved = await requestConfirm({
      title: label + " · " + item.label, confirmLabel: label,
      message: [L.wsSource, target.image_path, L.wsConfirm].join("\n\n"),
    });
    if (!approved || !mounted.current) { guard.current = false; return; }
    setWriting(true);
    onBusy(true);
    let result: StartupOutcome;
    try {
      result = await api.setWindowStartupEnabled(sessionId, target.candidate_id, item.id, next);
    } catch (e) {
      if (String(e).startsWith("window:")) {
        if (mounted.current) lost.current(e);
        return;
      }
      result = "unconfirmed";
    } finally {
      if (mounted.current) { setWriting(false); onBusy(false); }
    }
    if (!mounted.current) return;
    setStale(true);
    const labels = t();
    if (result === "verified") {
      refresh(item.label + " · " + (next ? labels.wsEnableDone : labels.wsDisableDone));
      return;
    }
    const notices = { ...reasons(labels), changed: labels.wsChanged, unchanged: labels.wsNoChange, unconfirmed: labels.wsUnconfirmed };
    setMessage(notices[result] || labels.wsUnconfirmed);
  };
  const incomplete = view && (view.limited || view.missing + view.denied + view.invalid > 0);
  return <>
    <button disabled={writing} onClick={onBack}>← {L.wsBack}</button>
    <h1 className="window-startup-title" ref={heading} tabIndex={-1}>{L.wsReview}</h1>
    <p>{L.wsInfo}</p>
    <div className="window-trace">
      <div><span>{L.winImage}</span><code dir="auto">{target.image_path}</code></div>
      <div><span>{L.wsPosition}</span><strong>{L.wsSource}</strong></div>
    </div>
    <div role="status" aria-live="polite">{writing ? L.wsPending : loading ? L.wsInspect : message}</div>
    {view && !loading && <>
      {incomplete && <p className="inspect-note">{L.wsPartial} {[
        view.denied && L.wsDenied + " " + view.denied, view.missing && L.wsMissing + " " + view.missing,
        view.invalid && L.wsInvalid + " " + view.invalid, view.limited && L.wsLimit,
      ].filter(Boolean).join(" · ")}</p>}
      {!incomplete && !view.entries.length && <p>{L.wsEmpty}</p>}
      {view.entries.map((item,i) =>
        <div className="install-record" key={item.id ?? i}>
          <div><strong dir="auto">{item.label}</strong>
            <span>{(stale || writing) && L.wsPrevious + " · "}{item.enabled === null
              ? item.reason ? reasons(L)[item.reason] : L.unknownField
              : item.enabled ? L.manageStatusEnabled : L.manageStatusDisabled}</span>
          </div>
          <code dir="auto">{target.image_path}</code>
          {item.id && !stale && item.enabled !== null && <button disabled={writing}
            aria-label={(item.enabled ? L.wsDisabled : L.manageEnable) + " · " + item.label}
            onClick={() => void toggle(item)}>{item.enabled ? L.wsDisabled : L.manageEnable}</button>}
        </div>)}
      <p>{view.legacy > 0 && L.wsLegacy + " " + view.legacy + " · "}{L.wsOther}</p>
    </>}
    <div className="inspect-actions">
      <button disabled={writing || loading} onClick={() => refresh()}>{L.refreshEvidence}</button>
      {!stale && <button disabled={writing} onClick={onManage}>{L.wsManaged}</button>}
    </div>
  </>;
}
