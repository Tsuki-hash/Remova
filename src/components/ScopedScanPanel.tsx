import { SpaceReview } from "./SpaceReview";
import { useLocationLabel, useOpenLocation } from "../hooks/useOpenLocation";
import { panelWrites, usePanelWrites } from "../hooks/usePanelWrites";
import { useReadFailure } from "../hooks/useReadFailure";
import { diagnostic, publishDiagnostic, useDiagnostic } from "../hooks/useDiagnostic";
import { ToolEmpty } from "./MoreToolCard";
import { ToolPageHeader, moveReloadFocus } from "./ToolPage";
import { actionResults, useActionReceipt } from "./ActionResult";
import { ResultReview } from "./ResultReview";
import { BackButton } from "./ui/BackButton";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, type CleanupSourceId } from "../lib/api";
import { currentLang, t, formatSize } from "../i18n";
import { cssStyles as css } from "../styles";
import { backendText } from "../lib/backendText";
import { cleanupAbortText, cleanupAccomplishedSomething, cleanupFeedback, cleanupOutcomeText } from "../lib/cleanupFeedback";
import { requestConfirmEx } from "../lib/confirm";
import { toast } from "../lib/toast";
import { LocalItemIcon } from "./AppIcon";
import { VirtualList } from "./ui/VirtualList";
import { ScanProgressBar } from "./ScanProgressBar";
import { useAssociationScan, scanCancelled } from "../hooks/useAssociationScan";
import { useRequestSeq } from "../hooks/useRequestSeq";
import {
  buildCleanupRiskBits,
  scopeBlock,
  canSelectCleanup,
  defaultSelectable,
  formatRiskNote,
  leftoverReasonLine,
  maxRiskOf,
  riskTierLabel,
  summarizeLeftovers,
} from "../lib/decision";
import { chosenItems, cleanupItemKey, completedScopeKeys, summarizeCleanupPlan, summarizeScanTotal } from "../lib/cleanupPlan";
import { degradedText } from "../lib/degradedText";
import { groupScannedItems, normalizeScopedScan } from "../lib/scopedScan";
import type { CleanupItem, FullCleanupReport, InstalledApp, ScopedScanResult } from "../types";
import { LeftoverSummaryBar } from "./LeftoverSummaryBar";
import { CleanupResultDetails } from "./CleanupResultDetails";
import { loadRestorePointPref } from "../lib/restorePointPref";

const channelFor = (src: string) => `scoped-scan-${src}`;

function modifiedTime(item: CleanupItem, unknown: string) {
  const raw = item.evidence.find(e => e.code === "file_modified")?.detail;
  if (!raw || !/^\d+$/.test(raw)) return unknown;
  const stamp = new Date(Number(raw) * 1000);
  return Number.isFinite(stamp.getTime()) ? stamp.toLocaleString(currentLang() === "zh" ? "zh-CN" : "en") : unknown;
}

// A remount may inherit a receipt, never the previous scan's authority.
const cleanupSlots = { installer: panelWrites(), toolcache: panelWrites() };
type ReceiptView = { report?: FullCleanupReport; error?: string };
const receipts = { installer: actionResults<ReceiptView>(), toolcache: actionResults<ReceiptView>() };

type ConfirmedScope = {
  picked: CleanupItem[];
  backup: boolean;
  revision: number | undefined;
};

type Row =
  | { kind: "header"; key: string; bucket: string; count: number }
  | { kind: "item"; key: string; item: CleanupItem; index: number };

const rowKey = (row: Row) => row.key;

/**
 * mounts stable and announces only the settled text. Ticking 30 rows
 * used to re-announce the summary 30 times; the timer collapses the burst into
 * one announcement.
 */
function useSettledText(text: string, delay = 400) {
  const [settled, setSettled] = useState("");
  useEffect(() => {
    const id = setTimeout(() => setSettled(text), delay);
    return () => clearTimeout(id);
  }, [text, delay]);
  return settled;
}

type ScopeCoverage = Pick<ScopedScanResult, "omitted" | "unverified" | "degraded">;
const noGaps: ScopeCoverage = { omitted: 0, degraded: [] };

function incompleteScope({ omitted, unverified = 0, degraded }: ScopeCoverage) {
  return omitted > 0 || unverified > 0 || degraded.some(root => !/^empty_shells_skipped:\d+$/.test(root));
}

/** Shared panel for installer / toolcache scoped scans (same trust model as orphans). */
export function ScopedScanPanel({
  title,
  hint,
  scan,
  cleanupSource,
  appName,
  onClose,
  onLastReport,
  onError,
}: {
  title: string;
  hint: string;
  scan: (scanId?: number) => Promise<ScopedScanResult>;
  cleanupSource: Extract<CleanupSourceId, "installer" | "toolcache">;
  appName: string;
  onClose: () => void;
  onLastReport: (r: FullCleanupReport) => void;
  onError: (msg: string) => void;
}) {
  const L = t();
  const channel = channelFor(cleanupSource);
  const [items, setItems] = useState<CleanupItem[] | null>(null);
  /** a failed scan must not leave the list saying "measuring" forever. */
  const [failure, setFailure] = useState<"cancelled" | "failed" | null>(null);
  const scanError = failure === "cancelled" ? L.scanCancelledIncomplete : failure ? L.scanFailedIncomplete : null;
  const [coverage, setCoverage] = useState(noGaps);
  const { omitted, unverified = 0, degraded } = coverage;
  const slot = cleanupSlots[cleanupSource];
  const writes = usePanelWrites(slot, cleanupSource);
  const [scanning, setScanning] = useState(false);
  const [localCleaning, setCleaning] = useState(false);
  const receipt = receipts[cleanupSource];
  const shared = useActionReceipt(receipt)?.(L);
  const cleaning = localCleaning || (writes.busy && !scanning && items === null && !shared);
  const busy = scanning || writes.busy;
  const [manualChoice, setManualChoice] = useState(false);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const titleRef = useRef<HTMLHeadingElement>(null);
  const scanButton = useRef<HTMLButtonElement>(null);
  const scopeRevision = useRef<number | undefined>(undefined);
  /** Keep the last operation visible while the scan list refreshes. */
  const [outcome, setResult] = useState<{report: FullCleanupReport; scope: ConfirmedScope} | null>(null);
  const result = shared?.report;
  const [cleanupError, setCleanupError] = useDiagnostic();
  const cleanupStatus = cleaning ? L.regenCleaning : cleanupError ?? shared?.error ?? (result && cleanupOutcomeText(result, L));
  // the toast disappears in seconds; the header keeps the finding.
  const [lastScanCount, setLastScanCount] = useState<number | null>(null);
  const { runReadOnly, cancel, progress } = useAssociationScan();
  const { next: nextScanRound, isCurrent: isCurrentScanRound, invalidate: invalidateScanRound } = useRequestSeq();
  const summary = useMemo(() => summarizeLeftovers(items || []), [items]);
  // Nested directories are collapsed and unknown sizes counted, so the header can
  // say what will actually be freed instead of only how many rows are checked.
  const plan = useMemo(() => summarizeCleanupPlan(items || [], selected), [items, selected]);  // the same subtotal over every scan-found row. The biggest category is
  // often unchecked by default, so "12 MB selected" used to read as "found nothing".
  const found = useMemo(() => summarizeScanTotal(items || []), [items]);
  const summaryText = items
    ? [
        found.knownKb > 0 ? L.scanFoundTotal(formatSize(found.knownKb)) : "",
        L.orphanSelectedMeta(selected.size, formatSize(plan.knownKb)),
        plan.unknown > 0 ? L.planUnknownSize(plan.unknown) : "",
      ]
        .filter(Boolean)
        .join(" · ")
    : "";
  // the progress bar no longer announces its 250 ms stage updates.
  // This outer region collapses them into one announcement when a stage settles.
  const liveText =
    scanning && progress && (progress.status === "running" || progress.status === "stopping")
      ? L.scanStage(progress.stage)
      : summaryText;
  const announcedSummary = useSettledText(liveText, scanning ? 800 : 400);
  // bucket groups, largest measured item first inside each group. Backend
  // insertion order buried a multi-GB browser cache under KB-sized npm dirs.
  const rows = useMemo<Row[]>(() => {
    const out: Row[] = [];
    let index = 0;
    for (const group of groupScannedItems(items || [])) {
      out.push({ kind: "header", key: `bucket:${group.bucket}`, bucket: group.bucket, count: group.items.length });
      for (const item of group.items) out.push({ kind: "item", key: `${item.kind}:${item.path}`, item, index: index++ });
    }
    return out;
  }, [items]);

  const reportRead = useReadFailure(onError);
  const { open } = useOpenLocation(items, onError);
  const locationLabel = useLocationLabel(items);
  const runScan = useCallback(async (quiet = false, recheck = false, initial = false) => {
    const round = nextScanRound();
    setScanning(true);
    setItems(null);
    setManualChoice(recheck);
    setFailure(null);
    setLastScanCount(null);
    setSelected(new Set());
    setCoverage(noGaps);
    // an explicit rescan retires the previous report and its retry list.
    // The internal post-cleanup refresh must keep them on screen.
    if (!quiet) {
      if (!initial) receipt.show(null);
      setResult(null);
      setCleanupError(null);
      toast.info(L.scanInProgress, { channel });
    }
    try {
      // `normalizeScopedScan` runs before the progress counter reads the result,
      // so a bare-array payload (backend rollout in flight) still reports a count.
      const found = await runReadOnly(
        (id: number) => scan(id).then(normalizeScopedScan),
        (r: ScopedScanResult) => r.items.length,
      );
      if (!isCurrentScanRound(round)) return;
      scopeRevision.current = found.scope_revision;
      setItems(found.items);
      reportRead(null);
      setCoverage({ omitted: found.omitted, unverified: found.unverified, degraded: found.degraded });
      setLastScanCount(found.items.length);
      setSelected(new Set());
      // a degraded or capped scan must not read as a complete one —
      // the toast was the only part a screen reader actually announced.
      const partial = incompleteScope(found);
      const text = partial ? t().scanCompleteIncomplete(found.items.length) : t().scanComplete(found.items.length);
      const full = [text, found.omitted && t().scanOmitted(found.omitted),
        found.unverified && t().scopeUnverified(found.unverified)].filter(Boolean).join(" · ");
      if (!quiet && (found.items.length === 0 || partial)) toast.info(full, { channel });
      else if (!quiet) {
        toast.success(full, { channel, ttl: 2500 });
      }
    } catch (e) {
      if (!isCurrentScanRound(round)) return;
      if (scanCancelled(e)) {
        setFailure("cancelled");
        if (!quiet) toast.info(t().scanCancelledIncomplete, { channel });
        return;
      }
      const msg = diagnostic(e, "analyze");
      setFailure("failed");
      reportRead(msg);
      toast.error(msg(), { channel: quiet ? `${channel}-refresh` : channel });
    } finally {
      if (isCurrentScanRound(round)) setScanning(false);
    }
  }, [scan, receipt, runReadOnly, L, reportRead, channel, nextScanRound, isCurrentScanRound,
      setScanning, setCleanupError, setManualChoice, setItems, setFailure, setLastScanCount, setSelected, setCoverage, setResult]);

  useEffect(() => {
    // A previous instance may still be waiting for a native write.
    // Start the next view's scan only once that request has settled.
    const start = () => {
      if (slot.snapshot().busy) return;
      unsubscribe();
      void runScan(false, false, true);
    };
    const unsubscribe = slot.subscribe(start);
    start();
    return () => { unsubscribe(); invalidateScanRound(); };
 // Mount-only: the scan starts once; a later prop change must not restart it.
 // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const buildApp = useCallback((): InstalledApp => ({
    name: appName,
    version: "",
    publisher: "",
    install_location: "",
    uninstall_string: "",
    quiet_uninstall_string: "",
    source: cleanupSource === "installer" ? "Installer" : "ToolCache",
    registry_key: "",
    estimated_size_kb: 0,
    install_date: "",
    display_icon: "",
  }), [appName, cleanupSource]);

  /**
   * Run a cleanup for the given candidates and keep the report on screen.
   *
   * returns whether the cleanup actually accomplished something. The retry
   * path used to read nothing and then pushed an unconditional success toast on
   * the same channel, and `toast.push` cancels every earlier toast on that
   * channel — so a rejection or a `failed > 0` / `aborted` report had its error
   * toast destroyed and replaced with "已重试 N 项".
   */
  const runCleanup = useCallback(async (
    scope: ConfirmedScope,
    quiet = false,
  ): Promise<boolean> => {
    const { picked, backup, revision } = scope;
    if (!picked.length || !slot.snapshot().busy) return false;
    const round = nextScanRound();
    receipt.show(null);
    setCleaning(true);
    setCleanupError(null);
    let report: FullCleanupReport;
    try {
      report = await api.fullCleanup(buildApp(), picked, {
        dry_run: false,
        skip_official_uninstall: true,
        backup_enabled: backup,
        // the user can decline a restore point; the backend still
        // owns the decision when this is absent.
        restore_point: loadRestorePointPref(),
        cleanup_source: cleanupSource,
        ...(revision !== undefined && { scope_revision: revision }),
      });
    } catch (e) {
      const msg = diagnostic(e, "cleanup");
      receipt.show(() => ({ error: msg() }));
      // A missing report cannot describe this attempt or authorize a retry.
      const current = isCurrentScanRound(round);
      if (current) {
        setResult(null);
        setCleanupError(msg);
        publishDiagnostic(onError, msg);
      }
      toast.error(msg(), { channel: current ? channel : `${channel}-cleanup` });
      if (current) {
        // A lost response can follow real writes. Only a new scan can
        // establish which targets still exist and issue a fresh revision.
        setCleaning(false);
        await runScan(true);
      }
      return false;
    } finally {
      if (isCurrentScanRound(round)) setCleaning(false);
    }

    receipt.show(() => ({ report }));
    onLastReport(report);
    const current = isCurrentScanRound(round);
    const feedbackChannel = current ? (quiet ? `${channel}-refresh` : channel) : `${channel}-cleanup`;
    cleanupFeedback(report, t(), feedbackChannel);
    if (!current) return false;
    setResult({report, scope});
    if (report.aborted) {
      const {uninstall_message, errors} = report;
      publishDiagnostic(onError, () => cleanupAbortText({uninstall_message, errors}, t()));
    }
    if (!report.aborted || report.deleted || report.delayed || report.partial_removal) {
      const completed = !report.aborted && report.failed && !report.partial_removal
        ? completedScopeKeys(picked, report) : null;
      if (!completed) {
        // A new scan retires the old retry authority. The report stays readable.
        setResult(null);
        await runScan(true);
      } else if (completed.size) {
        setItems(rows => rows?.filter(row => !completed.has(cleanupItemKey(row))) ?? null);
        setSelected(keys => new Set([...keys].filter(key => !completed.has(key))));
        setLastScanCount(count => count === null ? null : Math.max(0, count - completed.size));
      }
    }
    return cleanupAccomplishedSomething(report);
  }, [slot, receipt, buildApp, cleanupSource, onError, onLastReport, runScan, channel,
      nextScanRound, isCurrentScanRound, setCleaning, setCleanupError, setResult]);

  const cleanSelected = async () => {
    if (!items || selected.size === 0 || busy) return;
    const picked = chosenItems(items, selected);
    if (!picked.length) return;
    const riskNote = formatRiskNote(buildCleanupRiskBits(picked, L), L.riskNoteTitle);
    const target = picked.length === 1 ? picked[0]!.path.split(/[\\/]/).filter(Boolean).slice(-2).join("\\") : "";
    const size = plan.knownKb > 0
      ? (plan.unknown || picked.some(it=>it.size_capped) ? "≥ " : "") + formatSize(plan.knownKb) : "";
    const summary = [L.cleanupConfirmOptionalBackup(picked.length, false), size,
      riskTierLabel(maxRiskOf(picked), L)].filter(Boolean).join(" · ");
    const attempt = writes.begin();
    if (!attempt) return;
    const revision = scopeRevision.current;
    const round = nextScanRound();
    try {
      const { ok, checked } = await requestConfirmEx({
        signal: attempt.signal,
        title: cleanupSource === "toolcache" ? L.cacheOnlyTitle : L.cleanup,
        message: [target, summary, cleanupSource === "toolcache" && L.cacheOnly].filter(Boolean).join("\n") + riskNote,
        targets: picked.map(item => item.path),
        confirmLabel: L.cleanup,
        danger: true,
        checkbox: { label: L.confirmBackupBeforeCleanup, defaultChecked: false, status: L.cleanupBackupStatus },
      });
      if (!ok || !isCurrentScanRound(round) || !attempt.dispatch()) return;
      await runCleanup({picked, backup: checked, revision});
    } finally {
      attempt.finish();
    }
  };

  const retryFailed = async (paths: string[]) => {
    // Never borrow a later selection's items, options or scan revision.
    if (!outcome || outcome.report.aborted) return;
    const byPath = new Map(outcome.scope.picked.map(it => [it.path, it]));
    const picked = paths.map((path) => byPath.get(path)).filter((it): it is CleanupItem => !!it && canSelectCleanup(it));
    if (picked.length === 0) {
      toast.info(L.cleanupRetryNothing, { channel });
      return;
    }
    const done = await runCleanup({...outcome.scope, picked}, true);
    if (done) toast.success(t().cleanupRetriedDone(picked.length), { channel, ttl: 2500 });
  };

  /** Bucket headers use the same localized bucket names as the report view. */
  const groupLabel = (bucket: string) => {
    if (!bucket) return L.linkedOther;
    // the installer panel's two groups used to repeat the panel title.
    if (cleanupSource === "installer") {
      if (bucket === "updater_cache") return L.scanEvidenceLabel("updater_cache", "");
      if (bucket === "download_pkg") return L.scanEvidenceLabel("installer_package", "");
    }
    const text = backendText(bucket, "scan");
    return text === L.backendDetailUnavailable ? bucket : text;
  };

  /**
   * the row reason was written for an installed app. In these
   * panels "belongs to the software" or "suspected leftover of the software"
   * names an app that does not exist; say what the category is instead.
   */
  const reasonLine = (it: CleanupItem) => {
    if (it.bucket === "updater_cache") return L.reasonUpdaterCache;
    if (
      it.confidence === "confirmed" &&
      (it.bucket === "dev" || it.bucket === "game" || it.bucket === "browser")
    ) {
      return backendText(it.bucket, "scan");
    }
    return leftoverReasonLine(it, L);
  };

  const copyPath = (path: string) => {
    if (!navigator.clipboard) return;
    void navigator.clipboard.writeText(path).then(
      () => toast.success(t().pathCopied),
      () => toast.error(t().pathCopyFailed),
    );
  };

  return (
    <section className="scope-results"
      data-scan-state={scanning ? "pending" : failure ?? (items === null ? "unknown"
        : incompleteScope(coverage) ? "partial" : "complete")}
      style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }}>
      <ToolPageHeader tool={cleanupSource === "installer" ? "installers" : "toolcache"}
        title={title} titleRef={titleRef} back={<BackButton onClick={onClose} />} art="cache"
        headline={cleanupSource === "installer" ? L.spaceInstallerHint : L.spaceCacheHint}
        hint={summaryText || hint}>
        {!busy && lastScanCount !== null && <span style={css.muted}>{L.orphanJustScanned} · {lastScanCount}</span>}
        {hint && summaryText && <details className="tool-scope"><summary>{L.introScope}</summary>{hint}</details>}
        <button ref={scanButton} style={css.btnGhost} disabled={busy}
          onClick={event => { moveReloadFocus(event,titleRef.current); void runScan(); }}>{L.scanStart}</button>
      </ToolPageHeader>
      {cleanupSource==="toolcache" && <SpaceReview/>}
      <div className="remova-tool-selection">
        {manualChoice && items && <span style={css.muted}>{L.scopeCheckNext}</span>}
        <div className="remova-tool-actions">
          <button
            style={{ ...css.btnGhost, height: 30 }}
            disabled={busy || !items?.some(defaultSelectable)}
            title={L.cleanupLowRisk}
            onClick={() => setSelected(previous =>
              new Set([...previous, ...(items ?? []).filter(defaultSelectable).map(cleanupItemKey)]))}
          >
            {L.cleanupLowRisk}
          </button>
          <button
            style={{ ...css.btnGhost, height: 30 }}
            disabled={busy || selected.size === 0}
            onClick={event => { moveReloadFocus(event,scanButton.current); setSelected(new Set()); }}
          >
            {L.clearSelection}
          </button>
          <button
            style={{ ...css.btnDanger, height: 30 }}
            disabled={busy || selected.size === 0}
            onClick={() => void cleanSelected()}
          >
            {L.cleanup} ({selected.size})
          </button>
        </div>
      </div>
      {cleanupStatus && (
        <div style={{ background: "var(--surface-2)", border: "1px solid var(--border)",
          borderRadius: 10, marginBottom: 8, padding: "8px 12px", overflowWrap: "anywhere" }}>
          <strong>{cleanupStatus}</strong>
          {!cleaning && result?.aborted && <div>{cleanupAbortText(result, L)}</div>}
        </div>
      )}
      {/* Announce cleanup immediately and coalesce changing scan summaries. */}
      <div
        role="status"
        aria-live="polite"
        aria-atomic="true"
        style={{
          position: "absolute",
          width: 1,
          height: 1,
          margin: -1,
          padding: 0,
          overflow: "hidden",
          clip: "rect(0 0 0 0)",
          whiteSpace: "nowrap",
          border: 0,
        }}
      >
        {cleaning ? L.regenCleaning : announcedSummary}
      </div>
      {/* an omitted count is the only honest way to show a capped list. */}
      {omitted > 0 && (
        <div style={{ ...css.muted, marginTop: 4, fontSize: 12 }}>{L.scanOmitted(omitted)}</div>
      )}
      {/* "could not read these roots" is a different fact from "found nothing". */}
      {unverified > 0 && (
        <div role="note" style={{ ...css.muted, marginTop: 4, fontSize: 12 }}>{L.scopeUnverified(unverified)}</div>
      )}
      {degraded.length > 0 && (
        <details style={{ ...css.muted, marginTop: 4, fontSize: 12 }}>
          <summary style={{cursor:"pointer"}}>{degraded.every(root => root.startsWith("empty_shells_skipped:"))
            ? L.skippedEmptyFolders : L.scanDegradedHint}</summary>
          <ul style={{ margin: "2px 0 0", paddingLeft: 18 }}>
            {degraded.map((root) => <li key={root}>{degradedText(root)}</li>)}
          </ul>
        </details>
      )}
      <LeftoverSummaryBar summary={summary} scanning={scanning} />
      <ScanProgressBar progress={progress} onCancel={cancel} stages={cleanupSource === "installer"
        ? ["preparing", "files", "caches", "sizes", "finalizing"]
        : ["preparing", "files", "sizes", "finalizing"]} />
      <VirtualList
        items={rows}
        height="min(320px, 40vh)"
        estimateSize={44}
        listRole
        ariaLabel={title}
        keyOf={rowKey}
        rowRole={(row) => (row.kind === "header" ? "presentation" : "listitem")}
        renderItem={(row) => row.kind === "header" ? (
          <div style={{ ...css.muted, fontSize: 11, fontWeight: 650, padding: "8px 4px 2px", letterSpacing: 0.3 }}>
            {groupLabel(row.bucket)} · {row.count}
          </div>
        ) : (
          <div
            style={{
              display: "flex",
              gap: 8,
              alignItems: "flex-start",
              padding: "6px 4px",
              borderBottom: "1px solid var(--border)",
            }}
          >
          <label
            style={{
              display: "flex",
              gap: 8,
              alignItems: "flex-start",
              flex: 1,
              minWidth: 0,
              cursor: "pointer",
            }}
          >
            <input
              type="checkbox"
              disabled={busy || !canSelectCleanup(row.item)}
              checked={canSelectCleanup(row.item) && selected.has(cleanupItemKey(row.item))}
              onChange={(e) => {
                setSelected((prev) => {
                  const n = new Set(prev);
                  if (e.target.checked) n.add(cleanupItemKey(row.item));
                  else n.delete(cleanupItemKey(row.item));
                  return n;
                });
              }}
            />
            <LocalItemIcon path={row.item.path} kind={row.item.kind} size={18} />
            <span style={{ minWidth: 0, flex: 1 }}>
              <div className="ell" style={{ fontFamily: "var(--mono)", fontSize: 12.5, whiteSpace: "pre" }} title={row.item.path}>
                {row.item.path}
              </div>
              <div style={{ ...css.muted, fontSize: 11 }}>
                {cleanupSource === "installer" && <span>{L.lastModified} {modifiedTime(row.item, L.unknownField)} · </span>}
                {!scopeBlock(row.item) && (canSelectCleanup(row.item) ? reasonLine(row.item) : leftoverReasonLine(row.item, L))}
                {scopeBlock(row.item) ? backendText(scopeBlock(row.item)!, "scan") : row.item.reason ? ` · ${backendText(row.item.reason, "scan")}` : ""}
                {row.item.size_kb != null
                  ? ` · ${row.item.size_capped ? "≥ " : ""}${formatSize(row.item.size_kb)}`
                  : " · —"}
              </div>
              {!scopeBlock(row.item) && <div style={{ fontSize: 10.5, marginTop: 1 }}>
                <span
                  style={{
                    color: row.item.risk === "high" ? "var(--danger-text)" : row.item.risk === "medium" ? "var(--warn-text)" : "var(--ok-text)",
                  }}
                >
                  {row.item.risk === "high" ? L.riskHigh : row.item.risk === "medium" ? L.riskMedium : L.low}
                </span>
                {" · "}
                <span style={css.muted}>
                  {row.item.confidence === "confirmed" ? L.confirmed : L.suspected}
                </span>
              </div>}
            </span>
          </label>
          {scopeBlock(row.item) && <button type="button" style={css.btnGhost} disabled={busy}
            title={L.scopeCheckHint} onClick={event => { moveReloadFocus(event,titleRef.current); void runScan(false, true); }}>{L.scopeCheckAgain}</button>}
          <button
            type="button"
            style={{ ...css.btnGhost, height: 26, padding: "0 8px", flexShrink: 0, alignSelf: "flex-start" }}
            aria-label={items && items.length > 1 ? L.openLocation + " · " + locationLabel(row.item.path, row.index) : undefined}
            onClick={() => void open(row.item.path)}
          >
            {L.openLocation}
          </button>
          <button
            type="button"
            style={{ ...css.btnGhost, height: 26, padding: "0 8px", flexShrink: 0, alignSelf: "flex-start" }}
            aria-label={`${L.copyPath}: ${locationLabel(row.item.path, row.index)}`}
            onClick={() => copyPath(row.item.path)}
          >
            {L.copyPath}
          </button>
          </div>
        )}
        empty={
          items === null
            ? <div style={css.muted}>{cleaning ? null : scanError ?? L.scanEstimatingItems}</div>
            : <ToolEmpty>{incompleteScope(coverage) ? L.scopePartialEmpty : L.scanEmptyNone}</ToolEmpty>
        }
      />
      {/* the toast is gone in seconds; the per-item outcome stays put. */}
      {result && <ResultReview report={result} />}
      {result && !!result.item_details.length && (
        <CleanupResultDetails
          owner={result}
          items={result.item_details}
          title={L.cleanupResultTitle}
          onRetry={result.aborted || outcome?.report !== result ? undefined : (paths) => retryFailed(paths)}
          beginRetry={() => writes.begin()}
          retryBusy={busy}
        />
      )}
    </section>
  );
}
