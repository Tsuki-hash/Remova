import { useReadFailure } from "../hooks/useReadFailure";
import { diagnostic, publishDiagnostic, useDiagnostic } from "../hooks/useDiagnostic";
import { AppStack } from "./AppStack";
import { reviewSource } from "../lib/reportSource";
import { ResultReview } from "./ResultReview";
import { moveReloadFocus } from "./ToolPage";
import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../lib/api";
import { t, formatSize } from "../i18n";
import { cssStyles as css } from "../styles";
import { cleanupAbortText, cleanupFeedback, cleanupOutcomeText } from "../lib/cleanupFeedback";
import { requestConfirmEx } from "../lib/confirm";
import { toast } from "../lib/toast";
import { OrphanOriginGroups } from "./OrphanOriginGroups";
import { CleanupResultDetails } from "./CleanupResultDetails";
import { ToolGlyph } from "./ToolIcons";
import { ORPHAN_SCAN_STAGES, ScanProgressBar } from "./ScanProgressBar";
import { useAssociationScan, scanCancelled } from "../hooks/useAssociationScan";
import { useRequestSeq } from "../hooks/useRequestSeq";
import {
  groupByOrigin,
  summarizeLeftovers,
  defaultSelectable,
  maxRiskOf,
  riskTierLabel,
  buildCleanupRiskBits,
  formatRiskNote,
} from "../lib/decision";
import type { CleanupItem, FullCleanupReport, InstalledApp, LeftoverRequest } from "../types";
import { ScanCompletenessNotice } from "./ScanCompletenessNotice";
import { loadRestorePointPref } from "../lib/restorePointPref";
import { compareConvergence, type ConvergenceRound } from "../lib/residueConvergence";
import { chosenItems, cleanupItemKey, summarizeCleanupPlan } from "../lib/cleanupPlan";
import { lookupFailure, normalizeOrphanScan, resolveLocation } from "../lib/scopedScan";
import { panelWrites, usePanelWrites } from "../hooks/usePanelWrites";
import "./OrphanPage.css";

const orphanWrites = panelWrites();

const dispatched = new WeakSet<LeftoverRequest>();
const ORPHAN_CHANNEL = "orphan-scan";

/** Scan and review leftovers without an installed owner. */
export function OrphanPage({
  request, onReturn, lastReport,
  onLastReport,
  onError,
}: {
  request?: LeftoverRequest;
  onReturn?: () => void;
  lastReport?: FullCleanupReport | null;
  onLastReport: (r: FullCleanupReport) => void;
  onError?: (e: string | null) => void;
}) {
  const L = t();
  const reportRead = useReadFailure(onError);
  const [items, setItems] = useState<CleanupItem[] | null>(null);
  const [phase, setPhase] = useState<"scanning" | "cleaning" | null>(null);
  const writes = usePanelWrites(orphanWrites, ORPHAN_CHANNEL);
  const busy = phase !== null || writes.busy;
  const [cleanupError, setCleanupError] = useDiagnostic();
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [cleanupAllowed, setCleanupAllowed] = useState(false);
  const [scopeRevision, setScopeRevision] = useState<number>();
  const [lastScanCount, setLastScanCount] = useState<number | null>(null);
  const [completeness, setCompleteness] = useState<import("../types").ScanCompleteness>({
    status: "unknown",
    roots_scanned: 0,
    failed_roots: ["not_scanned"],
  });
  const [location, setLocation] = useState<ReturnType<typeof resolveLocation> | ReturnType<typeof lookupFailure>>();
  const [extended, setExtended] = useState(false);
  const scanButton = useRef<HTMLButtonElement>(null);
  const scanIntro = useRef<HTMLParagraphElement>(null);
  const roundsRef = useRef<ConvergenceRound[]>([]);
  const [convergenceRounds, setConvergenceRounds] = useState(0);
  const [converged, setConverged] = useState<boolean | null>(null);
  const { runReadOnly, cancel, progress } = useAssociationScan();
  const { next: nextScanRound, isCurrent: isCurrentScanRound, invalidate: invalidateScanRound } = useRequestSeq();
  const groups = useMemo(() => (items ? groupByOrigin(items) : []), [items]);
  const summary = useMemo(() => summarizeLeftovers(items || []), [items]);

  const selectedMeta = useMemo(() => {
    if (!items) return "";
    const plan = summarizeCleanupPlan(items, selected);
    const kb = plan.knownKb > 0 ? formatSize(plan.knownKb) : "";
    const unknown = plan.unknown > 0 ? ` · ${L.planUnknownSize(plan.unknown)}` : "";
    return `${L.orphanSelectedMeta(plan.count, kb)}${unknown}`;
  }, [items, selected, L]);

  const clearScan = () => {
    setLocation(undefined);
    setItems(null);
    setSelected(new Set());
    setCleanupAllowed(false);
    setScopeRevision(undefined);
    setLastScanCount(null);
    setConverged(null);
    setConvergenceRounds(0);
    setCompleteness({ status: "unknown", roots_scanned: 0, failed_roots: ["not_scanned"] });
  };

  const changeScope = (enabled: boolean) => {
    invalidateScanRound();
    clearScan();
    setExtended(enabled);
    roundsRef.current = [];
  };

  const scan = async (quiet = false, hint?: LeftoverRequest) => {
    if (phase !== null || (!quiet && orphanWrites.snapshot().busy)) return;
    const round = nextScanRound();
    setPhase("scanning");
    clearScan();
    if (hint) {
      if (!hint.id || dispatched.has(hint)) {
        setLocation("stale");
        setPhase(null);
        return;
      }
      dispatched.add(hint);
    }
    // One channel for the whole run — no sticky pile-up.
    const progressToast = quiet ? undefined : toast.info(L.orphanScanProgress, { channel: ORPHAN_CHANNEL });
    try {
      const raw = await runReadOnly(
        (id: number) => hint ? api.orphanScan(id, false, hint.id) : api.orphanScan(id, extended),
        (r) => normalizeOrphanScan(r).items.length,
      );
      if (!isCurrentScanRound(round)) return;
      const { items: list, completeness, cleanupAllowed, scopeRevision } = normalizeOrphanScan(raw);
      reportRead(null);
      if (hint) {
        const result = resolveLocation(raw);
        setLocation(result);
        if (typeof result !== "object") return;
      }
      setCompleteness(completeness);
      setCleanupAllowed(cleanupAllowed);
      setScopeRevision(scopeRevision);
      // Convergence rounds: only complete scans feed the comparator; an
      // incomplete scan cannot prove the next sweep would not surface more.
      const complete = completeness.status === "complete";
      roundsRef.current = [...roundsRef.current, { items: list, complete }].slice(-2);
      const conv = compareConvergence(roundsRef.current);
      setConvergenceRounds(conv.rounds);
      setConverged(conv.converged);
      setItems(list);
      setSelected(new Set());
      setLastScanCount(list.length);
      if (!quiet && complete) {
        if (list.length === 0) {
          toast.info(t().orphanScanEmpty, { channel: ORPHAN_CHANNEL });
        } else {
          const s = summarizeLeftovers(list);
          toast.success(t().orphanScanDone(s.total, s.suggest, s.keep), {
            channel: ORPHAN_CHANNEL,
            ttl: 3000,
          });
        }
      }
    } catch (e) {
      if (!isCurrentScanRound(round)) return;
      roundsRef.current = [];
      if (hint) setLocation(lookupFailure(e));
      if (scanCancelled(e)) {
        if (!quiet) toast.info(t().scanCancelledIncomplete, { channel: ORPHAN_CHANNEL });
        return;
      }
      const msg = diagnostic(e, "analyze");
      reportRead(msg);
      toast.error(msg(), { channel: quiet ? `${ORPHAN_CHANNEL}-refresh` : ORPHAN_CHANNEL });
    } finally {
      if (progressToast !== undefined) toast.dismiss(progressToast);
      if (isCurrentScanRound(round)) setPhase(null);
    }
  };

  // A remount must wait for the prior view's write before taking a snapshot.
  useEffect(() => {
    let disposed = false;
    const start = () => {
      if (disposed || orphanWrites.snapshot().busy) return;
      unsubscribe();
      void scan(false, request);
    };
    const unsubscribe = orphanWrites.subscribe(start);
    if (request) void Promise.resolve().then(start);
    else start();
    return () => { disposed = true; unsubscribe(); invalidateScanRound(); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const cleanSelected = async () => {
    if (!cleanupAllowed || !items || selected.size === 0 || busy) return;
    const round = nextScanRound();
    const picked = chosenItems(items, selected);
    if (!picked.length) return;
    const riskNote = formatRiskNote(buildCleanupRiskBits(picked, L), L.riskNoteTitle);
    const { ok, checked } = await requestConfirmEx({
      title: L.cleanup,
      // the item count appears once — in `cleanupConfirmOptionalBackup`.
      message: `${L.riskTierPrefix(riskTierLabel(maxRiskOf(picked), L))}\n${L.cleanupConfirmOptionalBackup(picked.length, false)}${riskNote}`,
      targets: picked.map(item => item.path),
      confirmLabel: L.cleanup,
      danger: true,
      checkbox: { label: L.confirmBackupBeforeCleanup, defaultChecked: false, status: L.cleanupBackupStatus },
    });
    if (!ok || !isCurrentScanRound(round)) return;
    const write = writes.begin();
    if (!write) return;
    setPhase("cleaning");
    setCleanupError(null);
    try {
      const app: InstalledApp = {
        name: L.orphanScan,
        version: "",
        publisher: "",
        install_location: "",
        uninstall_string: "",
        quiet_uninstall_string: "",
        source: "Orphan",
        registry_key: "",
        estimated_size_kb: 0,
        install_date: "",
        display_icon: "",
      };
      if (!write.dispatch()) return;
      const report = await api.fullCleanup(app, picked, {
        dry_run: false,
        skip_official_uninstall: true,
        backup_enabled: checked,
        // the user can decline a restore point; the backend still
        // owns the decision when this is absent.
        restore_point: loadRestorePointPref(),
        cleanup_source: "orphan",
        ...(scopeRevision !== undefined && { scope_revision: scopeRevision }),
      });
      onLastReport(report);
      const current = isCurrentScanRound(round);
      const channel = current ? ORPHAN_CHANNEL : `${ORPHAN_CHANNEL}-cleanup`;
      if (report.aborted) {
        const {uninstall_message, errors} = report;
        const msg = publishDiagnostic(current ? onError : undefined,
          () => cleanupAbortText({uninstall_message, errors}, t()));
        toast.error(msg, { channel });
        return;
      }
      cleanupFeedback(report, t(), channel);
      // Only the dispatched write survives navigation. The read belongs to
      // this view and owns its own cancellation and progress.
      write.finish();
      if (current) await scan(true);
    } catch (e) {
      const current = isCurrentScanRound(round);
      const reason = diagnostic(e, "cleanup");
      if (current) setCleanupError(reason);
      const msg = publishDiagnostic(current ? onError : undefined, reason);
      toast.error(msg, { channel: current ? ORPHAN_CHANNEL : `${ORPHAN_CHANNEL}-cleanup` });
    } finally {
      write.finish();
      if (isCurrentScanRound(round)) setPhase(null);
    }
  };

  const selectAll = () => {
    if (!cleanupAllowed || !items || busy) return;
    const paths = items.filter(defaultSelectable).map(cleanupItemKey);
    setSelected((prev) => {
      const n = new Set(prev);
      for (const p of paths) n.add(p);
      return n;
    });
  };

  const toggleMany = (paths: string[], select: boolean) => {
    setSelected((prev) => {
      const n = new Set(prev);
      for (const p of paths) {
        if (select) n.add(p);
        else n.delete(p);
      }
      return n;
    });
  };

  return (
    <div className="remova-orphan">
      <header className="remova-orphan-scan home-overview page-summary">
        <AppStack variant="cache" />
        <div className="remova-orphan-toolbar">
          <div className="remova-orphan-intro">
            <p ref={scanIntro} tabIndex={-1}>{L.orphanPageHint}</p>
            {!busy && lastScanCount !== null && lastScanCount > 0 && completeness.status === "complete" && (
              <span>{`${L.orphanJustScanned} · ${lastScanCount}`}</span>
            )}
          </div>
          <label className="remova-orphan-scope">
            <input type="checkbox" checked={extended} disabled={busy} onChange={(e) => changeScope(e.target.checked)} />
            {L.orphanExtendedScope}
          </label>
          <button
            ref={scanButton} className="remova-orphan-scan-button"
            style={{ ...css.btn, height: 38 }}
            disabled={busy}
            onClick={event => { moveReloadFocus(event,scanIntro.current); void scan(); }}
          >
            <ToolGlyph name="monitor" />{location ? L.allLeftovers : L.orphanScan}
          </button>
        </div>
        {request && <div>
          <button disabled={phase === "cleaning"} onClick={onReturn}>← {request.source === "review" ? L.backReview : L.backInventory}</button>
          {typeof location === "string" && <p role="status">{location === "no_match" ? L.inventoryNoMatch :
            location === "incomplete" ? L.inventoryIncomplete : location === "occupied" ? L.inventoryOccupied :
            location === "busy" ? L.taskBusy : location === "cancelled" ? L.scanCancelledIncomplete : L.locatorStale}</p>}
        </div>}
        <ScanProgressBar progress={progress} onCancel={cancel} stages={ORPHAN_SCAN_STAGES} />
        {items && <ScanCompletenessNotice completeness={completeness} />}
        {items && items.length > 0 && !cleanupAllowed && (
          <div style={css.muted} role="note">{L.orphanReadOnly}</div>
        )}
        {convergenceRounds >= 2 && converged === true && (
          <div style={{ ...css.muted, fontSize: 12 }} role="status">
            {L.orphanConverged}
          </div>
        )}
        {convergenceRounds >= 2 && converged === false && (
          <div style={{ ...css.muted, fontSize: 12 }} role="status">
            {L.orphanNotConverged}
          </div>
        )}
      </header>
      {writes.busy && !items && <p role="status">{L.regenCleaning}</p>}
      {cleanupError && <p role="alert" className="remova-orphan-cleanup-result">{cleanupError}</p>}
      {lastReport && (
        <section className="remova-orphan-cleanup-result" aria-label={L.orphanCleanupResult}>
          <h2>{L.orphanCleanupResult}</h2>
          <p role="status">{cleanupOutcomeText(lastReport, L)}</p>
          {lastReport.aborted && <p role="alert">{cleanupAbortText(lastReport, L)}</p>}
          {lastReport.skipped > 0 && <p style={css.muted}>{L.reportNextSkipped}</p>}
          <ResultReview report={lastReport} />
          <CleanupResultDetails owner={reviewSource(lastReport)} items={lastReport.item_details || []} title={L.cleanupReportDetails} />
        </section>
      )}
      {items && (items.length > 0 || completeness.status === "complete") && (
        <section className="remova-orphan-results" aria-label={L.orphanResults}>
          {items.length > 0 && (
            <div className="remova-orphan-summary">
              {([
                ["safe", L.bucketSafe, summary.safe, L.bucketSafeHint],
                ["suggest", L.bucketSuggest, summary.suggest, L.bucketSuggestHint],
                ["keep", L.orphanSkip, summary.keep, L.orphanSkipHint],
              ] as const).map(([bucket, label, count, hint]) => (
                <div key={bucket} data-bucket={bucket} title={hint}>
                  <span>{label}</span> <strong>{count}</strong>
                  {bucket === "keep" && <small className="remova-orphan-summary-hint">{hint}</small>}
                </div>
              ))}
            </div>
          )}
          <div className="remova-orphan-scroll">
            {items.length === 0 ? (
              <div className="remova-orphan-empty">
                <ToolGlyph name="folder" size={30} />
                <p>{L.orphanScanEmpty}</p>
              </div>
            ) : (
              <OrphanOriginGroups
                key={scopeRevision}
                focusKey={typeof location === "object" ? location.key : undefined}
                focusLabel={request?.source === "review" ? L.locatedReview : L.locatedInventory}
                groups={groups}
                compact
                selectedPaths={selected}
                onToggle={cleanupAllowed && !busy ? (path) =>
                  setSelected((s) => {
                    const n = new Set(s);
                    if (n.has(path)) n.delete(path);
                    else n.add(path);
                    return n;
                  }) : undefined}
                onToggleMany={cleanupAllowed && !busy ? toggleMany : undefined}
              />
            )}
          </div>
          {items.length > 0 && cleanupAllowed && (
            <div className="remova-orphan-selection">
              <button style={{ ...css.btnGhost, height: 28 }} onClick={selectAll}
                title={L.orphanSelectAllHint} disabled={busy || !items.some(defaultSelectable)}>
                {L.cleanupLowRisk}
              </button>
              <button
                style={{ ...css.btnGhost, height: 28 }}
                onClick={event => { moveReloadFocus(event,scanButton.current); setSelected(new Set()); }}
                disabled={busy || selected.size === 0}
              >
                {L.clearSelection}
              </button>
              <span className="remova-orphan-selection-meta" role="status">
                {phase === "cleaning" ? L.regenCleaning : selectedMeta}
              </span>
              <button
                style={{
                  ...css.btn,
                  height: 32,
                  background: selected.size ? "var(--danger-text)" : undefined,
                  color: selected.size ? "var(--accent-ink)" : undefined,
                }}
                disabled={busy || selected.size === 0}
                onClick={() => void cleanSelected()}
              >
                {`${L.cleanup}${selected.size ? ` (${selected.size})` : ""}`}
              </button>
            </div>
          )}
        </section>
      )}
    </div>
  );
}
