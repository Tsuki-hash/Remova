import { AiScope, type NarrativeView } from "./AiScope";
import type { ScanResult } from "../types";
import { t, formatSize } from "../i18n";
import { cssStyles as css } from "../styles";
import { summarizeCleanupPlan } from "../lib/cleanupPlan";
import { BackButton } from "./ui/BackButton";
import "./ScanActionsBar.css";

/** Scan action bar: back / title+totals / cleanup CTA / scope details / AI. */
export function ScanActionsBar({
  scan,
  scanning,
  dryRunning,
  residualFromUninstall,
  canRunOfficial = true,
  useOfficial,
  aiEnabled,
  aiRecipient,
  aiExplainCount = 0,
  aiBusy,
  selectedPaths,
  busy,
  onBack,
  onUseOfficial,
  onDryRun,
  onCleanup,
  onCancelCleanup,
  onAiExplain,
  onAiRisk,
  riskBusy,
  onOpenSettings,
  aiNote,
}: NarrativeView & {
  scan: ScanResult;
  scanning: boolean;
  dryRunning: boolean;
  residualFromUninstall: boolean;
  canRunOfficial?: boolean;
  useOfficial: boolean;
  aiEnabled: boolean;
  aiBusy: boolean;
  selectedPaths: Set<string>;
  busy: boolean;
  onBack: () => void;
  onUseOfficial: (v: boolean) => void;
  onDryRun: () => void;
  onCleanup: () => void;
  onCancelCleanup?: () => void;
  onAiExplain: () => void;
  onAiRisk?: () => void;
  riskBusy?: boolean;
  onOpenSettings?: () => void;
  aiNote?: string | null;
}) {
  const L = t();
  const plan = summarizeCleanupPlan(scan.items, selectedPaths);
  const runsOfficial = !scan.forceOnly && useOfficial && !residualFromUninstall && canRunOfficial;
  const confirmed = scan.items.filter((i) => i.confidence === "confirmed").length;
  const highRisk = scan.items.filter((i) => i.risk === "high").length;
  return (
    <>
      <section className="scan-actions" aria-label={L.leftoversTitle}>
        <div className="scan-actions-main">
          <BackButton label={L.closePreview} className="scan-actions-back" onClick={onBack} disabled={busy || scanning || dryRunning} />
          <div className="scan-actions-identity">
            <strong className="scan-actions-title" title={scan.app_name}>{scan.forceOnly ? L.forceClean + " · " : ""}{scan.app_name}</strong>
            {scanning ? (
              <span className="scan-actions-caption" role="status">{L.analyzing}</span>
            ) : (
              <span className="scan-actions-caption">
                {L.scanTotals(scan.items.length, confirmed)}
              </span>
            )}
          </div>
          <div className="scan-actions-primary">
            {!scanning && plan.count > 0 && (
              <div className="scan-actions-estimate" title={L.cleanupPlanEstimate}>
                <span>{L.colSelected} {plan.count}</span>
                <strong>{plan.unknown && !plan.knownKb ? L.reportSizeUnknown : L.conclusionSpace(formatSize(plan.knownKb))}</strong>
              </div>
            )}
            <button
              type="button"
              style={css.btnGhost}
              className="scan-actions-preview"
              disabled={busy || dryRunning || scanning || plan.count === 0}
              onClick={onDryRun}
              aria-describedby="cleanup-plan-check-hint"
            >
              {L.dryRun}
            </button>
            <span id="cleanup-plan-check-hint" className="scan-actions-sr-only">{L.dryRunHint}</span>
            <button
              style={{ ...css.btnGhost, height: 38 }}
              className="scan-actions-cleanup"
              disabled={scanning || dryRunning || plan.count === 0 || busy}
              onClick={onCleanup}
              title={runsOfficial ? L.officialFirstHint : L.cleanupSelectedHint}
            >
              {runsOfficial ? L.uninstallAndCleanup : `${L.cleanup} (${plan.count})`}
            </button>
            {dryRunning && <span className="scan-actions-caption" role="status">{L.dryRunRunning}</span>}
            {onCancelCleanup && (
              <button
                type="button"
                className="scan-actions-cancel"
                style={{ ...css.btnGhost, height: 38 }}
                onClick={onCancelCleanup}
              >
                {L.cancelCleanup}
              </button>
            )}
          </div>
        </div>
        <div className="scan-actions-secondary">
          {scan.forceOnly && <span className="scan-actions-caption" style={{ color: "var(--warn-ink)" }}>{L.forceCleanHint}</span>}
          {!scan.forceOnly && !residualFromUninstall && canRunOfficial && (
            <span className="scan-actions-caption" style={{ color: useOfficial ? undefined : "var(--warn-ink)" }}>
              {useOfficial ? L.officialFirstHint : L.skipOfficialHint}
            </span>
          )}
          {!scanning && plan.count === 0 && (
            <span className="scan-actions-caption">{L.footerSelected(0)}</span>
          )}
          {!scanning && plan.unknown > 0 && (
            <span className="scan-actions-caption">{L.cleanupPlanUnknown(plan.unknown)}</span>
          )}
          {!scanning && plan.review > 0 && (
            <span
              style={{
                ...css.muted,
                fontSize: 12,
                color: plan.review > 0 ? "var(--warn-ink)" : undefined,
              }}
              title={L.cleanupPlanReview(plan.review)}
            >
              {L.cleanupPlanReview(plan.review)}
            </span>
          )}
          {!scanning && highRisk > 0 && (
            <span style={{ color: "var(--danger-text)", fontSize: 12 }}>
              {L.riskHigh} {highRisk}
            </span>
          )}
          <details className="scan-actions-details">
            <summary style={{ cursor: "pointer" }}>{L.cleanupPlanDetails}</summary>
            <div className="scan-actions-explanation">
              <span>{L.cleanupPlanOther(plan.registry, plan.path)}</span>
              <span>{L.cleanupPlanBackup}</span>
              <span>{L.cleanupPlanEstimate}</span>
              {!scan.forceOnly && !residualFromUninstall && canRunOfficial && (
                <details>
                  <summary style={{ cursor: "pointer" }}>{L.cleanupAdvanced}</summary>
                  <label className="scan-actions-official" title={L.skipOfficialHint}>
                    <input
                      type="checkbox"
                      checked={!useOfficial}
                      disabled={busy || dryRunning || scanning}
                      onChange={(e) => onUseOfficial(!e.target.checked)}
                      style={{ accentColor: "var(--accent)" }}
                    />
                    {L.skipOfficial}
                  </label>
                  <div>{L.skipOfficialHint}</div>
                </details>
              )}
            </div>
          </details>
          {aiEnabled && aiRecipient && onAiRisk && <button type="button" style={css.btnSm}
            className="scan-actions-ai" disabled={busy || riskBusy || selectedPaths.size === 0}
            onClick={onAiRisk}>{riskBusy ? L.aiRiskPending : L.generateRisk}</button>}
          {aiEnabled && aiRecipient ? (
            <button
              style={{ ...css.btnSm, borderColor: "transparent", color: "var(--accent-text)" }}
              className="scan-actions-ai"
              disabled={aiBusy || !aiExplainCount}
              title={L.aiSettingsHint}
              onClick={onAiExplain}
            >
              {aiBusy ? L.aiExplaining : aiNote ? L.conclusionRefreshAi : L.aiExplain}
            </button>
          ) : (
            onOpenSettings && (
              <button
                style={{ ...css.btnSm, borderColor: "transparent", color: "var(--accent-text)" }}
                className="scan-actions-ai"
                onClick={onOpenSettings}
                title={L.aiSettingsHint}
              >
                {L.conclusionEnableAi}
              </button>
            )
          )}
        </div>
        {aiEnabled && aiRecipient && <div style={{paddingInline:16}}>
          <AiScope recipient={aiRecipient} scan={{risk:plan.count, explain:aiExplainCount}}/>
        </div>}
      </section>
      {aiNote && (
        <div
          style={{
            marginBottom: 10,
            padding: "8px 12px",
            border: "1px solid var(--border)",
            borderRadius: 8,
            background: "var(--surface-2)",
            fontSize: 12,
            lineHeight: 1.5,
            color: "var(--muted)",
          }}
        >
          {aiNote} <span>· {L.aiDisclaimer}</span>
        </div>
      )}
    </>
  );
}
