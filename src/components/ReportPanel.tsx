import { auditEvidence, reviewStore } from "../lib/resultReview";
import { ResultReview, evidenceSummary, phaseLabel, registryStateLabel } from "./ResultReview";
import { useEffect, useId, useRef, useState } from "react";
import { api } from "../lib/api";
import { BackButton } from "./ui/BackButton";
import { Deco } from "./ui/Glyph";
import type { VerifyRow } from "../lib/api";
import { t, formatSize } from "../i18n";
import { cssStyles as css } from "../styles";
import { formatError } from "../lib/format";
import { toast } from "../lib/toast";
import { cleanupProgress } from "../lib/decision";
import { CleanupResultDetails } from "./CleanupResultDetails";
import { DeepRegistryCheck } from "./DeepRegistryCheck";
import { requestBackupSession } from "../lib/backupSessionNavigation";
import { backendText } from "../lib/backendText";
import { cleanupAbortText, cleanupReportNextStep, hasHistorySaveWarning, type CleanupDetailOutcome } from "../lib/cleanupFeedback";
import { downloadAudit } from "../lib/exportAuditReport";
import { reviewSessionFor, reviewVerdictFor } from "../lib/rescanRounds";
import { requestConfirmEx } from "../lib/confirm";
import { uninstallRescanText, type UninstallRescan } from "../lib/uninstallReview";
import type { CleanupReport, FullCleanupReport } from "../types";

type Props = {
  report: CleanupReport | FullCleanupReport;
  aiEnabled: boolean;
  aiReportBusy: boolean;
  aiReportNote: string | null;
  verifyRows: VerifyRow[] | null;
  residualScan?: UninstallRescan;
  residualRestart?: "required" | "before_verification";
  /** re-analyze the same app without preselecting anything. */
  onRescan?: () => void;
  rescanBusy?: boolean;
  /** explicit read-only deep registry check for this app. */
  deepCheckApp?: { name: string } | null;
  /** install directory bounding the "end process and retry" action. */
  appInstallLocation?: string;
  allowElevatedRestart?: boolean;
  onDismiss: () => void;
  onRegenerate: () => void;
};

export function ReportPanel({
  report,
  aiEnabled,
  aiReportBusy,
  aiReportNote,
  verifyRows,
  residualScan,
  residualRestart,
  onRescan,
  rescanBusy,
  deepCheckApp,
  appInstallLocation,
  allowElevatedRestart,
  onDismiss,
  onRegenerate,
}: Props) {
  const L = t();
  const panel = useRef<HTMLDivElement>(null);
  const activeReport = useRef<typeof report | null>(null);
  useEffect(() => {
    activeReport.current = report;
    return () => { activeReport.current = null; };
  }, [report]);
  useEffect(() => {
    const reducedMotion = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    panel.current?.scrollIntoView?.({ block: "start", behavior: report.dry_run || reducedMotion ? "auto" : "smooth" });
  }, [report]);
  const [auditBusy, setAuditBusy] = useState(false);
  const exportAudit = async (format: "json" | "md" | "copy", summaryOnly: boolean) => {
    if (!("deleted" in report) || report.dry_run) return;
    for (;;) {
      const session = reviewSessionFor(report);
      const capturedAt = new Date().toISOString();
      const evidence = auditEvidence(report);
      const state = reviewStore(report).value;
      const latest = session?.rounds.at(-1);
      const changed = () => reviewStore(report).value !== state || reviewSessionFor(report)?.rounds.at(-1) !== latest;
      const rounds = session?.rounds.length ?? 0;
      const verdict = reviewVerdictFor(session);
      // "Fewer than two rounds" and "a round failed" are different answers; the
      // export must say which one applies instead of one generic unknown.
      const verdictText =
        verdict.state === "converged"
          ? L.auditConvergedYes
          : verdict.state === "diverged"
            ? L.auditConvergedNo
            : verdict.state === "insufficient_rounds"
              ? L.auditConvergedInsufficient(verdict.rounds)
              : L.auditConvergedIncomplete;
      const reason = verdict.state === "incomplete_round" ? "incomplete"
        : verdict.state === "insufficient_rounds" ? "insufficient" : undefined;
      const agreement = verdict.state === "converged" ? true : verdict.state === "diverged" ? false : null;
      const snapshot = { summaryOnly, capturedAt, evidence };
      const summary = [
        L.rvSnapshot + " " + capturedAt,
        evidenceSummary(report, state),
        [L.reportFailed + " " + report.failed, L.reportSkipped + " " + report.skipped,
          report.delayed && L.reportDelayedNote(report.delayed)].filter(Boolean).join(" · "),
        evidence.agreement === "stable" ? L.rvStable : evidence.agreement === "changed" ? L.rvChanged :
          evidence.agreement === "empty" ? L.rvEmpty : "",
        [L.rvSources, phaseLabel(state.deepPhase), L.rvRound + " " + state.deepRound,
          state.deep?.hits.length ? L.deepRegistryHits(state.deep.hits.length) : ""].filter(Boolean).join(" · "),
        ...state.deep?.sources?.map(s => s.root + " · " + s.scanned + " · " + registryStateLabel(s.state)) ?? [],
        [L.rvRescan, latest?.items.length ?? L.rvUnknown, L.rvRound + " " + rounds, verdictText].join(" · "),
      ].filter(Boolean).join("\n");
      const { ok, checked } = await requestConfirmEx({
        title: format === "copy" ? L.auditCopy : L.auditExportTitle,
        message: format === "copy" ? summary : L.auditExportPreview(
          report.app_name,
          report.deleted,
          report.failed,
          rounds,
          verdictText,
          summaryOnly,
        ) + "\n\n" + summary,
        confirmLabel: format === "copy" ? L.auditCopy : L.auditExportGo,
        checkbox: summaryOnly ? undefined : { label: L.auditExportIncludePaths, defaultChecked: false },
      });
      if (!ok || activeReport.current !== report) return;
      if (changed()) { toast.info(L.rvStale); continue; }
      setAuditBusy(true);
      try {
        if (format === "copy") {
          await navigator.clipboard.writeText(summary);
          toast.success(L.auditCopied);
          return;
        }
        let profileRoot: string | undefined;
        if (!summaryOnly && !checked) {
          profileRoot = (await api.auditProfileRoot()) ?? undefined;
          if (!profileRoot) throw new Error(L.auditExportProfileUnavailable);
        }
        if (activeReport.current !== report) return;
        if (changed()) { toast.info(L.rvStale); continue; }
        await downloadAudit(report, rounds, agreement, format,
          { ...snapshot, includeUserPaths: checked, profileRoot }, reason);
      } catch (e) {
        toast.error(format === "copy" ? L.auditCopyFailed : formatError(e));
      } finally {
        setAuditBusy(false);
      }
      return;
    }
  };

  const backupDir = "backup_dir" in report && !report.dry_run ? report.backup_dir : "";
  const backupSession = backupDir && "backup_verified" in report && report.backup_verified === true
    ? backupDir.split(/[\\/]/).filter(Boolean).at(-1) : undefined;
  const planned = report.dry_run ? ("deleted_planned" in report ? report.deleted_planned : report.deleted) : null;
  const result = !report.dry_run && "deleted" in report ? report : null;
  const nextStep = result && cleanupReportNextStep(result, L);
  const reportSize = (kb?: number) => kb === undefined ? L.reportSizeUnknown : kb === 0 ? "0 KB" : formatSize(kb);
  const detailsRef = useRef<HTMLDetailsElement>(null);
  const detailsId = useId();
  const showDetails = (outcome: CleanupDetailOutcome | null) => {
    const details = detailsRef.current;
    if (!details) return;
    details.open = true;
    const target = outcome
      ? details.querySelector<HTMLDetailsElement>(`details[data-cleanup-outcome="${outcome}"]`)
      : null;
    if (target) target.open = true;
    (target ?? details).querySelector("summary")?.focus();
  };
  return (
    <div
      ref={panel}
      style={{
        ...css.card,
        marginBottom: 10,
        padding: 12,
        fontSize: 13,
        background: "var(--surface-2)",
      }}
    >
      <div style={{ display: "flex", gap: 12, alignItems: "center", flexWrap: "wrap" }}>
        <strong>
          {report.dry_run ? L.dryRunSummary : L.cleanupResultCounts}: {report.app_name}
        </strong>
        <BackButton style={{ marginLeft: "auto" }} onClick={onDismiss} />
      </div>
      {planned !== null && (
        <p role="status" style={{ display: "flex", flexWrap: "wrap", gap: "4px 16px", margin: "8px 0" }}>
          <strong>{L.dryRunPlanned} {planned}</strong>
          <span style={css.muted}>{L.reportSkipped} {report.skipped}</span>
        </p>
      )}
      {result && (
        <div role="group" aria-label={L.cleanupResultCounts} style={{ display: "flex", gap: 8, flexWrap: "wrap", marginTop: 8 }}>
          {[
            { label: L.reportDeleted, value: result.deleted, tone: "var(--ok-ink)" },
            { label: L.reportSkipped, value: result.skipped, tone: "var(--muted)" },
            { label: L.reportFailed, value: result.failed, tone: "var(--danger-text)" },
            { label: L.reportPendingReboot, value: result.delayed ?? 0, tone: "var(--warn-ink)" },
          ].map(({ label, value, tone }) => (
            <div key={label} style={{
              minWidth: 64, padding: "6px 10px", border: "1px solid var(--border)",
              borderRadius: 8, background: "var(--surface)",
            }}>
              <strong style={{ fontSize: 18, color: tone }}>{value}</strong>
              <div style={css.muted}>{label}</div>
            </div>
          ))}
        </div>
      )}
      {result?.review_record_failed && <p role="alert">{L.pendingReviewSaveFailed}</p>}
      {result?.aborted && (result.uninstall_message || result.errors.length > 0) && (
        <div role="status" style={{ marginTop: 8, color: "var(--warn-ink)" }}>
          {cleanupAbortText(result, L)}
        </div>
      )}
      {result && (result.uninstall_ok || (!result.aborted && residualScan)) && (
        <div role="status" style={{ marginTop: 8, lineHeight: 1.6 }}>
          <strong>{L.uninstallOk}</strong>
          {!result.aborted && <div style={{ color: "var(--muted)" }}>{uninstallRescanText(L, residualScan, true)}</div>}
        </div>
      )}
      {hasHistorySaveWarning(report) && (
        <div role="status" style={{ marginTop: 8, color: "var(--warn-ink)" }}>
          {L.cleanupHistorySaveFailed}
        </div>
      )}
      {residualRestart && (
        <div role="status" style={{ marginTop: 8, color: "var(--warn-ink)" }}>
          {residualRestart === "required" ? L.backendRebootRequired : L.backendUninstallRebootBeforeVerify}
        </div>
      )}
      {result && (result.reclaimed_kb || result.kept_kb || result.delayed_kb) ? (
        <div style={{ ...css.muted, marginTop: 6, fontSize: 12 }}>
          {L.reportReclaimedKept(reportSize(result.reclaimed_kb), reportSize(result.kept_kb))}
          {(result.delayed || result.delayed_kb)
            ? ` · ${L.reportPendingKb(reportSize(result.delayed_kb))}`
            : null}
        </div>
      ) : null}
      {nextStep && (
        <div style={{ display: "flex", alignItems: "center", gap: "6px 12px", flexWrap: "wrap", marginTop: 8 }}>
          <div aria-live="polite" style={{ flex: "1 1 240px", lineHeight: 1.5 }}>
            {nextStep.restart && <div style={{ color: "var(--warn-ink)", fontWeight: 600 }}>{nextStep.restart}</div>}
            {nextStep.message && <div>{nextStep.message}</div>}
          </div>
          <div style={{ display: "flex", flexWrap: "wrap", gap: 6 }}>
            {nextStep.actions.map(({ target, label }) => (
              <button key={target ?? "all"} type="button" style={css.btnGhost} aria-controls={detailsId}
                onClick={() => showDetails(target)}>{label}</button>
            ))}
          </div>
        </div>
      )}
      {(result || onRescan) && (
        <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginTop: 8 }}>
          {backupSession ? (
            <>
              <span style={{ alignSelf: "center", color: "var(--ok-ink)" }}><Deco ch="✓" /> {L.safetyVaultBanner}</span>
              <button type="button" style={css.btnGhost}
                aria-label={`${L.restorePreviewTitle}: ${backupSession}`} onClick={() => requestBackupSession(backupSession)}>
                {L.restorePreviewTitle}
              </button>
            </>
          ) : result && (
            <span role="note" style={{ alignSelf: "center", color: "var(--warn-ink)" }}>
              {backupDir ? L.unverifiedBackupThisRun : L.noBackupThisRun}
            </span>
          )}
          {onRescan && (
            <button type="button" style={css.btnGhost} disabled={rescanBusy} onClick={onRescan}>
              {rescanBusy ? L.analyzing : L.reportRescanApp}
            </button>
          )}
        </div>
      )}

      <details id={detailsId} ref={detailsRef} open={Boolean(result && (result.aborted || result.failed || result.skipped))} style={{ marginTop: 8 }}>
        <summary style={{ cursor: "pointer", fontWeight: 600 }}>{L.cleanupReportDetails}</summary>
        <div style={{ maxHeight: 360, overflow: "auto" }}>
      {!report.dry_run && "deleted" in report && (
        <div
          style={{
            marginTop: 8,
            fontSize: 13,
            lineHeight: 1.5,
            color: "var(--muted)",
            borderLeft: "3px solid var(--accent)",
            paddingLeft: 10,
          }}
        >
          {L.reportNarrative(
            report.deleted,
            report.failed,
            report.skipped,
            Boolean(backupSession),
          )}
          {"delayed" in report && report.delayed ? (
            <span style={{ marginLeft: 6 }}>· {L.reportDelayedNote(report.delayed)}</span>
          ) : null}
          <span style={{ marginLeft: 6, fontSize: 10.5, fontWeight: 650 }}>
            · {aiReportNote ? L.conclusionSourceAi : L.conclusionSourceRule}
          </span>
          {!report.aborted && report.uninstall_ok &&
            report.deleted > 0 && !report.failed && !report.skipped && !report.delayed && (
            <div style={{ marginTop: 4, fontWeight: 600, color: "var(--fg)" }}>
              {L.reportFlowDone}
            </div>
          )}
          {!nextStep && <div style={{ marginTop: 4, fontWeight: 500 }}>
            {backupSession ? L.reportNextOk : L.reportNextNoBackup}
          </div>}
        </div>
      )}
      {result && !result.aborted &&
        (() => {
          const p = cleanupProgress(result.deleted, result.failed + result.skipped + (result.delayed ?? 0), 0);
          return (
            <div style={{ marginTop: 8, fontSize: 13 }}>
              <div style={{ fontWeight: 600, marginBottom: 4 }}>
                {p.complete
                  ? L.reportProgressComplete
                  : L.reportProgressLabel(p.handled, p.total, p.pct)}
              </div>
              <div
                style={{
                  height: 6,
                  borderRadius: 999,
                  background: "var(--surface)",
                  border: "1px solid var(--border)",
                  overflow: "hidden",
                }}
                aria-hidden
              >
                <div
                  style={{
                    width: `${p.pct}%`,
                    height: "100%",
                    background: p.complete ? "var(--ok)" : "var(--accent)",
                  }}
                />
              </div>
            </div>
          );
        })()}
      <div style={{ display: "flex", gap: 10, flexWrap: "wrap", marginTop: 10 }}>
        {backupDir && (
          <button
            style={{ ...css.btnGhost, height: 36, alignSelf: "center" }}
            title={backupDir}
            onClick={() => {
              void (async () => {
                try {
                  await api.openPath(backupDir);
                } catch (e) {
                  toast.error(formatError(e));
                }
              })();
            }}
          >
            {L.openBackupDir}
          </button>
        )}
        {aiEnabled && !report.dry_run && "deleted" in report && (
          <button
            style={{ ...css.btnGhost, height: 36, alignSelf: "center" }}
            disabled={aiReportBusy}
 // regenerate goes through the hook's seq-guarded
 // The handler rejects repeated clicks for the same pending report.
            onClick={onRegenerate}
          >
            {aiReportBusy ? L.aiReportBusy : L.aiReportSummary}
          </button>
        )}
      </div>
      {aiReportNote && (
        <div
          style={{
            marginTop: 10,
            padding: "8px 10px",
            borderRadius: 8,
            background: "var(--accent-soft)",
            fontSize: 13,
            lineHeight: 1.5,
          }}
        >
          <Deco ch="✦" /> {aiReportNote}
          <span style={{ color: "var(--muted)", marginLeft: 8 }}>· {L.aiDisclaimer}</span>
        </div>
      )}
      {result && <ResultReview report={result} deep={!!deepCheckApp} />}
      {!result?.report_id && verifyRows && verifyRows.length > 0 && (
        <div style={{ marginTop: 10 }}>
          <div style={{ fontWeight: 650, fontSize: 13, marginBottom: 4 }}>{L.verifyChecklist}</div>
          <div style={{ maxHeight: 120, overflow: "auto", fontSize: 12, color: "var(--muted)" }}>
            {verifyRows.map((v, i) => (
              <div key={`${v.path}-${i}`} className="ell" title={v.path}>
                <span
                  role="img"
                  aria-label={v.error ? L.verifyUnknown : v.still_there ? L.verifyStillPresent : L.verifyRemoved}
                  style={{
                    color: v.error ? "var(--warn-ink)" : v.still_there ? "var(--danger-text)" : "var(--ok-ink)",
                  }}
                >
                  <Deco ch={v.error ? "ⓘ" : v.still_there ? "×" : "✓"} />
                </span>{" "}
                [{L.kindLabel(v.kind)}] {v.path}
                {v.error ? ` — ${L.verifyUnknown}` : ""}
              </div>
            ))}
          </div>
        </div>
      )}
      {!result?.report_id && deepCheckApp && <DeepRegistryCheck key={deepCheckApp.name} appName={deepCheckApp.name} />}
      {!!report.item_details.length && (
        <CleanupResultDetails
          key={JSON.stringify(report.item_details)}
          items={report.item_details}
          lockRoot={appInstallLocation}
          allowElevatedRestart={allowElevatedRestart}
          onRescan={onRescan}
          expandSkipped={Boolean(result?.skipped)}
        />
      )}
      {!result?.aborted && report.uninstall_message && (
        <div style={{ marginTop: 6, color: "var(--muted)" }}>
          {"aborted" in report && report.aborted ? cleanupAbortText(report, L) : backendText(report.uninstall_message)}
        </div>
      )}
      {"restore_point_ok" in report && (
        <div style={{ marginTop: 4, color: "var(--muted)", fontSize: 12 }}>
          <span
            style={{
              color: report.restore_point_ok
                ? "var(--ok-ink)"
                : report.restore_point_msg
                  ? "var(--warn-ink)"
                  : "var(--muted)",
              fontWeight: 600,
            }}
          >
            {report.restore_point_ok
              ? L.restorePointOk
              : report.restore_point_msg
                ? L.restorePointFail
                : L.restorePointSkipped}
          </span>
          {report.restore_point_msg ? ` — ${backendText(report.restore_point_msg)}` : ""}
        </div>
      )}
      <details style={{ marginTop: 8, fontSize: 12 }}>
        <summary>{L.backendTechnicalDetails}</summary>
        <pre style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>
          {[report.uninstall_message, "restore_point_msg" in report ? report.restore_point_msg : "",
            ...report.item_details.map(d => `${d.path}: ${d.message}`), ...report.errors].filter(Boolean).join("\n")}
        </pre>
      </details>
        </div>
      </details>
      {result && (
        <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginTop: 8 }}>
          <button type="button" style={css.btnGhost} disabled={auditBusy} onClick={() => void exportAudit("json", false)}>
            {L.auditExportJson}
          </button>
          <button type="button" style={css.btnGhost} disabled={auditBusy} onClick={() => void exportAudit("md", false)}>
            {L.auditExportMd}
          </button>
          <button type="button" style={css.btnGhost} disabled={auditBusy} onClick={() => void exportAudit("json", true)}>
            {L.auditExportSummary}
          </button>
          <button type="button" style={css.btnGhost} disabled={auditBusy} onClick={() => void exportAudit("copy", true)}>
            {L.auditCopy}
          </button>
        </div>
      )}
    </div>
  );
}
