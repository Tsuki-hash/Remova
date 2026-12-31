import { ActionResult, actionResults } from "./ActionResult";
import { ToolPageHeader, moveReloadFocus } from "./ToolPage";
import { ToolEmpty } from "./MoreToolCard";
import { BackButton } from "./ui/BackButton";
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { api } from "../lib/api";
import { t, formatSize } from "../i18n";
import { cssStyles as css } from "../styles";
import { diagnostic, useDiagnostic } from "../hooks/useDiagnostic";
import { formatError } from "../lib/format";
import { backendErrorText, NPM_BACKUP_FAILURE_PREFIX } from "../lib/backendText";
import { requestConfirmEx } from "../lib/confirm";
import { toast } from "../lib/toast";
import type { CliGlobalItem, CliGlobalScanResult, CliResidueEntry, CliResidueReport, ScanCompleteness } from "../types";
import { scanCoverage, LEGACY_SCAN } from "../lib/scopedScan";
import { ScanCompletenessNotice } from "./ScanCompletenessNotice";
import { useRequestSeq } from "../hooks/useRequestSeq";
import { scanCancelled, useAssociationScan } from "../hooks/useAssociationScan";

const results = actionResults();
const MANAGERS = ["npm", "pnpm", "yarn"] as const;
const packageMeasurements = new Map<string, {
  identity: string;
  request: ReturnType<typeof api.estimateCliGlobalSize>;
}>();

function packageIdentity({ manager, name, version, path, object_id }: CliGlobalItem) {
  return JSON.stringify([manager, name, version, path, object_id]);
}

type PackageActionLabel = "cliRemove" | "cliYarnBackupRemove" | "restore" | "cliYarnDiscard";
let activePackageAction: PackageActionLabel | null = null;
const packageActionListeners = new Set<() => void>();
const getPackageAction = () => activePackageAction;
function subscribePackageAction(listener: () => void) {
  packageActionListeners.add(listener);
  return () => { packageActionListeners.delete(listener); };
}
function setPackageAction(action: PackageActionLabel | null) {
  activePackageAction = action;
  for (const listener of packageActionListeners) listener();
}

function measurePackage(item: CliGlobalItem, isCurrent: () => boolean): Promise<Awaited<ReturnType<typeof api.estimateCliGlobalSize>> | undefined> {
  if (!isCurrent()) return Promise.resolve(undefined);
  const { path } = item;
  const identity = packageIdentity(item);
  const active = packageMeasurements.get(path);
  if (active) {
    if (active.identity === identity) return active.request;
    const retry = () => measurePackage(item, isCurrent);
    return active.request.then(retry, retry);
  }
  const request = api.estimateCliGlobalSize(path).finally(() => { packageMeasurements.delete(path); });
  packageMeasurements.set(path, { identity, request });
  return request;
}

function sizeLabel(kb: number, capped: boolean, unmeasured: string) {
  if (kb === 0) return capped ? unmeasured : "0 B";
  return `${capped ? "≥ " : ""}${formatSize(kb)}`;
}

/** The directory a manager's globals live in, derived from a listed row. */
function rootOf(item: CliGlobalItem): string {
  const parts = item.path.replace(/[\\/]+$/, "").split(/[\\/]/);
  if (item.manager === "pnpm") {
    parts.pop();
    return parts.join("\\");
  }
  // npm/yarn rows are <prefix>\node_modules\(<pkg> | <scope>\<pkg>).
  const nodeModules = parts.lastIndexOf("node_modules");
  if (nodeModules > 0) return parts.slice(0, nodeModules).join("\\");
  return parts.join("\\");
}

export function CliGlobalsPanel({ onClose }: { onClose: () => void }) {
  const L = t();
  const [result, setResult] = useState<CliGlobalScanResult | null>(null);
  const [loadError, setLoadError] = useDiagnostic();
  const [yarnError, setYarnError] = useDiagnostic();
  const [completeness, setCompleteness] = useState<ScanCompleteness>({
    status: "unknown",
    roots_scanned: 0,
    failed_roots: ["not_scanned"],
  });
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [manager, setManager] = useState<"all" | typeof MANAGERS[number]>("all");
  const showNpm = manager === "all" || manager === "npm";
  const showYarn = manager === "all" || manager === "yarn";
  const [busy, setBusy] = useState(false);
  const [measuring, setMeasuring] = useState<string | null>(null);
  const [inventoryLoading, setInventoryLoading] = useState(true);
  const inventoryRequest = useRef(0);
  const { runReadOnly: scanInventory, cancel: cancelInventory } = useAssociationScan();
  const [sizing, setSizing] = useState(false);
  const sizes = useRef<Promise<void> | null>(null);
  const stopSizing = async () => {
    const pending = sizes.current;
    if (pending) {
      // Let the native worker release its pinned package handles before a write.
      await cancelInventory().catch(() => {});
      await pending;
    }
  };
  const [measurement, setMeasurement] = useState<
    { name: string; phase: "pending" | "failed" } |
    { name: string; phase: "done"; kb: number; capped: boolean } | null
  >(null);
  const measurementNotice = !measurement ? "" : measurement.phase === "done"
    ? L.cliMeasurementDone(measurement.name, sizeLabel(measurement.kb, measurement.capped, L.cliSizeNotMeasured))
    : measurement.phase === "failed" ? L.cliMeasurementFailed(measurement.name) : L.cliMeasuringPackage(measurement.name);
  const activeMeasurement = useRef(false);
  const { next: nextMeasure, isCurrent: isCurrentMeasure, invalidate: invalidateMeasure } = useRequestSeq();
  const [residue, setResidue] = useState<CliResidueReport | null>(null);
  const [residueFailed, setResidueFailed] = useState(false);
  const [residueLoading, setResidueLoading] = useState(false);
  const { next: nextResidue, isCurrent: isCurrentResidue, invalidate: invalidateResidue } = useRequestSeq();
  const residueStatus = useRef<HTMLParagraphElement>(null);
  const residueRetry = useRef<HTMLButtonElement>(null);
  const [yarnPackage, setYarnPackage] = useState<CliGlobalItem | null>(null);
  const selectedYarn = useRef<CliGlobalItem | null>(null);
  const [yarnState, setYarnState] = useState<Awaited<ReturnType<typeof api.manageYarnClassic>> | null>(null);
  const [yarnChecking, setYarnChecking] = useState(true);
  const packageAction = useSyncExternalStore(subscribePackageAction, getPackageAction);
  const ownsPackageAction = useRef(false);
  const mounted = useRef(false);
  const hasYarnBackup = yarnState === "backup" || yarnState === "recovery" || yarnState === "discard_pending";
  const yarnReview = useRef<HTMLElement>(null);
  const yarnBackup = useRef<HTMLElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const focusYarnReview = useRef(false);
  const { next, isCurrent, invalidate } = useRequestSeq();
  useEffect(() => {
    if (!yarnPackage || !focusYarnReview.current) return;
    focusYarnReview.current = false;
    const destination = hasYarnBackup ? yarnBackup.current : yarnReview.current;
    destination?.focus({ preventScroll: true });
    destination?.scrollIntoView?.({ block: "nearest" });
  }, [hasYarnBackup, yarnPackage]);

  const reloadResidue = useCallback(async () => {
    const request = nextResidue();
    setResidueLoading(true);
    try {
      const data = await api.cliResidue();
      if (!isCurrentResidue(request)) return;
      const retry = residueRetry.current;
      if (retry && retry.ownerDocument.activeElement === retry) {
        residueStatus.current?.focus({ preventScroll: true });
      }
      setResidue(data);
      setResidueFailed(false);
    } catch {
      if (isCurrentResidue(request)) {
        setResidue(null);
        setResidueFailed(true);
      }
    } finally {
      if (isCurrentResidue(request)) setResidueLoading(false);
    }
  }, [isCurrentResidue, nextResidue]);

  const reload = useCallback(async (checkYarn = true, review?: { item: CliGlobalItem; opener: HTMLButtonElement }) => {
    const request = next();
    const releaseReviewFocus = (selection: typeof selectedYarn.current) => {
      if (!selection) return;
      const opener = review?.item === selection && review.opener;
      if ((opener && opener.ownerDocument.activeElement === opener) ||
          yarnReview.current?.contains(document.activeElement)) heading.current?.focus({ preventScroll: true });
    };
    inventoryRequest.current = request;
    sizes.current = null;
    setSizing(false);
    invalidateMeasure();
    setInventoryLoading(true);
    setMeasurement(null);
    setSel(new Set());
    if (checkYarn) {
      // A previous receipt is not proof that restore or discard is still available.
      // A successful write already returned a fresh state when checkYarn is false.
      setYarnState(null);
      setYarnError(null);
      setYarnChecking(true);
    }
    let published = false;
    let finished = false;
    const showInventory = (data: CliGlobalScanResult) => {
      setLoadError(null);
      setCompleteness(scanCoverage(data.completeness ?? LEGACY_SCAN, data.omitted, "cli"));
      setResult(data);
      const selection = selectedYarn.current;
      const refreshed = selection && data.items.find(item => item.yarn_direct && packageIdentity(item) === packageIdentity(selection));
      if (!refreshed) releaseReviewFocus(selection);
      selectedYarn.current = refreshed ?? null;
      setYarnPackage(refreshed ?? null);
      setInventoryLoading(false);
    };
    const inventory: Promise<void> = scanInventory(id => api.cliGlobals(id, data => {
      if (!isCurrent(request) || finished || published) return;
      published = true;
      sizes.current = inventory;
      showInventory(data);
      setSizing(true);
    }), data => data.items.length).then(data => {
      finished = true;
      if (!isCurrent(request)) return;
      if (!published) {
        showInventory(data);
        return;
      }
      // The late reply may fill sizes only. Keep selection, source diagnostics
      // and the exact target identity from the displayed inventory.
      const measured = new Map(data.items.filter(item => item.object_id).map(item => [packageIdentity(item), item]));
      setResult(current => current && ({
        ...current,
        items: current.items.map(item => {
          const size = measured.get(packageIdentity(item));
          return size ? { ...item, size_kb:size.size_kb, size_capped:size.size_capped } : item;
        }),
      }));
    }, error => {
      finished = true;
      if (!isCurrent(request)) return;
      if (published) {
        if (!scanCancelled(error)) toast.error(formatError(error));
        return;
      }
      releaseReviewFocus(selectedYarn.current);
      setResult(null);
      selectedYarn.current = null;
      setYarnPackage(null);
      setLoadError(diagnostic(error));
    }).finally(() => {
      if (sizes.current === inventory) sizes.current = null;
      if (isCurrent(request)) {
        setSizing(false);
        setInventoryLoading(false);
      }
    });
    await Promise.all([
      inventory,
      reloadResidue(),
      checkYarn && api.manageYarnClassic({ kind: "status" }).then(state => {
        if (!isCurrent(request)) return;
        setYarnState(state);
        setYarnError(null);
      }, error => { if (isCurrent(request)) setYarnError(diagnostic(error)); }).finally(() => {
        if (isCurrent(request)) setYarnChecking(false);
      }),
    ]);
  }, [invalidateMeasure, isCurrent, next, reloadResidue, scanInventory, setLoadError, setYarnError]);

  useEffect(() => {
    mounted.current = true;
    const unsubscribe = subscribePackageAction(() => {
      if (!activePackageAction && !ownsPackageAction.current) void reload();
    });
    void reload();
    return () => {
      mounted.current = false;
      unsubscribe();
      invalidate();
      invalidateMeasure();
      invalidateResidue();
    };
  }, [reload, invalidate, invalidateMeasure, invalidateResidue]);

  const measure = async (item: CliGlobalItem, opener: HTMLButtonElement) => {
    if (inventoryLoading || busy || activeMeasurement.current) return;
    const { path, name } = item;
    const identity = packageIdentity(item);
    activeMeasurement.current = true;
    const request = nextMeasure();
    setMeasuring(path);
    setMeasurement({name, phase:"pending"});
    try {
      const measurement = await measurePackage(item, () => isCurrentMeasure(request));
      if (measurement && isCurrentMeasure(request)) {
        const { kb, capped } = measurement;
        if ((kb > 0 || !capped) && opener.ownerDocument.activeElement === opener) {
          opener.parentElement?.querySelector<HTMLElement>("[data-cli-size]")?.focus({ preventScroll: true });
        }
        setMeasurement({name, phase:"done", kb, capped});
        setResult(current => current && ({
          ...current,
          items: current.items.map(item => packageIdentity(item) === identity
            ? { ...item, size_kb: kb, size_capped: capped }
            : item),
        }));
      }
    } catch (error) {
      if (isCurrentMeasure(request)) {
        setMeasurement({name, phase:"failed"});
        toast.error(formatError(error));
      }
    } finally {
      activeMeasurement.current = false;
      setMeasuring(null);
    }
  };

  const openRoot = async (item: CliGlobalItem) => {
    try {
      await api.openPath(rootOf(item));
    } catch (e) {
      toast.error(backendErrorText(formatError(e)));
    }
  };

  const canSelectNpm = !inventoryLoading && !loadError && !busy && !packageAction;
  const toggle = (item: CliGlobalItem) => {
    if (!canSelectNpm || !item.object_id) return;
    const key = packageIdentity(item);
    setSel((prev) => {
      const next = new Set(prev);
      if (next.has(key)) {
        next.delete(key);
      } else {
        next.add(key);
      }
      return next;
    });
  };

  const npmRows = result?.items.filter((i) => i.manager === "npm") ?? [];
  const yarnCommand = yarnPackage ? `yarn global remove ${yarnPackage.name} --ignore-scripts` : null;
  const showYarnInstructions = !inventoryLoading && !packageAction && !yarnChecking && !yarnError && !loadError
    && (yarnState === "ready" || yarnState === "unavailable");
  // Release the shared write as soon as its outcome is known. Open panels
  // own their refreshes and retire those reads independently on close.
  const finishPackageAction = (checkYarn = true) => {
    setPackageAction(null);
    ownsPackageAction.current = false;
    if (mounted.current) void reload(checkYarn);
  };

  const changeYarn = async (action: Parameters<typeof api.manageYarnClassic>[0], label: PackageActionLabel, message: string, opener: HTMLButtonElement) => {
    if (busy || activePackageAction || yarnChecking || yarnError || !yarnState) return;
    const subject = (labels: ReturnType<typeof t>) => action.kind === "remove" ? action.name
      : action.kind === "discard" ? labels.cliYarnDiscard : labels.restore;
    let acquired = false;
    let checkYarn = true;
    setBusy(true);
    try {
      const { ok } = await requestConfirmEx({ title:L[label], message, confirmLabel:L[label], danger: true });
      if (!ok || activePackageAction || !mounted.current) return;
      invalidate();
      acquired = true;
      ownsPackageAction.current = true;
      setPackageAction(label);
      await stopSizing();
      if (!mounted.current) return;
      const state = await api.manageYarnClassic(action);
      results.show(labels => ({ subject:subject(labels),
        message:labels.cliYarnActionDone, detail:state === "backup" ? labels.cliYarnBackupHint : undefined }));
      toast.success(t().cliYarnActionDone);
      if (mounted.current) {
        const doc = opener.ownerDocument;
        const backupRemains = state === "backup" || state === "recovery" || state === "discard_pending";
        if (doc.activeElement === doc.body || doc.activeElement === opener ||
          (!backupRemains && yarnBackup.current?.contains(doc.activeElement))) {
          heading.current?.focus({ preventScroll: true });
        }
        setYarnState(state);
        setYarnChecking(false);
        setYarnError(null);
        checkYarn = false;
      }
    } catch (error) {
      const raw = typeof error === "string" ? error : error instanceof Error ? error.message : null;
      const detail = raw ? backendErrorText(raw) : formatError(error);
      results.show(labels => ({ subject:subject(labels), message:labels.cliYarnActionFailed, error:true,
        detail:raw ? backendErrorText(raw) : formatError(error) }));
      toast.error(t().cliYarnActionFailed, { detail });
    } finally {
      if (acquired) finishPackageAction(checkYarn);
      if (mounted.current) setBusy(false);
    }
  };

  const removeSelected = async () => {
    const packages = npmRows.flatMap(item => item.object_id && sel.has(packageIdentity(item))
      ? [{ name: item.name, path: item.path, version: item.version, object_id: item.object_id }]
      : []);
    if (!showNpm || !packages.length || !canSelectNpm) return;
    const request = inventoryRequest.current;
    let acquired = false;
    setBusy(true);
    try {
      const { ok } = await requestConfirmEx({
        title: L.cliRemoveTitle,
        message: L.cliRemoveConfirm(packages.length),
        targets: packages.map(pkg => [pkg.name, pkg.version || L.unknownField, pkg.path].join(" · ")),
        confirmLabel: L.cliRemove,
        danger: true,
      });
      if (!ok || !isCurrent(request) || activePackageAction) return;
      acquired = true;
      ownsPackageAction.current = true;
      setPackageAction("cliRemove");
      await stopSizing();
      if (!mounted.current || !isCurrent(request)) return;
      const report = await api.removeNpmGlobals(packages);
      const labels = t();
      // The backend prefixes each reason with the submitted package name.
      // Reformat on render so a language change also updates the retained result.
      const names = new Set(packages.map(pkg => pkg.name));
      const failures = () => report.failed.map(row => {
        const split = row.indexOf(": ");
        if (split < 1 || !names.has(row.slice(0, split))) return row;
        return row.slice(0, split + 2) + backendErrorText(row.slice(split + 2));
      });
      results.show(() => ({subject:"npm", report:{...report, failed:failures()}}));
      if (report.failed.length) {
        toast.error(labels.cliRemoveFailed(report.failed.length), {
          detail: failures().join("\n"),
        });
      }
      if (report.removed.length) {
        toast.success(labels.cliRemoveDone(report.removed.length), {
          detail: `${labels.restorePreviewTitle}: ${report.backup_dir.split(/[\\/]/).filter(Boolean).at(-1)}`,
        });
      }
    } catch (e) {
      const raw = typeof e === "string" ? e : e instanceof Error ? e.message : "";
      const detail = raw.startsWith(NPM_BACKUP_FAILURE_PREFIX) ? raw.slice(NPM_BACKUP_FAILURE_PREFIX.length) : undefined;
      const message = formatError(e);
      const targets = packages.map(pkg => [pkg.name, pkg.version, pkg.path].filter(Boolean).join(" · ")).join("\n");
      if (detail) {
        const current = t();
        const title = message === current.cliNpmBackupMapTooLarge ? message : current.backendNpmBackupFailed;
        const reason = message === title ? detail : [message, detail].join("\n");
        results.show(labels => {
          const translated = formatError(e);
          const heading = translated === labels.cliNpmBackupMapTooLarge ? translated : labels.backendNpmBackupFailed;
          return {subject:"npm",message:heading,error:true,
            detail:[targets, translated === heading ? "" : translated, detail].filter(Boolean).join("\n")};
        });
        toast.error(title, { detail: reason });
      } else {
        results.show(() => ({subject:"npm", message:backendErrorText(formatError(e)), error:true, detail:targets}));
        toast.error(backendErrorText(message));
      }
    } finally {
      if (acquired) finishPackageAction();
      if (mounted.current) setBusy(false);
    }
  };

  return (
    <section style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }} aria-label={L.cliTitle}
      data-cli-pending={[inventoryLoading && "inventory", residueLoading && "residue",
        yarnChecking && "yarn"].filter(Boolean).join(" ")}
      data-scan-state={inventoryLoading || residueLoading || yarnChecking ? "pending"
        : loadError || residueFailed ? "failed" : completeness.status !== "complete"
          ? completeness.status : residue?.completeness?.status ?? "unknown"}>
      <ToolPageHeader tool="cliglobals" title={L.cliTitle} titleRef={heading}
        headline={L.introCli}
        hint={L.introCliHint} art="terminal"
        back={<BackButton onClick={onClose} />} />
      <ActionResult source={results} returnTo={heading}/>
      <div className="tool-switches" role="group" aria-label={L.cliTitle}>
        {(["all", ...MANAGERS] as const).map(id => {
          const name = id === "all" ? L.introCliAll : id === "yarn" ? "Yarn Classic" : id;
          return <button key={id} type="button" aria-label={name} aria-pressed={manager === id}
            disabled={busy || !!packageAction || measuring !== null} onClick={() => setManager(id)}>
            {name}<small>{result ? result.items.filter(item => id === "all" || item.manager === id).length : "—"}</small>
          </button>;
        })}
        {!loadError && !yarnError && <button type="button" disabled={inventoryLoading || busy || !!packageAction || yarnChecking || measuring !== null}
          style={{ marginInlineStart: "auto" }} onClick={event=>{moveReloadFocus(event,heading.current);void reload();}}>{L.manageReload}</button>}
      </div>
      {!showNpm && sel.size > 0 && <p className="remova-tool-note">{L.introOnlyNpm}</p>}
      {manager === "pnpm" && <p className="remova-tool-note">{L.cliPnpmRemoveHint}</p>}

      {loadError && (
        <div role="alert" style={{ color: "var(--danger-text)", marginBottom: 8 }}>
          {loadError}
        </div>
      )}
      <span role="status" style={{ position: "absolute", width: 1, height: 1, overflow: "hidden", clipPath: "inset(50%)" }}>
        {measurementNotice}
      </span>
      {sizing && <button type="button" style={css.btnGhost} disabled={busy}
        onClick={() => void stopSizing()}>{L.stopEstimate}</button>}
      {yarnChecking && <p role="status" style={css.muted}>{L.cliYarnChecking}</p>}
      {packageAction && <p role="status" style={css.muted}>{L.cliYarnInProgress(L[packageAction])}</p>}
      {yarnError && <p role="alert" style={css.muted}>{L.cliYarnStatusFailed} {yarnError}</p>}
      {(loadError || yarnError) && (
        <button type="button" style={css.btnGhost}
          disabled={inventoryLoading || busy || !!packageAction || yarnChecking || measuring !== null}
          onClick={event=>{moveReloadFocus(event,heading.current);void reload();}}>{L.manageReload}</button>
      )}

      {!result && !loadError && (
        <p role="status" style={css.muted}>
          {L.loadingGeneric}
        </p>
      )}

      {result && !inventoryLoading && !loadError && completeness.status === "complete" && !result.items.some(item => manager === "all" || item.manager === manager) && (
        <ToolEmpty>{L.cliEmpty}</ToolEmpty>
      )}
      {result && !inventoryLoading && !loadError && <ScanCompletenessNotice completeness={completeness} />}

      {MANAGERS.map((m) => {
        const rows = result?.items.filter((i) => i.manager === m) ?? [];
        if (!rows.length || !result || (manager !== "all" && manager !== m)) return null;
        return (
          <div key={m} className="cli-manager" style={{ marginTop: 8 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <strong style={{ fontSize: 12 }}>{m}</strong>
              <span style={{ ...css.muted, fontSize: 12 }}>
                {rows.length}{m === "pnpm" && ` · ${L.toolReadOnly}`}
              </span>
              <button
                type="button"
                style={{ ...css.btnGhost, height: 24, fontSize: 12, marginLeft: "auto" }}
                onClick={() => void openRoot(rows[0]!)}
              >
                {L.cliOpenRoot(m)}
              </button>
            </div>
            <div style={{ border: "1px solid var(--border)", borderRadius: 8, marginTop: 4, maxHeight: 200, overflow: "auto" }}>
              {rows.map((r) => (
                <div
                  key={r.path}
                  title={r.path}
                  style={{
                    display: "flex",
                    gap: 8,
                    padding: "3px 8px",
                    borderBottom: "1px solid var(--border)",
                    fontSize: 12,
                    alignItems: "center",
                  }}
                >
                  {m === "npm" && (
                    <input
                      type="checkbox"
                      aria-label={r.name}
                      checked={sel.has(packageIdentity(r))}
                      disabled={!canSelectNpm || !r.object_id}
                      onChange={() => toggle(r)}
                    />
                  )}
                  <span className="ell" style={{ flex: 1, minWidth: 0 }}>
                    {r.name}
                  </span>
                  {r.version && <span style={css.mono}>{r.version}</span>}
                  {r.manager !== "pnpm" && (
                    <span data-cli-size tabIndex={-1} style={{ ...css.mono, color: "var(--muted)" }}>
                      {sizeLabel(r.size_kb, r.size_capped, L.cliSizeNotMeasured)}
                    </span>
                  )}
                  {!sizing && r.manager !== "pnpm" && r.size_capped && r.size_kb === 0 && (
                    <button type="button" style={css.btnGhost} aria-disabled={busy || inventoryLoading || measuring !== null}
                      aria-label={L.cliMeasurePackage(r.name)} onClick={({ currentTarget }) => void measure(r, currentTarget)}>
                      {measuring === r.path ? L.loadingGeneric : L.cliMeasure}
                    </button>
                  )}
                  {m === "yarn" && r.yarn_direct && /^(?:@[a-z0-9][a-z0-9_.-]*\/)?[a-z0-9][a-z0-9_.-]*$/i.test(r.name) && (
                    <button type="button" style={css.btnGhost} onClick={() => {
                      if (hasYarnBackup || yarnPackage === r) {
                        const destination = hasYarnBackup ? yarnBackup.current : yarnReview.current;
                        destination?.focus({ preventScroll: true });
                        destination?.scrollIntoView?.({ block: "nearest" });
                      } else {
                        selectedYarn.current = r;
                        focusYarnReview.current = true;
                        setYarnPackage(r);
                      }
                    }}>
                      {L.cliYarnReview(r.name)}
                    </button>
                  )}
                </div>
              ))}
            </div>
          </div>
        );
      })}

      {showYarn && yarnPackage && yarnCommand && (
        <section ref={yarnReview} aria-label={L.cliYarnReview(yarnPackage.name)} tabIndex={-1} style={{ marginTop: 12 }}>
          {showYarnInstructions && <>
            <p style={css.muted}>{L.cliYarnInstructions}</p>
            <p className="ell" title={rootOf(yarnPackage)}><code>{rootOf(yarnPackage)}</code></p>
            <p><code>{yarnCommand}</code></p>
            {yarnState === "ready" && yarnPackage.object_id && <button type="button" style={css.btn} disabled={busy}
              onClick={({ currentTarget }) => yarnPackage.object_id && void changeYarn({ kind: "remove", name: yarnPackage.name, path: yarnPackage.path, object_id: yarnPackage.object_id, version: yarnPackage.version }, "cliYarnBackupRemove", L.cliYarnBackupConfirm(yarnPackage.name), currentTarget)}>
              {L.cliYarnBackupRemove}
            </button>}
          </>}
          <button type="button" style={css.btnGhost} aria-disabled={busy || yarnChecking || inventoryLoading}
            onClick={({ currentTarget }) => {
              if (!busy && !yarnChecking && !inventoryLoading) void reload(true, { item: yarnPackage, opener: currentTarget });
            }}>{L.cliRefreshPackages}</button>
        </section>
      )}

      {hasYarnBackup && (
        <section ref={yarnBackup} tabIndex={-1} aria-label={L.cliYarnBackup} aria-busy={Boolean(packageAction && packageAction !== "cliRemove")} style={{ marginTop: 12 }}>
          <strong>{L.cliYarnBackup}</strong>
          <p style={css.muted}>{yarnState === "discard_pending" ? L.cliYarnDiscardPending :
            yarnState === "recovery" ? L.cliYarnRecoveryHint : L.cliYarnBackupHint}</p>
          {yarnState !== "discard_pending" && <button type="button" style={css.btnGhost} disabled={busy || Boolean(packageAction)}
            onClick={({ currentTarget }) => void changeYarn({ kind: "restore" }, "restore", L.cliYarnRestoreConfirm, currentTarget)}>{L.restore}</button>}
          {yarnState !== "recovery" && <button type="button" style={css.btnGhost} disabled={busy || Boolean(packageAction)}
            onClick={({ currentTarget }) => void changeYarn({ kind: "discard" }, "cliYarnDiscard", L.cliYarnDiscardConfirm, currentTarget)}>{L.cliYarnDiscard}</button>}
        </section>
      )}

      {showNpm && npmRows.length > 0 && (
        <div style={{ display: "flex", gap: 8, marginTop: 8, alignItems: "center" }}>
          <span style={{ ...css.muted, fontSize: 12, flex: 1 }}>{L.cliNote}</span>
          <button
            type="button"
            style={{
              ...css.btn,
              height: 30,
              flexShrink: 0,
              background: "var(--danger-text)",
              color: "var(--surface)",
              opacity: !canSelectNpm || sel.size === 0 ? 0.5 : 1,
            }}
            disabled={!canSelectNpm || sel.size === 0}
            onClick={() => void removeSelected()}
          >
            {packageAction === "cliRemove" ? L.cliRemoving : L.cliRemove}
          </button>
        </div>
      )}

      <p ref={residueStatus} role="status" tabIndex={-1} style={{ ...css.muted, margin: 0 }}>
        {residueLoading ? L.loadingGeneric : residue && L.cliResidueLoaded}
      </p>
      {residueFailed && (
        <div style={{ ...css.muted, fontSize: 12, marginTop: 8 }}>
          <span role="alert">{L.cliResidueFailed}</span>{" "}
          <button ref={residueRetry} type="button" style={css.btnGhost} aria-disabled={residueLoading}
            onClick={() => { if (!residueLoading) void reloadResidue(); }}>
            {L.cliResidueRetry}
          </button>
        </div>
      )}
      {residue?.completeness && !residueFailed && residue.completeness.status !== "complete" && (
        <ScanCompletenessNotice completeness={residue.completeness} />
      )}
      {residue && residue.entries.length > 0 && (
  <details style={{ marginTop: 10, borderTop: "1px solid var(--border)", paddingTop: 8 }}>
    <summary style={{ cursor: "pointer", fontWeight: 600 }}>{L.cliResidueTitle}</summary>
    <div style={{ ...css.muted, fontSize: 12, margin: "4px 0 6px" }}>{L.cliResidueHint}</div>
    <div style={{ maxHeight: 200, overflow: "auto", border: "1px solid var(--border)", borderRadius: 8 }}>
      {residue.entries.map((e: CliResidueEntry, i: number) => (
        <div key={e.manager + "-" + e.kind + "-" + i} style={{ display: "flex", gap: 8, padding: "4px 8px", borderBottom: "1px solid var(--border)", fontSize: 12, alignItems: "center" }}>
          <span style={{ ...css.mono, fontSize: 11, flexShrink: 0 }}>{e.kind}</span>
          <span style={{ flexShrink: 0 }}>{e.name}</span>
          <span className="ell" style={{ ...css.muted, fontSize: 11, flex: 1 }} title={e.detail}>
            {e.redacted ? L.cliResidueRedacted : e.detail}
          </span>
          {e.kind === "shim_orphan" && (
            <span style={{ color: "var(--warn-text)", fontSize: 11, flexShrink: 0 }}>{L.cliResidueOrphan}</span>
          )}
        </div>
      ))}
    </div>
    <div style={{ ...css.muted, fontSize: 11, marginTop: 4 }}>{L.cliResidueNote}</div>
  </details>
)}
      {result && (result.notes.length > 0 || result.items.some((item) => item.manager === "pnpm")) && (
        <details className="remova-tool-disclosure">
          <summary>{L.backendTechnicalDetails}</summary>
          <div className="remova-tool-note">
            {result.items.some((item) => item.manager === "pnpm") && <div>
              <p>{L.cliShimNote}</p>
              {manager !== "pnpm" && <p>{L.cliPnpmRemoveHint}</p>}
            </div>}
            {result.notes.map((m) => <div key={m}>{L.cliNoRoot(m)}</div>)}
          </div>
        </details>
      )}
    </section>
  );
}
