import { ignoredPath } from "../lib/ignoreApps";
import { reviewSessionFor } from "../lib/rescanRounds";
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import { projectionOf, reviewSource } from "../lib/reportVisibility";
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
  aiRecipient,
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
  aiRecipient: import("../lib/modelTarget").NarrativeTarget | null;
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
  const explainable = useMemo(() => (scan?.items ?? []).filter(item =>
    !item.user_data && !item.user_library && !ignoredPath(item.path, ignorePaths ?? []),
  ).slice(0, 12), [scan, ignorePaths]);
  const aiExplainSeqRef = useRef(0);
  const explaining = useRef(false);
  const runAiExplain = useCallback(async () => {
    if (!scan || !selected || !aiEnabled || !aiRecipient || aiBusy || explaining.current || !explainable.length) return;
    explaining.current = true;
    const seq = ++aiExplainSeqRef.current;
    setAiBusy(true);
    try {
      if (!scanMatchesApp(scan, selected) || (checkAiTarget && !await checkAiTarget(selected)) || seq !== aiExplainSeqRef.current) return;
      const items = explainable.map((it) => ({
        path: it.path,
        kind: String(it.kind),
        confidence: String(it.confidence),
        risk: String(it.risk),
        reason: it.reason,
        evidence_labels: (it.evidence || []).map((e) => e.label).filter(Boolean),
      }));
      const out = await api.aiExplain(scan.app_name, selected.publisher || "", items, selected, aiRecipient, scan.scope_revision);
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
  }, [scan, selected, explainable, aiRecipient, aiEnabled, aiBusy, checkAiTarget, L, setAiBusy, setAiNotes, setAiSummaryNote]);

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
  }, [scan, selected?.registry_key, aiRecipient, ignorePaths, aiEnabled, langVer, aiConfigVersion, checkAiTarget, setAiBusy, setAiSummaryNote, scanUi, aiActions]);
  useLayoutEffect(() => { scanUi.clearRiskFilter(); }, [scan, scanUi]);

  // Only the original review session or a full installation key can
  // identify a report target. A display name can match unrelated software.
  const reportTarget = report && "deleted" in report && !report.dry_run && !projectionOf(report)?.hidden
    ? reviewSessionFor(report)?.target ?? (report.app_key ? findReportApp(report, apps ?? [], selected) : undefined)
    : undefined;
  const aiReportAvailable = !!aiRecipient && !!reportTarget && !!report && "deleted" in report &&
    (reportTarget.source === "Monitor"
      ? !!reviewSource(report).report_id && !!reviewSessionFor(report)?.target
      : !!reportTarget.registry_key?.trim());
  const [aiReportError, setAiReportError] = useState<string | null>(null);
  const aiReportSeqRef = useRef(0);
  const aiReportPendingRef = useRef<number | null>(null);
  const runAiReport = useCallback(
    async () => {
      if (!report || !aiReportAvailable || !reportTarget || !aiRecipient || !aiEnabled ||
          aiReportBusy || aiReportPendingRef.current !== null) return;
      const seq = ++aiReportSeqRef.current;
      aiReportPendingRef.current = seq;
      setAiReportBusy(true);
      try {
        if (checkAiTarget && !await checkAiTarget(reportTarget)) {
          if (seq === aiReportSeqRef.current) setAiReportError(L.aiReportLocalOnly);
          return;
        }
        if (seq !== aiReportSeqRef.current) return;
        const note = await runAiReportSummary(report, reportTarget, aiRecipient);
        if (seq !== aiReportSeqRef.current) return;
        if (checkAiTarget && !await checkAiTarget(reportTarget)) {
          if (seq === aiReportSeqRef.current) setAiReportError(L.aiReportLocalOnly);
          return;
        }
        if (seq !== aiReportSeqRef.current) return;
        setAiReportNote(note || null);
        setAiReportError(note ? null : L.aiReportFailed);
      } catch (error) {
        if (seq === aiReportSeqRef.current) {
          setAiReportNote(null);
          const code = error instanceof Error ? error.message : String(error);
          setAiReportError(code === "ai:recipient_changed" ? L.aiRecipientChanged : L.aiReportFailed);
        }
      } finally {
        if (seq === aiReportSeqRef.current) {
          aiReportPendingRef.current = null;
          setAiReportBusy(false);
        }
      }
    },
    [report, reportTarget, aiReportAvailable, aiRecipient, L, checkAiTarget, aiEnabled, aiReportBusy, setAiReportBusy, setAiReportNote],
  );

  useLayoutEffect(() => {
 // Report identity, language and enablement own this lifecycle independently of scans.
    aiReportSeqRef.current += 1;
    aiReportPendingRef.current = null;
    setAiReportBusy(false);
    setAiReportNote(null);
    setAiReportError(null);
    return () => {
      aiReportSeqRef.current += 1;
      aiReportPendingRef.current = null;
    };
  }, [report, reportTarget, aiRecipient, aiEnabled, langVer, aiConfigVersion, checkAiTarget, setAiReportBusy, setAiReportNote]);

  return { runAiExplain, runAiReport, aiReportError, aiReportAvailable, aiExplainCount: explainable.length };
}
