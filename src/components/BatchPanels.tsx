import { useLayoutEffect, useMemo, useRef, useState, type Ref } from "react";
import { CleanupResultDetails } from "./CleanupResultDetails";
import { ResultReview } from "./ResultReview";
import { targetLabel, eligible, lastExecution } from "../lib/batchSession";
import type { FullCleanupReport, OfficialUninstallResult, InstalledApp } from "../types";
import { isAppIgnored } from "../lib/ignoreApps";
import type { IgnoreLists } from "../lib/api";
import { visibleReport } from "../lib/reportVisibility";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";

export type BatchStatus = "ok" | "failed" | "skipped" | "reboot" | "not_run" | "review" | "unknown" | "running";
type SkipReason = "cancelled" | "protected" | "no-leftovers";
export type BatchItemResult = {
  key: string;
  app?: InstalledApp;
  number?: number;
  attempt?: number;
  dispatched?: boolean;
  operationId?: number;
  stamp?: string;
  readOnly?: boolean;
  report?: FullCleanupReport;
  previous?: FullCleanupReport;
  name: string;
  detail: string;
  historyWarning?: string;
  reviewRecordFailed?: boolean;
  gateSaveFailed?: boolean;
  /** Preserved across residual retries, including later analyze failures. */
  officialDone?: boolean;
  uninstallReview?: number;
} & ({ status: "skipped"; skipReason: SkipReason } | { status: Exclude<BatchStatus, "skipped"> });

export type Launcher = (app: InstalledApp, onDispatch?: (id: number) => void) => Promise<OfficialUninstallResult | undefined>;
export type BatchActions = {
  ids: number[];
  current?: number;
  choose: (id: number) => void;
  resume: () => void;
  check: (row: BatchItemResult) => Promise<void>;
  single: (row: BatchItemResult, launch: Launcher) => Promise<void>;
};

export function BatchProgress({
  index,
  total,
  current,
  onCancel,
}: {
  onCancel?: () => void;
  index: number;
  total: number;
  current: string;
}) {
  const L = t();
  const cancel = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    // The opener unmounts during preflight. Do not take focus back from a
    // dialog or from someone already using another control.
    if (document.activeElement === document.body) cancel.current?.focus();
  }, [current]);
  return (
    <div style={{ ...css.card, minWidth: 0, marginBottom: 12, padding: "10px 14px", fontSize: 13 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 12 }}>
        <span className="ell" title={current} style={{ flex: "1 1 0", minWidth: 0 }}>
          {index}/{total} · {current}
        </span>
        <span style={{ ...css.muted, maxWidth: "45%", overflowWrap: "anywhere" }}>{L.batchCancelHint}</span>
        {onCancel && <button type="button" ref={cancel} style={{ ...css.btnGhost, flexShrink: 0 }}
          onClick={onCancel}>{L.batchCancel}</button>}
      </div>
      <div
        role="progressbar"
        aria-label={L.batchProgressLabel}
        aria-valuemin={0}
        aria-valuemax={Math.max(total, 1)}
        aria-valuenow={index}
        aria-valuetext={`${index}/${total}`}
        style={{
          marginTop: 8,
          height: 6,
          borderRadius: 3,
          background: "var(--th-bg)",
          overflow: "hidden",
        }}
      >
        <div
          style={{
            width: `${total ? (index / total) * 100 : 0}%`,
            height: "100%",
            background: "var(--accent)",
            transition: "width 0.2s",
          }}
        />
      </div>
    </div>
  );
}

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
  const display = useMemo(() => results.map(row => {
    if (!rules) return row;
    const {publishers, names, paths = []} = rules;
    const hidden = row.app ? isAppIgnored(row.app, publishers, names, paths)
      : names.some(name => name.trim() && name.trim().toLowerCase() === row.name.trim().toLowerCase());
    if (hidden) return {
      ...row, name: label, app: undefined, report: undefined, previous: undefined, detail: "",
      operationId: undefined, readOnly: true,
    };
    // No collapsed row needs to read every file. A path rule can hide
    // details mentioned by the vendor, so show only independent facts here.
    return paths.length && (row.report || row.previous) ? { ...row, detail: "" } : row;
  }), [results, rules, label]);
  const skipLabels = {
    cancelled: L.batchSkippedCancelled,
    protected: L.batchSkippedBlocked,
    "no-leftovers": L.batchSkippedNone,
  };
  return (
    <div ref={summaryRef} style={{ ...css.card, marginBottom: 12, padding: 12, fontSize: 13 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 12, flexWrap: "wrap", marginBottom: 8 }}>
        <strong>{L.batchSummary}</strong>
        {actions && actions.ids.length > 1 && (
          <select aria-label={L.batchEarlier} value={actions.current} onChange={e => actions.choose(Number(e.target.value))}>
            {actions.ids.map(id => <option key={id} value={id}>{L.batchSummary} #{id}</option>)}
          </select>
        )}
        <span style={css.muted}>
          {L.batchOk} {results.filter((r) => r.status === "ok").length} · {L.batchFailed}{" "}
          {results.filter((r) => r.status === "failed").length} · {L.batchReboot}{" "}
          {results.filter((r) => r.status === "reboot").length} · {L.batchSkipped}{" "}
          {results.filter((r) => r.status === "skipped").length} · {L.batchNotRun}{" "}
          {results.filter((r) => r.status === "not_run").length} · {L.batchReview} {results.filter(r => r.status === "review").length}
          {" · "}{L.batchUnknown} {results.filter(r => r.status === "unknown").length}
          {results.some(r => r.status === "running") && <> · {L.batchRunningItem} {results.filter(r => r.status === "running").length}</>}
        </span>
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
      <div style={{ maxHeight: 180, overflow: "auto" }}>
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
              <button style={css.btnGhost} onClick={() => void actions.check(results[i]!)}>{L.batchRefresh}</button>}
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
    {row.gateSaveFailed && !row.detail.includes(L.rebootGateNotPersisted) &&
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
  const report = useMemo(() => open && rules
    ? visibleReport(source, [], app ?? null, rules.publishers, rules.names, rules.paths ?? [], label)
    : source, [open, rules, source, app, label]);
  if (!report) return null;
  return <details onToggle={event=>setOpen(event.currentTarget.open)}>
    <summary style={{ cursor: "pointer" }}>{previous ? L.batchPreviousReport : L.rvRecord}</summary>
    {open && <>
    {previous && <strong>{L.rvLastExecution} · </strong>}
    {L.cleanupOutcome(report.deleted, report.failed, report.skipped, report.delayed ?? 0)}
    <ResultReview report={report} deep />
    <CleanupResultDetails items={report.item_details} title={L.cleanupReportDetails} />
    </>}
  </details>;
}
