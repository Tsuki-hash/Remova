import { PathCheckError } from "./StatusBanners";
import { useMemo, useState, type Ref } from "react";
import { CleanupResultDetails } from "./CleanupResultDetails";
import { ResultReview } from "./ResultReview";
import { targetLabel, eligible, lastExecution, restrictionText, type BatchRestriction } from "../lib/batchSession";
import type { FullCleanupReport, OfficialUninstallResult, InstalledApp } from "../types";
import { isAppIgnored } from "../lib/ignoreApps";
import type { IgnoreLists } from "../lib/api";
import { useNativePathRules } from "../hooks/useRetainedPaths";
import { visibleReport } from "../lib/reportVisibility";
import { explainBatch, type BatchExplanation } from "../lib/batchOutcome";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";

export type BatchStatus = "ok" | "failed" | "skipped" | "reboot" | "not_run" | "review" | "unknown" | "running";
type SkipReason = "cancelled" | "protected" | "excluded" | "no-leftovers";
export type BatchOutcome = {detail: string; explanation?: BatchExplanation; gateSaveFailed?: boolean} & (
  { status: "skipped"; skipReason: SkipReason } |
  { status: Exclude<BatchStatus, "skipped"> }
);
export type BatchItemResult = {
  key: string;
  app?: InstalledApp;
  number?: number;
  attempt?: number;
  dispatched?: boolean;
  context?: import("../lib/batchOutcome").DispatchContext;
  operationId?: number;
  stamp?: string;
  readOnly?: boolean;
  restriction?: BatchRestriction;
  report?: FullCleanupReport;
  previous?: FullCleanupReport;
  name: string;
  historyWarning?: string;
  reviewRecordFailed?: boolean;
  /** Preserved across residual retries, including later analyze failures. */
  officialDone?: boolean;
  uninstallReview?: number;
} & BatchOutcome;

export type Launcher = (app: InstalledApp, onDispatch: (id: number) => void, originalStamp: string) => Promise<OfficialUninstallResult | undefined>;
export type BatchActions = {
  visibility?: ReturnType<typeof useNativePathRules> & {source:readonly string[];rows:BatchItemResult[]};
  ids: number[];
  current?: number;
  choose: (id: number) => void;
  resume: () => void;
  check: (row: BatchItemResult) => Promise<void>;
  single: (row: BatchItemResult, launch: Launcher) => Promise<void>;
};

export { BatchProgress } from "./BatchProgress";

export function BatchSummaryPanel({
  results, actions, launch, rules, summaryRef, onAttempt,
  onRetryFailed,
  onDismiss,
}: {
  results: BatchItemResult[];
  summaryRef?: Ref<HTMLDivElement>;
  onAttempt?: (kind: "retry" | "resume") => void;
  rules?: IgnoreLists;
  actions?: BatchActions;
  launch?: Launcher;
  onRetryFailed: () => void;
  onDismiss: () => void;
}) {
  const L = t();
  const label = L.backendAppIgnored;
  const targets = useMemo(() => results.map(row=>row.app?.install_location ?? ""), [results]);
  // An interactive summary must observe and retry the same native read
  // that controls its actions. Standalone reports own their own check.
  const owner=actions?.visibility;
  const shared=owner && owner.rows===results && owner.source.length===(rules?.paths?.length ?? 0) &&
    owner.source.every((path,i)=>path===rules?.paths?.[i]) ? owner : undefined;
  const local=useNativePathRules(shared ? undefined : rules?.paths, targets);
  const {paths,retry,pending}=shared ?? local;
  const display = useMemo(() => results.map(row => {
    const {publishers = [], names = []} = rules ?? {};
    const hidden = row.restriction === "ignored" || (row.app ? isAppIgnored(row.app, publishers, names, paths)
      : names.some(name => name.trim() && name.trim().toLowerCase() === row.name.trim().toLowerCase()));
    if (hidden) return {
      ...row, name: label, app: undefined, report: undefined, previous: undefined, detail: "",
      operationId: undefined, readOnly: true,
    };
    // Generate public explanations from fixed codes, never stored diagnostics.
    if (row.restriction) return { ...row, detail: restrictionText(row.restriction) };
    // No collapsed row needs to read every file. A path rule can hide
    // details mentioned by the vendor, so show only independent facts here.
    if (paths.length && (row.report || row.previous) && typeof row.explanation !== "string") {
      return { ...row, detail: "" };
    }
    return row.explanation ? { ...row, detail: explainBatch(row.explanation, L) } : row;
  }), [results, rules, label, paths, L]);
  const totals = new Map<BatchStatus, number>();
  for (const row of display) totals.set(row.status, (totals.get(row.status) ?? 0) + 1);
  const skipLabels = {
    cancelled: L.batchSkippedCancelled,
    protected: L.batchSkippedBlocked,
    excluded: L.batchExcluded,
    "no-leftovers": L.batchSkippedNone,
  };
  return (
    <div ref={summaryRef} className="batch-results" style={{ ...css.card, marginBottom: 12, padding: 12, fontSize: 13 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 12, flexWrap: "wrap", marginBottom: 8 }}>
        <strong>{L.batchSummary}</strong>
        {actions && actions.ids.length > 1 && (
          <select aria-label={L.batchEarlier} value={actions.current} onChange={e => actions.choose(Number(e.target.value))}>
            {actions.ids.map(id => <option key={id} value={id}>{L.batchSummary} #{id}</option>)}
          </select>
        )}
        <div className="batch-totals">
          {([["ok", L.batchOk], ["not_run", L.batchNotRun], ["failed", L.batchFailed],
            ["unknown", L.batchUnknown], ["review", L.batchReview], ["reboot", L.batchReboot],
            ["skipped", L.batchSkipped], ["running", L.batchRunningItem]] as const).map(([status, title]) =>
            totals.has(status) && <span key={status} data-status={status}>{title} {totals.get(status)}</span>)}
        </div>
        <div style={{ marginLeft: "auto", display: "flex", gap: 8 }}>
          {actions && display.some(r => eligible(r, "resume")) && (
            <button style={{ ...css.btnGhost, height: 32 }} data-attempt="resume" onClick={() => { onAttempt?.("resume"); actions.resume(); }}>{L.batchResume}</button>
          )}
          {display.some((r) => eligible(r, "retry")) && (
            <button style={{ ...css.btnGhost, height: 32 }} data-attempt="retry" onClick={() => { onAttempt?.("retry"); onRetryFailed(); }}>
              {L.batchRetryFailed}
            </button>
          )}
          <button style={{ ...css.btnGhost, height: 32 }} data-attempt="dismiss" onClick={onDismiss}>
            {L.batchDismiss}
          </button>
        </div>
      </div>
      <PathCheckError retry={retry} pending={pending} />
      <div className="batch-entries">
        {display.map((r, i) => (
          <div key={r.number ?? r.key} style={{ overflowWrap: "anywhere", padding: "7px 0", borderBottom: "1px solid var(--border)" }}>
            <span
              style={{
                color:
                  r.status === "failed"
                    ? "var(--danger)"
                    : r.status === "reboot"
                      ? "var(--warn-ink)"
                      : r.status === "ok"
                        ? "var(--accent)"
                        : "var(--muted)",
                marginRight: 8,
              }}
            >
              {r.status === "unknown" ? L.batchUnknown : r.status === "running" ? L.batchRunningItem : r.status === "review" ? L.batchReview : r.status === "skipped"
                ? skipLabels[r.skipReason]
                : r.status === "ok"
                  ? L.batchOk
                  : r.status === "failed"
                    ? L.batchFailed
                    : r.status === "reboot"
                      ? L.batchReboot
                      : L.batchNotRun}
            </span>
            {r.number && <span style={css.muted}>{r.number}. </span>}{r.app ? targetLabel(r.app) : r.name}
            {actions && r.status === "unknown" && r.operationId &&
              <button style={css.btnGhost} aria-label={[L.batchRefresh, r.app ? targetLabel(r.app) : r.name, r.number ?? i + 1].join(" · ")}
                onClick={() => void actions.check(results[i]!)}>{L.batchRefresh}</button>}
            {launch && actions && !r.readOnly && r.app && (r.status === "review" || eligible(r,"resume")) &&
              <button style={css.btnGhost} aria-label={L.batchSeparate + " · " + targetLabel(r.app)} onClick={() => void actions.single(results[i]!, launch)}>{L.batchSeparate}</button>}
            {r.detail ? <span style={css.muted}> · {r.detail}</span> : null}
            {r.report && <AttemptReport key="current" rules={rules} app={r.app} source={r.report} previous={false} />}
            {r.previous && lastExecution(r) === r.previous &&
              <AttemptReport key="previous" rules={rules} app={r.app} source={r.previous} previous />}
            <SaveWarnings row={r} />
          </div>
        ))}
      </div>
    </div>
  );
}

function SaveWarnings({ row }: { row: BatchItemResult }) {
  const L = t();
  return <>
    {row.historyWarning && <span style={css.muted}> · {L.cleanupHistorySaveFailed}</span>}
    {row.gateSaveFailed &&
      <span style={css.muted}> · {L.rebootGateNotPersisted}</span>}
    {row.reviewRecordFailed && <span style={css.muted}> · {L.pendingReviewSaveFailed}</span>}
  </>;
}

function AttemptReport({ source, previous, rules, app }: {
  source: FullCleanupReport; previous: boolean; rules?: IgnoreLists; app?: InstalledApp;
}) {
  const L = t();
  const [open,setOpen]=useState(false);
  const label = String(L.backendAppIgnored);
  const details = useMemo(() => open && rules?.paths?.length ? (source.item_details ?? []).map(item => item.path) : [],
    [open, rules, source]);
  const {paths,retry,pending} = useNativePathRules(rules?.paths,details);
  const report = useMemo(() => open && rules
    ? visibleReport(source, [], app ?? null, rules.publishers, rules.names, paths, label)
    : source, [open, rules, source, app, label, paths]);
  if (!report) return null;
  return <details onToggle={event=>setOpen(event.currentTarget.open)}>
    <summary style={{ cursor: "pointer" }}>{previous ? L.batchPreviousReport : L.rvRecord}</summary>
    {open && <>
    <PathCheckError retry={retry} pending={pending} />
    {previous && <strong>{L.rvLastExecution} · </strong>}
    {L.cleanupOutcome(report.deleted, report.failed, report.skipped, report.delayed ?? 0)}
    <ResultReview report={report} deep />
    <CleanupResultDetails owner={source} items={report.item_details} title={L.cleanupReportDetails} />
    </>}
  </details>;
}
