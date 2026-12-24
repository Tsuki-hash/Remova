import { ignoredPath } from "../lib/ignoreApps";
import { reviewSessionFor } from "../lib/rescanRounds";
import { useCallback, useLayoutEffect, useRef } from "react";
import { findReportApp, scanMatchesApp } from "../lib/appKey";
import { api } from "../lib/api";
import type { InstalledApp, ScanResult, CleanupReport, FullCleanupReport } from "../types";
import type { Strings } from "../i18n";
import { toast } from "../lib/toast";
import { formatError } from "../lib/format";
import { runAiReportSummary } from "../lib/aiNarrative";

type ScanChrome = {
  clearAiSummary: () => void;
  clearRiskFilter: () => void;
};

type AiScanActions = {
  clearAiScanState: () => void;
};

/**
 * AI leftover explanations + post-cleanup report narrative.
 * Extracted from App.tsx (race guards kept intact).
 */
export function useAiScanNarrative({
  scan,
  selected,
  report,
  aiEnabled,
  aiConfigVersion = 0,
  apps,
  checkAiTarget,
  ignorePaths,
  aiBusy,
  aiReportBusy,
  langVer,
  L,
  setAiBusy,
  setAiNotes,
  setAiSummaryNote,
  setAiReportBusy,
  setAiReportNote,
  scanUi,
  aiActions,
}: {
  scan: ScanResult | null;
  selected: InstalledApp | null;
  report: CleanupReport | FullCleanupReport | null;
  aiEnabled: boolean;
  aiConfigVersion?: number;
  apps?: InstalledApp[];
  ignorePaths?: readonly string[];
  checkAiTarget?: (target:InstalledApp) => Promise<boolean>;
  aiBusy: boolean;
  aiReportBusy: boolean;
  /** Bumped on every UI language switch; generated prose is language-bound. */
  langVer: number;
  L: Strings;
  setAiBusy: (v: boolean) => void;
  setAiNotes: (v: Record<string, string>) => void;
  setAiSummaryNote: (v: string | null) => void;
  setAiReportBusy: (v: boolean) => void;
  setAiReportNote: (v: string | null) => void;
  scanUi: ScanChrome;
  aiActions: AiScanActions;
}) {
  const aiExplainSeqRef = useRef(0);
  const explaining = useRef(false);
  const runAiExplain = useCallback(async () => {
    if (!scan?.items.length || !aiEnabled || aiBusy || explaining.current) return;
    explaining.current = true;
    const seq = ++aiExplainSeqRef.current;
    setAiBusy(true);
    try {
      if (checkAiTarget && (!selected || !scanMatchesApp(scan, selected) || !await checkAiTarget(selected) || seq !== aiExplainSeqRef.current)) return;
      const items = scan.items.filter((it) => !it.user_data && !it.user_library && !ignoredPath(it.path,ignorePaths ?? [])).slice(0, 12).map((it) => ({
        path: it.path,
        kind: String(it.kind),
        confidence: String(it.confidence),
        risk: String(it.risk),
        reason: it.reason,
        evidence_labels: (it.evidence || []).map((e) => e.label).filter(Boolean),
      }));
      const out = await api.aiExplain(scan.app_name, selected?.publisher || "", items, selected ?? undefined, scan.scope_revision);
      if (selected && checkAiTarget && !await checkAiTarget(selected)) return;
      if (seq !== aiExplainSeqRef.current) return;
      const map: Record<string, string> = {};
      for (const o of out) {
        map[o.path] = o.summary;
      }
      setAiNotes(map);
      const brief = out
        .slice(0, 3)
        .map((o) => o.summary)
        .filter(Boolean)
        .join(" ");
      setAiSummaryNote(brief || null);
 // empty explain is not "AI disabled" — say so.
      if (!out.length) toast.info(L.aiEmptyResult);
    } catch (e) {
 // surface the mapped backend cause, not one generic string.
      if (seq === aiExplainSeqRef.current) toast.error(formatError(e));
    } finally {
      if (seq === aiExplainSeqRef.current) { explaining.current = false; setAiBusy(false); }
    }
  }, [scan, selected, ignorePaths, aiEnabled, aiBusy, checkAiTarget, L, setAiBusy, setAiNotes, setAiSummaryNote]);

  // Changing the language, model or scan retires outstanding requests. Only
  // a user action may generate an explanation for the next context.
  useLayoutEffect(() => {
    explaining.current = false;
    setAiBusy(false);
    setAiSummaryNote(null);
    scanUi.clearAiSummary();
    aiActions.clearAiScanState();
    const generation = aiExplainSeqRef;
    return () => { ++generation.current; explaining.current = false; };
  }, [scan, selected?.registry_key, aiEnabled, langVer, aiConfigVersion, checkAiTarget, setAiBusy, setAiSummaryNote, scanUi, aiActions]);
  useLayoutEffect(() => { scanUi.clearRiskFilter(); }, [scan, scanUi]);

  const aiReportSeqRef = useRef(0);
  const aiReportPendingRef = useRef<number | null>(null);
  const runAiReport = useCallback(
    async () => {
      if (!report || !("deleted" in report) || !aiEnabled || aiReportBusy || aiReportPendingRef.current !== null) return;
      const seq = ++aiReportSeqRef.current;
      aiReportPendingRef.current = seq;
      setAiReportBusy(true);
      try {
        const target = reviewSessionFor(report)?.target ?? findReportApp(report, [], selected) ?? findReportApp(report, apps ?? [], null);
        if (checkAiTarget && (!target || !await checkAiTarget(target) || seq !== aiReportSeqRef.current)) return;
        const note = await runAiReportSummary(report, target);
        if (target && checkAiTarget && !await checkAiTarget(target)) return;
 // Only the newest report summary may write aiReportNote.
        if (seq !== aiReportSeqRef.current) return;
        setAiReportNote(note);
      } catch {
 // rule narrative still shown
      } finally {
        if (seq === aiReportSeqRef.current) {
          aiReportPendingRef.current = null;
          setAiReportBusy(false);
        }
      }
    },
    [report, apps, selected, checkAiTarget, aiEnabled, aiReportBusy, setAiReportBusy, setAiReportNote],
  );

  useLayoutEffect(() => {
 // Report identity, language and enablement own this lifecycle independently of scans.
    aiReportSeqRef.current += 1;
    aiReportPendingRef.current = null;
    setAiReportBusy(false);
    setAiReportNote(null);
    return () => {
      aiReportSeqRef.current += 1;
      aiReportPendingRef.current = null;
    };
  }, [report, aiEnabled, langVer, aiConfigVersion, checkAiTarget, setAiReportBusy, setAiReportNote]);

  return { runAiExplain, runAiReport };
}
