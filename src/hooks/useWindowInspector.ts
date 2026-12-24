import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../lib/api";
import { appKey } from "../lib/appKey";
import { installIdentity } from "../lib/batchSelection";
import type { FolderReferences, InstalledApp, WindowChoice, WindowListing, WindowTarget } from "../types";
import { scanCancelled, useAssociationScan } from "./useAssociationScan";
import { useRequestSeq } from "./useRequestSeq";

type Phase = "opening" | "list" | "pick" | "inspect" | "check" | "references";
type Session = { opening: string; id: string | null };
const close = (s: Session) => { void api.closeWindowInspection(s.opening, s.id).catch(() => {}); };
const noRows: WindowListing = { items: [], omitted: 0 };

export function useWindowInspector(apps: InstalledApp[]) {
  const session = useRef<Session | null>(null);
  const [sessionId, setSession] = useState("");
  const [listing, setListing] = useState(noRows);
  const [choice, setChoice] = useState<WindowChoice>();
  const [target, setTarget] = useState<WindowTarget>();
  const [references, setReferences] = useState<FolderReferences | null>();
  const [phase, setPhase] = useState<Phase | null>("opening");
  const [error, setError] = useState("");
  const [slow, setSlow] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const { runReadOnly, cancel } = useAssociationScan();
  const { next, invalidate, isCurrent } = useRequestSeq();
  const original = useRef("");
  const currentApps = useRef(apps);
  useEffect(() => { currentApps.current = apps; }, [apps]);
  useEffect(() => {
    if (!phase || phase === "pick") return;
    const timer = setTimeout(() => setSlow(true), 1200);
    return () => clearTimeout(timer);
  }, [phase]);

  const clear = useCallback(() => {
    setTarget(undefined);
    setChoice(undefined);
    setReferences(undefined);
    setError("");
    setSlow(false);
    original.current = "";
  }, []);
  const pendingPick = useRef(false);
  const reconcile = useCallback(async (id:string) => {
    const seq=next();
    setPhase("list");
    setListing(old=>({...old,items:[]}));
    try {
      const current=await runReadOnly(scan=>api.listWindows(id,scan,true),r=>r.items.length);
      if (isCurrent(seq)) setListing(old=>({...old,items:current.items}));
    } catch {
      if (isCurrent(seq)) setError("window:expired");
    } finally { if (isCurrent(seq)) setPhase(null); }
  },[isCurrent,next,runReadOnly]);
  const reset = useCallback(() => {
    invalidate();
    void cancel().catch(() => {});
    clear();
    if (pendingPick.current && session.current?.id) {
      pendingPick.current=false;
      void reconcile(session.current.id);
    } else setPhase(null);
  }, [cancel, clear, invalidate,reconcile]);
  const retire = useCallback(() => {
    invalidate();
    if (session.current) close(session.current);
    session.current = null;
  }, [invalidate]);
  const fail = useCallback((err: unknown) => {
    setTarget(undefined);
    setReferences(undefined);
    setPhase(null);
    original.current = "";
    if (scanCancelled(err)) setChoice(undefined);
    else setError(err instanceof Error ? err.message : String(err));
  }, []);

  useEffect(() => {
    const seq = next();
    const s: Session = { opening: crypto.randomUUID(), id: null };
    session.current = s;
    void (async () => {
      try {
        const id = await api.beginWindowInspection(s.opening);
        s.id = id;
        if (!isCurrent(seq)) { close(s); return; }
        setSession(id);
        setPhase("list");
        const rows = await runReadOnly(scan => api.listWindows(id, scan), r => r.items.length);
        if (isCurrent(seq)) { setListing(rows); setPhase(null); }
      } catch (e) { if (isCurrent(seq)) fail(e); }
    })();
    return retire;
  }, [attempt, fail, isCurrent, next, retire, runReadOnly]);
  const refresh = () => {
    reset(); retire(); setSession(""); setListing(noRows); setPhase("opening");
    setAttempt(n => n + 1);
  };

  async function resolve(row: WindowChoice, seq: number) {
    setChoice(row);
    setPhase("inspect");
    const view = await runReadOnly(scan => api.inspectWindow(sessionId, row.id, scan, false), r => r.installs.length);
    if (!isCurrent(seq) || view.candidate_id !== row.id) return;
    const app = currentApps.current.find(a => appKey(a) === view.app_key);
    original.current = app ? installIdentity(app) : "";
    setTarget(view);
    setPhase(null);
  }
  async function select(row?: WindowChoice) {
    if (!sessionId || pendingPick.current || phase==="list") return;
    const seq = next();
    clear();
    try {
      if (!row) {
        pendingPick.current=true;
        setPhase("pick");
        const picked = await runReadOnly(scan => api.pickWindow(sessionId, scan), () => 1);
        if (!isCurrent(seq)) return;
        pendingPick.current=false;
        setListing(l => ({...l, items: [picked, ...l.items.slice(0,256)]}));
        await resolve(picked, seq);
      } else await resolve(row, seq);
    } catch (e) {
      if (!isCurrent(seq)) return;
      fail(e);
      if (pendingPick.current) {
        pendingPick.current=false;
        void reconcile(sessionId);
      }
    }
  }
  async function recheck(onValid: (app: InstalledApp) => void | Promise<unknown>) {
    if (phase || target?.state !== "matched" || !choice) return;
    const seq = next();
    setPhase("check"); setSlow(false);
    try {
      const fresh = await runReadOnly(scan => api.inspectWindow(sessionId, choice.id, scan, true), r => r.installs.length);
      if (!isCurrent(seq)) return;
      const app = currentApps.current.find(a => appKey(a) === fresh.app_key);
      if (fresh.state !== "matched" || fresh.app_key !== target.app_key || fresh.candidate_id !== choice.id ||
        !app || installIdentity(app) !== original.current) throw new Error("window:changed");
      setPhase(null);
      await onValid(app);
    } catch (e) { if (isCurrent(seq)) fail(e); }
  }
  async function checkReferences() {
    if (!choice || phase) return;
    const seq = next();
    setPhase("references"); setSlow(false); setReferences(undefined);
    try {
      const result = await runReadOnly(scan => api.windowReferences(sessionId,choice.id,scan), r => r.references.length);
      if (isCurrent(seq)) { setReferences(result); setPhase(null); }
    } catch (e) {
      if (isCurrent(seq)) {
        if (String(e).includes("folder:")) { setReferences(null); setPhase(null); }
        else fail(e);
      }
    }
  }
  return { sessionId, listing, choice, target, error, phase, slow, references,
    select, reset, refresh, retire, recheck, checkReferences, fail };
}
