import { space,volumeLabel } from "../lib/spaceMeter";
import { SpaceReview } from "./SpaceReview";
import { ActionResult, actionResults } from "./ActionResult";
import { ToolPageHeader, useToolReload } from "./ToolPage";
import { BackButton } from "./ui/BackButton";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { panelWrites, usePanelWrites } from "../hooks/usePanelWrites";
import { api } from "../lib/api";
import { t, formatSize, type Strings } from "../i18n";
import { cssStyles as css } from "../styles";
import { diagnosticReason, formatError } from "../lib/format";
import { backendErrorText } from "../lib/backendText";
import { cleanupItemReasonText } from "../lib/cleanupFeedback";
import { isKnownNonElevated, needsAdminRights, offerElevatedRestart } from "../lib/elevate";
import { toast } from "../lib/toast";
import { requestConfirmEx } from "../lib/confirm";
import { ToolGlyph } from "./ToolIcons";
import { LocalItemIcon } from "./AppIcon";
import { useRequestSeq } from "../hooks/useRequestSeq";
import type {
  ComponentStoreAnalysis,
  RegenerableScanResult,
  TriageClass,
  TriageEntry,
} from "../types";

const DEAD_LINKS_SHOWN = 50;

// Class names are status text, not links: only the delete/DISM classes keep a
// warning tint. Migration candidates used the accent color and read as
// clickable links even though they were static.
const TRIAGE_CLASS_TONE: Record<TriageClass, string> = {
  delete_regenerable: "var(--warn-ink)",
  via_dism: "var(--warn-ink)",
  migrate_candidate: "var(--muted)",
  leave: "var(--muted)",
  show_only: "var(--muted)",
};

/** Explicit per-class label lookup — no dynamic key indexing on the strings. */
function triageClassLabel(L: ReturnType<typeof t>, cls: TriageClass): string {
  switch (cls) {
    case "delete_regenerable":
      return L.triageClassDelete;
    case "via_dism":
      return L.triageClassViaDism;
    case "migrate_candidate":
      return L.triageClassMigrate;
    case "leave":
      return L.triageClassLeave;
    case "show_only":
      return L.triageClassShowOnly;
  }
}

function triageReasonText(L: ReturnType<typeof t>, reason: string): string {
  const map: Record<string, string> = {
    win_update_download: L.triageReasonWinUpdateDownload,
    cbs_temp: L.triageReasonCbsTemp,
    win_temp: L.triageReasonWinTemp,
    crash_dumps: L.triageReasonCrashDumps,
    winsxs_dism_only: L.triageReasonWinsxs,
    installer_source_cache: L.triageReasonInstallerCache,
    system_tree: L.triageReasonSystemTree,
    wer_reports: L.triageReasonWer,
    program_body: L.triageReasonProgramBody,
    programdata_app: L.triageReasonProgramdataApp,
    user_temp: L.triageReasonUserTemp,
    shader_cache: L.triageReasonShaderCache,
    app_data: L.triageReasonAppData,
    user_data: L.triageReasonUserData,
    system_swap_file: L.triageReasonSwapFile,
  };
  return map[reason] ?? reason;
}

function gb(n: number): string {
  return `${n.toFixed(1)} GB`;
}

/** Parent folder of a path — dead junctions can only be shown from there. */
function parentPath(path: string): string {
  const trimmed = path.replace(/[\\/]+$/, "");
  const cut = Math.max(trimmed.lastIndexOf("\\"), trimmed.lastIndexOf("/"));
  return cut > 0 ? trimmed.slice(0, cut) : trimmed;
}

type OverviewTab = "overview" | "cleanup" | "components";

const cacheWrites = panelWrites<{before:number; scope:string}>();
const cleanupResults = actionResults();

// A panel can close while its Windows reads are still running. Reopening
// subscribes to the same reads, and later refreshes start fresh ones.
function sharePendingScan<T>(scan: () => Promise<T>) {
  let pending: Promise<T> | undefined;
  let revision = "";
  const generation=()=>cacheWrites.revision()+":"+space.revision();
  const run = () => {
    const current = generation();
    if (pending && revision === current) return pending;
    revision = current;
    const request = Promise.resolve(scan()).finally(() => {
      if (pending === request) pending = undefined;
    });
    pending = request;
    return request;
  };
  return Object.assign(run, { pending: () => revision===generation()?pending:undefined });
}

const scanVolumes = sharePendingScan(api.listLocalDrives);
const scanJunctions = sharePendingScan(api.junctionLedger);
const scanDirectories = sharePendingScan(api.spaceTriage);
const scanCaches = sharePendingScan(api.regenerableLayouts);
const scanComponentStore = sharePendingScan(api.analyzeComponentStore);

// Store the native diagnostic only. Both the scan banners and component
// report are rendered again when the user changes the interface language.
function componentFailure(reason: string) {
  const L = t();
  if (reason === "dism:timeout") return L.diskOverviewDismTimeout;
  if (reason === "dism:output_limit") return L.diskOverviewDismOutputLimit;
  return formatError(reason);
}

function useDiskScan<T>(scan: (() => Promise<T>) | null) {
  const [state, setState] = useState<{ data: T | null; pending: boolean; error: string | null }>({
    data: null, pending: scan !== null, error: null,
  });
  const { next, isCurrent, invalidate } = useRequestSeq();
  const revision = useSyncExternalStore(cacheWrites.subscribe, cacheWrites.revision);
  const disk = useSyncExternalStore(space.subscribe,space.revision);
  const reload = useCallback(async () => {
    if (!scan) return;
    if (disk!==space.revision() || revision!==cacheWrites.revision()) return;
    // The IPC can finish before the panel disposes its selection. Only the
    // last notification may start a scan for that dispatch.
    const dispatched=cacheWrites.snapshot().progress;
    if (space.paused() || (dispatched && dispatched.before!==disk)) {
      setState({data:null,pending:!space.get().unresolved,error:null});
      return;
    }
    const id = next();
    setState({ data: null, pending: true, error: null });
    try {
      const data = await scan();
      if (revision === cacheWrites.revision() && disk === space.revision() && isCurrent(id)) setState({ data, pending: false, error: null });
    } catch (error) {
      if (revision === cacheWrites.revision() && disk === space.revision() && isCurrent(id)) setState({ data: null, pending: false, error: diagnosticReason(error) });
    }
  }, [isCurrent, next, scan, revision,disk]);
  useEffect(() => {
    void reload();
    return invalidate;
  }, [invalidate, reload]);
  if(scan && space.get().unresolved) return {data:null,pending:false,error:t().vendorUnavailable,reload};
  return { ...state, error: state.error === null ? null : formatError(state.error), reload };
}

const targetedScans = new Map<string, Promise<RegenerableScanResult>>();

function scanCachePath(path: string, probe: boolean) {
  const key = JSON.stringify([path, probe, cacheWrites.revision(),space.revision()]);
  const pending = targetedScans.get(key);
  if (pending) return pending;
  const request = (probe ? api.regenerableLayouts(path, true) : api.regenerableLayouts(path))
    .finally(() => targetedScans.delete(key));
  targetedScans.set(key, request);
  return request;
}

function useRegenerableScan(path?: string, probe = false) {
  const scan = useCallback(() => path === undefined ? scanCaches() : scanCachePath(path, probe), [path, probe]);
  return useDiskScan(scan);
}

export function RegenerableCacheHint({ path, onOpen }: {
  path: string;
  onOpen: (path: string, opener: HTMLButtonElement) => void;
}) {
  const L = t();
  const scan = useRegenerableScan(path, true);
  const item = scan.data?.items.find(item => item.path === (scan.data?.resolved_path ?? path));
  if (space.get().unresolved) return <p role="status" className="remova-tool-note">{L.vendorUnavailable}</p>;
  if (scan.pending) return <p role="status" className="remova-tool-note">{L.diskRadarCacheChecking}</p>;
  if (scan.error || scan.data?.unverified) return <p className="remova-tool-note">
    <span role="status">{L.diskRadarCacheCheckFailed}</span>{" "}
    <button type="button" style={css.btnGhost} onClick={() => void scan.reload()}>{L.retry}</button>
  </p>;
  if (!item) return <p className="remova-tool-note">{L.diskRadarCacheUnavailable}</p>;
  if (!item.deletable) return <p className="remova-tool-note">{
    item.block_reason === "servicing_busy" ? L.regenBlockServicing : L.diskRadarCacheUnavailable
  }</p>;
  return <button type="button" style={css.btnGhost}
    onClick={event => onOpen(item.path, event.currentTarget)}>{L.diskRadarCacheOpen}</button>;
}

/** One row of the merged action list: triage classification + its delete gate. */
type CleanupRow = {
  path: string;
  cls: TriageClass;
  reason: string;
  sizeKb: number | null;
  regen: RegenerableScanResult["items"][number] | null;
};

/** Cleanable first, then blocked deletes, migration candidates, the rest. */
function cleanupRank(row: CleanupRow): number {
  if (row.cls === "delete_regenerable") return row.regen?.deletable ? 0 : 1;
  if (row.cls === "migrate_candidate") return 2;
  if (row.cls === "via_dism") return 3;
  return 4;
}

function cleanupSizeKb(row: CleanupRow): number {
  return row.regen?.size_kb ?? row.sizeKb ?? 0;
}

/**
 * Read-only disk-space overview: system volume shape, the junction ledger
 * (dead links called out — they also explain "why is this folder huge or
 * empty"), and an on-demand DISM component-store analysis. Cleaning lives in
 * the regenerable section; migration candidates hand off to the migration
 * tool instead of pretending to move anything here.
 */
export function DiskOverviewPanel({
  onClose,
  onMigrate,
  focusCachePath,
  initialCleanup,
  active = true,
  onCacheBusy,
}: {
  onClose: () => void;
  onMigrate?: (path: string) => void;
  focusCachePath?: string;
  initialCleanup?: boolean;
  active?: boolean;
  onCacheBusy?: (busy: boolean) => void;
}) {
  const L = t();
  const focused = focusCachePath !== undefined;
  const cacheOnly = focused || Boolean(initialCleanup);
  const [tab, setTab] = useState<OverviewTab>(cacheOnly ? "cleanup" : "overview");
  const paused = useSyncExternalStore(space.subscribe,space.paused);
  const unconfirmed=useSyncExternalStore(space.subscribe,space.get).unresolved;
  const volumeScan = useDiskScan(cacheOnly ? null : scanVolumes);
  const junctionScan = useDiskScan(cacheOnly ? null : scanJunctions);
  const triageScan = useDiskScan(cacheOnly ? null : scanDirectories);
  const regenScan = useRegenerableScan(focusCachePath);
  const drives = volumeScan.data;
  const junction = junctionScan.data;
  const triage = triageScan.data;
  const cacheItems = regenScan.data?.items.filter(item => !focused || item.path === focusCachePath) ?? [];
  const unverified = regenScan.data?.unverified ?? 0;
  const [picked, setPicked] = useState<{ scan: RegenerableScanResult | null; paths: Set<string> }>();
  // A path which reappears in a later scan may name a different object.
  const regenSel = picked && picked.scan === regenScan.data ? picked.paths : new Set<string>();
  const setRegenSel = (paths: Set<string>) => setPicked({ scan: regenScan.data, paths });
  const { next: beginReview, isCurrent: stillReviewing, invalidate: endReview } = useRequestSeq();
  const writes = usePanelWrites(cacheWrites, JSON.stringify([focusCachePath, cacheOnly, tab, active]));
  const {retire} = writes;
  useLayoutEffect(() => () => {
    endReview();
    retire();
  }, [endReview, regenScan.data, retire]);
  const regenBusy = writes.busy;
  const resultScope = JSON.stringify([focusCachePath, cacheOnly]);
  // Keep the receipt while switching tabs, even while ActionResult is unmounted.
  useSyncExternalStore(cleanupResults.subscribe, cleanupResults.read);
  // Row selection, bulk selection and dispatch share the same snapshot.
  const {heading,reload}=useToolReload(()=>{
    setRegenSel(new Set());
    return regenScan.reload();
  });
  const selectionLocked = paused || !active || tab !== "cleanup" || regenBusy || regenScan.pending;
  const [dismChecking, setDismChecking] = useState(false);
  const [dismBusy, setDismBusy] = useState(() => Boolean(scanComponentStore.pending()));
  const [dism, setDism] = useState<ComponentStoreAnalysis | null>(null);
  /** Reason the latest analysis failed; keeps the result area honest. */
  const [dismError, setDismError] = useState<string | null>(null);
  const { next: nextDism, isCurrent: isCurrentDism, invalidate: invalidateDism } = useRequestSeq();

  useLayoutEffect(()=>{
    if(!paused)return;
    invalidateDism();
    setDism(null);
    setDismError(null);
    setDismBusy(false);
    setDismChecking(false);
  },[paused,invalidateDism]);

  const cacheScan = { ...regenScan, label: L.diskOverviewStepCaches };
  const scans = cacheOnly ? [cacheScan] : [
    { ...volumeScan, label: L.diskOverviewStepVolume },
    { ...junctionScan, label: L.diskOverviewStepJunctions },
    { ...triageScan, label: L.diskOverviewStepDirectories },
    cacheScan,
  ];
  const failed = scans.filter(scan => scan.error);
  const pending = scans.filter(scan => scan.pending);
  const cleanupPending = (!cacheOnly && triageScan.pending) || regenScan.pending;
  const incomplete = unverified > 0 || regenScan.data?.omitted || junction?.omitted ||
    junction?.degraded_roots.length || triage?.truncated || triage?.anchor_budget_exhausted;
  const scanState = pending.length || regenBusy || dismBusy || dismChecking ? "pending"
    : failed.length || dismError !== null ? "failed" : scans.some(scan => !scan.data) ? "unknown"
    : incomplete ? "partial" : "complete";

  // Keep a dispatched read joinable across visits. A permission dialog,
  // however, belongs only to the visit that requested the analysis.
  const visit = useRef<AbortController | null>(null);
  useLayoutEffect(() => {
    if (!active || cacheOnly || tab !== "components") {
      setDismChecking(false);
      return;
    }
    const controller = new AbortController();
    visit.current = controller;
    return () => {
      visit.current = null;
      controller.abort();
    };
  }, [active, cacheOnly, tab]);

  const receiveDism = useCallback(async (request?: Promise<ComponentStoreAnalysis>, signal?: AbortSignal) => {
    if(space.paused())return;
    const disk=space.revision();
    const id = nextDism();
    try {
      if (!request) {
        const needsRestart = await isKnownNonElevated();
        if (!isCurrentDism(id) || !signal || signal.aborted || disk!==space.revision()) return;
        if (needsRestart) {
          await offerElevatedRestart(t().diskOverviewElevateHint, signal);
          return;
        }
        setDismChecking(false);
        setDismBusy(true);
        request = scanComponentStore();
      }
      // A new analysis supersedes the previous answer: while it runs and if it
      // fails, the old sizes and verdict must not read as the current result.
      if (isCurrentDism(id)) {
        setDism(null);
        setDismError(null);
      }
      const result = await request;
      if (isCurrentDism(id) && disk===space.revision()) setDism(result);
    } catch (e) {
      if (!isCurrentDism(id)) return;
      const strings = t();
      if (needsAdminRights(e)) {
        if (signal && !signal.aborted) {
          await offerElevatedRestart(strings.diskOverviewElevateHint, signal);
        } else {
          setDismError(diagnosticReason(e));
        }
      } else {
        const raw = diagnosticReason(e);
        setDismError(raw);
        toast.error(componentFailure(raw));
      }
    } finally {
      if (isCurrentDism(id)) {
        setDismChecking(false);
        setDismBusy(false);
      }
    }
  }, [isCurrentDism, nextDism]);

  useEffect(() => {
    if (cacheOnly) return;
    const pendingRequest = scanComponentStore.pending();
    if (pendingRequest) void receiveDism(pendingRequest);
    return invalidateDism;
  }, [cacheOnly, invalidateDism, receiveDism]);

  const runDism = () => {
    if (space.paused() || dismChecking || dismBusy || !visit.current) return;
    setDismChecking(true);
    void receiveDism(undefined, visit.current.signal);
  };

  const toggleRegen = (path: string) => {
    if (selectionLocked) return;
    const next = new Set(regenSel);
    if (!next.delete(path)) next.add(path);
    setRegenSel(next);
  };

  const reveal = (path: string) => {
    void api.openPath(path).catch((e) => toast.error(formatError(e)));
  };

  const deletableItems = cacheItems.filter((i) => i.deletable);
  const allSelected = deletableItems.length > 0 && deletableItems.every((i) => regenSel.has(i.path));

  // Merge the triage rows with their cache cleanup gates, keeping cache
  // layouts even when the triage scan did not list them.
  const triageEntries = cacheOnly ? [] : triage?.entries ?? [];
  const rows: CleanupRow[] = [
    ...triageEntries.map((e: TriageEntry) => ({
      path: e.path,
      cls: e.class,
      reason: e.reason,
      sizeKb: e.size_kb,
      regen: cacheItems.find((i) => i.path.toLowerCase() === e.path.toLowerCase()) ?? null,
    })),
    ...cacheItems
      .filter(
        (i) => !triageEntries.some((e) => e.path.toLowerCase() === i.path.toLowerCase()),
      )
      .map((i): CleanupRow => ({
        path: i.path,
        cls: "delete_regenerable",
        reason: i.reason,
        sizeKb: i.size_kb,
        regen: i,
      })),
  ];
  const migrateCount = rows.filter((r) => r.cls === "migrate_candidate").length;
  const actionableCount = deletableItems.length + migrateCount;
  const brokenLinks = junction?.entries.filter(entry => !entry.reachable).length ?? 0;
  const knownLinks = junction && !junction.omitted && !junction.degraded_roots.length;
  // Server order is size-only; the user needs the checkable rows first.
  rows.sort(
    (a, b) => cleanupRank(a) - cleanupRank(b) || cleanupSizeKb(b) - cleanupSizeKb(a),
  );

  const cleanRegen = async (chosenPaths?: string[]) => {
    const requested = chosenPaths ?? [...regenSel];
    const selected = deletableItems.filter(item => requested.includes(item.path));
    const chosen = selected.map(item => item.path);
    if (!chosen.length || selectionLocked) return;
    const stamp = regenScan.data?.rules_stamp;
    if (!stamp) { toast.error(L.inventoryRules); return; }
    const totalKb = selected.reduce((sum, item) => sum + item.size_kb, 0);
    const operation = writes.begin(onCacheBusy);
    if (!operation) return;
    const review = beginReview();
    let showResult: ReturnType<typeof cleanupResults.begin> | undefined;
    try {
      // Fail early for an unreadable store. The native writer still checks
      // the scan stamp and current rules independently at disposition time.
      try {
        await api.loadIgnore();
      } catch {
        if (!operation.signal.aborted && stillReviewing(review)) toast.error(t().inventoryRules);
        return;
      }
      if (operation.signal.aborted || !stillReviewing(review)) return;
      const prompt = t();
      const size = totalKb === 0 ? "0 KB" : formatSize(totalKb);
      const confirmation = selected.some(item => item.size_capped)
        ? prompt.regenCleanConfirmFloor(chosen.length, totalKb ? size : null)
        : prompt.regenCleanConfirm(chosen.length, size);
      const { ok } = await requestConfirmEx({
        signal: operation.signal,
        title: prompt.regenTitle,
        message: focused ? `${confirmation}\n\n${chosen[0]}` : confirmation,
        targets: chosen,
        confirmLabel: prompt.regenClean,
        danger: true,
      });
      if (!ok || !stillReviewing(review) || !operation.dispatch({before:space.revision(), scope:resultScope})) return;
      cleanupResults.show(null, resultScope);
      showResult = cleanupResults.begin(resultScope);
      // The writer consumes the scan even if the operation fails. Never
      // retry or transfer the old selection to a fresh scan.
      setRegenSel(new Set());
      const report = await api.deleteRegenerableLayouts(chosen, stamp);
      const describe = (labels: Strings) => {
        const cleaned = report.cleaned.length;
        const skipped = report.skipped.length;
        const summary = report.reclaimed_kb === null ? labels.regenReclaimedUnknown(cleaned)
          : cleaned ? labels.regenDone(cleaned, formatSize(report.reclaimed_kb)) : skipped ? "" : labels.cleanupNothingRemoved(0);
        const message = [summary, skipped ? labels.regenSkipped(skipped) : ""].filter(Boolean).join(" · ") +
          volumeLabel(report.volume_changes);
        const detail = report.skipped.map(({ path, message: cause }) => {
          const reason = cause === "servicing_busy" ? labels.regenBlockServicing : cleanupItemReasonText(cause, labels);
          return `${path} · ${reason === labels.backendDetailUnavailable ? cause : reason}`;
        }).join("\n");
        return { subject: labels.regenTitle, message, detail, error: skipped > 0 };
      };
      showResult(describe);
      const { message, detail, error } = describe(t());
      if (error) toast.error(message, { detail });
      else if (report.reclaimed_kb === null || !report.cleaned.length) toast.info(message);
      else toast.success(message);
    } catch (e) {
      const reason = diagnosticReason(e);
      const message = () => backendErrorText(formatError(reason));
      showResult?.(labels => ({ subject: labels.regenTitle, message: message(), error: true }));
      toast.error(message());
    } finally {
      // The native scan is consumed even on failure. Only mounted readers
      // refresh, and they cannot join an earlier pending scan.
      operation.finish();
    }
  };

  const system = drives?.find((d) => d.is_system);
  const dead = junction?.entries.filter((e) => !e.reachable) ?? [];
  const tabs: { id: OverviewTab; label: string }[] = [
    { id: "overview", label: L.diskOverviewTabOverview },
    { id: "cleanup", label: L.diskOverviewTabCleanup },
    { id: "components", label: L.diskOverviewTabComponents },
  ];
  const iconBtn = {
    ...css.btnGhost,
    width: 26,
    height: 24,
    padding: 0,
    display: "inline-flex",
    alignItems: "center",
    justifyContent: "center",
    flexShrink: 0,
  } as const;

  return (
    <section style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }} aria-label={cacheOnly ? L.regenTitle : L.diskOverviewTitle} data-scan-state={scanState}>
      {focused ? <>
        <code ref={heading} tabIndex={-1} style={{ overflowWrap: "anywhere" }}>{focusCachePath}</code>
        <p className="remova-tool-note">{L.diskRadarCachePreview}</p>
      </> : <ToolPageHeader tool="diskoverview" titleRef={heading} title={cacheOnly ? L.spaceRegen : L.diskOverviewTitle}
        headline={cacheOnly ? L.introRegen : L.introDisk}
        hint={cacheOnly ? L.introRegenHint : L.diskOverviewHint} art="drive"
        back={<BackButton onClick={onClose} />}>
        {cacheOnly && <button type="button" style={css.btnGhost} disabled={paused || regenBusy || regenScan.pending}
          onClick={reload}>{L.manageReload}</button>}
      </ToolPageHeader>}
      <SpaceReview start={!cacheOnly} path={focusCachePath}/>
      {cacheOnly && unconfirmed && <p role="status">{L.vendorUnavailable}</p>}

      {pending.length > 0 && (
        <div style={{ padding: "8px 10px", borderRadius: 8, background: "var(--surface-2)", marginBottom: 8 }}>
          <div style={{ display: "flex", justifyContent: "space-between", flexWrap: "wrap", gap: 6, fontWeight: 600 }}>
            <span>{L.diskOverviewProgressLabel}</span>
            <span>{L.diskOverviewProgressCount(scans.length - pending.length, scans.length)}</span>
          </div>
          <progress className="remova-scan-meter" aria-label={L.diskOverviewProgressLabel} value={scans.length - pending.length} max={scans.length} />
          <div role="status" style={{ ...css.muted, marginTop: 4 }}>{L.diskOverviewProgressPending(pending.map(scan => scan.label).join(" · "))}</div>
        </div>
      )}

      {unverified > 0 && <p role="alert" style={{color: "var(--warn-ink)"}}>
        {L.regenUnverified(unverified)}{" "}
        {(!cacheOnly || focused) && <button type="button" style={css.btnGhost} disabled={paused || regenBusy || regenScan.pending}
          onClick={reload}>{L.manageReload}</button>}
      </p>}
      {!unconfirmed && failed.length > 0 && (
        <div style={{ marginBottom: 8, display: "flex", flexWrap: "wrap", alignItems: "center", gap: 8 }}>
          <div role="alert" style={{ color: "var(--danger-text)" }}>
            {L.diskOverviewLoadFailed} · {failed.map(scan => `${scan.label} (${scan.error})`).join(" · ")}
          </div>
          <button type="button" style={css.btnGhost} onClick={() => void Promise.all(failed.map(scan => scan.reload()))}>
            {L.retry}
          </button>
        </div>
      )}

      {!cacheOnly && (knownLinks || brokenLinks > 0 || actionableCount > 0) && (
        <ul className="remova-disk-health" aria-label={L.diskOverviewTitle}>
          {(knownLinks || brokenLinks > 0) && <li>
            <strong data-action={brokenLinks > 0 || undefined}>
              {brokenLinks > 0 ? L.diskHealthReview : L.diskHealthNormal}
            </strong>
            <span>{brokenLinks > 0 ? L.diskHealthBroken(brokenLinks) : L.diskHealthNoBroken}</span>
          </li>}
          {actionableCount > 0 && <li>
            <strong data-action>{L.diskHealthAction}</strong>
            <span>{L.diskHealthActions(deletableItems.length, migrateCount)}</span>
          </li>}
        </ul>
      )}

      {!cacheOnly && <div
        role="tablist"
        aria-label={L.diskOverviewTitle}
        onKeyDown={(e) => {
          // WAI-ARIA tabs: arrow keys move between tabs, Home/End jump.
          const order: OverviewTab[] = ["overview", "cleanup", "components"];
          const at = order.indexOf(tab);
          let next: OverviewTab | null = null;
          if (e.key === "ArrowRight") next = order[(at + 1) % order.length] ?? null;
          else if (e.key === "ArrowLeft") next = order[(at + order.length - 1) % order.length] ?? null;
          else if (e.key === "Home") next = order[0] ?? null;
          else if (e.key === "End") next = order[order.length - 1] ?? null;
          if (next && next !== tab) {
            e.preventDefault();
            setTab(next);
            // WAI-ARIA tabs: the arrow keys move focus together with the
            // selection, or the reader keeps announcing the abandoned tab.
            document.getElementById(`disk-overview-tab-${next}`)?.focus();
          }
        }}
        style={{ display: "flex", gap: 4, borderBottom: "1px solid var(--border)", marginBottom: 10 }}
      >
        {tabs.map((item) => {
          const active = tab === item.id;
          return (
            <button
              key={item.id}
              id={`disk-overview-tab-${item.id}`}
              type="button"
              role="tab"
              aria-selected={active}
              aria-controls={`disk-overview-panel-${item.id}`}
              tabIndex={active ? 0 : -1}
              onClick={() => setTab(item.id)}
              style={{
                border: "none",
                borderBottom: active ? "2px solid var(--accent)" : "2px solid transparent",
                background: "transparent",
                color: active ? "var(--accent-text)" : "var(--muted)",
                padding: "6px 10px",
                fontSize: 13,
                fontWeight: active ? 650 : 500,
                cursor: "pointer",
              }}
            >
              {item.label}
            </button>
          );
        })}
      </div>}

      {tab === "overview" && (
        <div id="disk-overview-panel-overview" role="tabpanel" aria-labelledby="disk-overview-tab-overview" aria-label={L.diskOverviewTabOverview}>
          {drives && !system && <div style={css.muted}>{L.diskOverviewVolumeUnavailable}</div>}
          {system && (
            <div className="remova-volume-overview">
              {L.diskOverviewSystemVolume(
                system.letter,
                gb(system.total_gb - system.free_gb),
                gb(system.total_gb),
                gb(system.free_gb),
              )}
              {system.total_gb > 0 && system.free_gb >= 0 && system.free_gb <= system.total_gb &&
                <meter className="remova-scan-meter" aria-hidden min={0} max={system.total_gb} value={system.total_gb - system.free_gb} />}
            </div>
          )}

          {junction && (
            <div style={{ marginTop: 10 }}>
              <div style={{ fontWeight: 600, marginBottom: 4 }}>
                {L.diskOverviewJunctionSummary(junction.entries.length, dead.length)}
              </div>
              {junction.degraded_roots.length > 0 && (
                <div style={{ ...css.muted, fontSize: 12 }}>
                  {L.diskOverviewDegraded(junction.degraded_roots.join(", "))}
                </div>
              )}
              {dead.length > 0 && (
                <div
                  role="note"
                  style={{
                    marginTop: 6,
                    border: "1px solid var(--warn-ink)",
                    borderRadius: 8,
                    padding: "6px 10px",
                    fontSize: 12,
                  }}
                >
                  {dead.slice(0, DEAD_LINKS_SHOWN).map((e) => (
                    <div
                      key={e.path}
                      style={{ display: "flex", gap: 8, alignItems: "center" }}
                    >
                      <span
                        className="ell"
                        style={{ flex: 1, minWidth: 0, color: "var(--warn-ink)", whiteSpace: "pre" }}
                        title={L.diskOverviewDeadLink(e.path, e.target ?? "?")}
                      >
                        {L.diskOverviewDeadLink(e.path, e.target ?? "?")}
                      </span>
                      <button
                        type="button"
                        style={iconBtn}
                        aria-label={`${L.openLocation}: ${e.path}`}
                        title={L.openLocation}
                        onClick={() => reveal(parentPath(e.path))}
                      >
                        <ToolGlyph name="folder" />
                      </button>
                    </div>
                  ))}
                  {dead.length > DEAD_LINKS_SHOWN && (
                    <div style={css.muted}>{L.diskOverviewOmitted(dead.length - DEAD_LINKS_SHOWN)}</div>
                  )}
                </div>
              )}
              {junction.omitted > 0 && (
                <div style={{ ...css.muted, fontSize: 12, marginTop: 4 }}>
                  {L.diskOverviewJunctionPartial}
                </div>
              )}
            </div>
          )}

          {actionableCount > 0 && (
            <div style={{ marginTop: 12, display: "flex", justifyContent: "flex-end" }}>
              <button
                type="button"
                style={{ ...css.btn, height: 32, fontSize: 13 }}
                onClick={() => setTab("cleanup")}
              >
                {L.diskOverviewOpenActions(actionableCount)}
              </button>
            </div>
          )}

          <div style={{ ...css.muted, fontSize: 12, marginTop: 10 }}>{L.diskOverviewScopeNote}</div>
        </div>
      )}

      {tab === "cleanup" && (
        <div id={cacheOnly ? undefined : "disk-overview-panel-cleanup"} role={cacheOnly ? undefined : "tabpanel"}
          aria-labelledby={cacheOnly ? undefined : "disk-overview-tab-cleanup"}>
          {active && <ActionResult source={cleanupResults} scope={resultScope} returnTo={heading} />}
          {writes.progress?.scope === resultScope && <p role="status" className="remova-tool-note">{L.regenCleaning}</p>}
          {rows.length > 0 && !initialCleanup && <p className="remova-tool-note">{focused ? L.regenHint : L.triageHint}</p>}
          {triage?.anchor_budget_exhausted && (
            <p role="status" style={css.muted}>{L.triageAnchorBudgetExhausted}</p>
          )}
          {rows.length === 0 ? (
            unverified === 0 && !cleanupPending && !triageScan.error && !regenScan.error && !triage?.anchor_budget_exhausted &&
              <p role={focused ? "status" : undefined} style={css.muted}>{focused ? L.diskRadarCacheUnavailable : L.diskOverviewEmpty}</p>
          ) : (
            <>
              <div
                role="list"
                style={{
                  maxHeight: 360,
                  overflowY: "auto",
                  overflowX: "hidden",
                  border: "1px solid var(--border)",
                  borderRadius: 8,
                }}
              >
                {rows.map((row) => {
                  const label = triageClassLabel(L, row.cls);
                  const tone = TRIAGE_CLASS_TONE[row.cls];
                  const cleanable =
                    row.cls === "delete_regenerable" && row.regen?.deletable
                      ? row.regen
                      : null;
                  const blocked = row.regen?.block_reason === "servicing_busy";
                  const sizeKb = row.regen?.size_kb ?? row.sizeKb;
                  return (
                    <div
                      key={row.path}
                      role="listitem"
                      title={triageReasonText(L, row.reason)}
                      style={{
                        display: focused ? "flex" : "grid",
                        flexWrap: "wrap",
                        gridTemplateColumns: "18px 18px minmax(0, 1fr) 120px 72px 84px",
                        columnGap: 8,
                        padding: "5px 8px",
                        borderBottom: "1px solid var(--border)",
                        fontSize: 12,
                        alignItems: "center",
                      }}
                    >
                      {row.regen ? (
                        <input
                          type="checkbox"
                          aria-label={row.path}
                          checked={regenSel.has(row.regen.path)}
                          disabled={selectionLocked || !row.regen.deletable}
                          onChange={() => toggleRegen(row.regen!.path)}
                          style={{ margin: 0, justifySelf: "center" }}
                        />
                      ) : (
                        <span aria-hidden />
                      )}
                      <LocalItemIcon path={row.path} kind="dir" size={18} />
                      <span
                        className={focused ? undefined : "ell"}
                        style={{
                          minWidth: 0,
                          ...(focused ? { flex: "1 1 140px", overflowWrap: "anywhere" } : { whiteSpace: "pre" }),
                          color: row.regen && !row.regen.deletable ? "var(--muted)" : "var(--fg)",
                        }}
                      >
                        {focused ? triageReasonText(L, row.reason) : row.path}
                        {blocked && <span style={css.muted}> — {L.regenBlockServicing}</span>}
                      </span>
                      <span style={{ color: tone, whiteSpace: "nowrap", fontSize: 11.5 }}>{label}</span>
                      <span
                        style={{
                          ...css.mono,
                          textAlign: "right",
                          whiteSpace: "nowrap",
                        }}
                      >
                        {sizeKb === null ? "—" : row.regen?.size_capped
                          ? L.diskRadarCacheSizeFloor(sizeKb === 0 ? "0 KB" : formatSize(sizeKb))
                          : sizeKb === 0 ? "0 KB" : formatSize(sizeKb)}
                      </span>
                      <div
                        style={{
                          display: "flex",
                          gap: 6,
                          alignItems: "center",
                          justifyContent: "flex-end",
                        }}
                      >
                        {!focused && cleanable && (
                          <button
                            type="button"
                            style={{ ...css.btnGhost, height: 24, padding: "0 8px", fontSize: 11, flexShrink: 0, color: "var(--danger-text)" }}
                            aria-label={`${L.triageActionClean}: ${row.path}`}
                            disabled={selectionLocked}
                            onClick={() => void cleanRegen([cleanable.path])}
                          >
                            {L.triageActionClean}
                          </button>
                        )}
                        {row.cls === "migrate_candidate" && onMigrate && (
                          <button
                            type="button"
                            style={{ ...css.btnGhost, height: 24, padding: "0 8px", fontSize: 11, flexShrink: 0 }}
                            aria-label={`${L.triageActionMigrate}: ${row.path}`}
                            onClick={() => onMigrate(row.path)}
                          >
                            {L.triageActionMigrate}
                          </button>
                        )}
                        <button
                          type="button"
                          style={iconBtn}
                          aria-label={`${L.openLocation}: ${row.path}`}
                          title={L.openLocation}
                          onClick={() => reveal(row.path)}
                        >
                          <ToolGlyph name="folder" />
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
              {triage?.truncated && (
                <div style={{ ...css.muted, fontSize: 12, marginTop: 4 }}>
                  {L.triageTruncated}
                </div>
              )}
              {!focused && <details style={{ marginTop: 6 }}>
                <summary style={{ ...css.muted, fontSize: 12, cursor: "pointer" }}>
                  {L.diskOverviewCleanupRules}
                </summary>
                <div style={{ ...css.muted, fontSize: 12, marginTop: 4 }}>{L.regenHint}</div>
              </details>}
              <div style={{ display: "flex", gap: 8, marginTop: 8, justifyContent: "flex-end" }}>
                {!focused && <button
                  type="button"
                  style={{ ...css.btnGhost, height: 30 }}
                  aria-pressed={allSelected}
                  disabled={selectionLocked || deletableItems.length === 0}
                  onClick={() =>
                    setRegenSel(allSelected ? new Set() : new Set(deletableItems.map((i) => i.path)))
                  }
                >
                  {allSelected ? L.regenClearSelection : L.regenSelectAll}
                </button>}
                <button
                  type="button"
                  style={{
                    ...css.btn,
                    height: 30,
                    background: "var(--danger-text)",
                    color: "var(--surface)",
                    opacity: selectionLocked || regenSel.size === 0 ? 0.5 : 1,
                  }}
                  disabled={selectionLocked || regenSel.size === 0}
                  onClick={() => void cleanRegen()}
                >
                  {writes.progress?.scope === resultScope ? L.regenCleaning : L.regenClean}
                </button>
              </div>
            </>
          )}
        </div>
      )}

      {tab === "components" && (
        <div id="disk-overview-panel-components" role="tabpanel" aria-labelledby="disk-overview-tab-components" aria-label={L.diskOverviewTabComponents}>
          <div style={{ fontWeight: 600 }}>{L.diskOverviewWinSxs}</div>
          <div id="disk-overview-dism-hint" style={{ ...css.muted, fontSize: 12, margin: "4px 0 6px" }}>{L.diskOverviewWinSxsHint}</div>
          {dism && (
            <div role="status" style={{ marginBottom: 6 }}>
              {L.diskOverviewWinSxsResult(
                dism.actual_size_bytes !== null ? gb(dism.actual_size_bytes / 1024 ** 3) : "?",
                dism.explorer_size_bytes !== null ? gb(dism.explorer_size_bytes / 1024 ** 3) : "?",
                dism.cleanup_recommended === null ? L.diskOverviewRecommendedUnknown
                  : dism.cleanup_recommended ? L.diskOverviewRecommendedYes : L.diskOverviewRecommendedNo,
              )}
            </div>
          )}
          {dismError !== null && (
            <div role="alert" style={{ ...css.muted, marginBottom: 6, color: "var(--danger)" }}>
              {needsAdminRights(dismError) ? L.diskOverviewElevateHint : L.diskOverviewDismFailed(componentFailure(dismError))}
            </div>
          )}
          <p className="remova-tool-note">{L.diskOverviewWindowsCleanupGuide}</p>
          <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, flexWrap: "wrap", marginTop: 6 }}>
            <button type="button" style={css.btnGhost} onClick={() => {
              void api.openPath("https://learn.microsoft.com/windows-hardware/manufacture/desktop/clean-up-the-winsxs-folder?view=windows-11")
                .catch(error => toast.error(formatError(error)));
            }}>{L.diskOverviewOpenWindowsGuide}</button>
            <button
              type="button"
              style={{ ...css.btn, height: 32, opacity: dismChecking || dismBusy ? 0.5 : 1 }}
              disabled={paused || dismBusy}
              aria-disabled={dismChecking || undefined}
              aria-describedby="disk-overview-dism-hint"
              onClick={() => void runDism()}
            >
              {dismBusy ? L.diskOverviewAnalyzing : L.diskOverviewAnalyze}
            </button>
          </div>
        </div>
      )}
    </section>
  );
}
