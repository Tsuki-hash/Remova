import { SpaceReview } from "./SpaceReview";
import { ToolPageHeader } from "./ToolPage";
import { BackButton } from "./ui/BackButton";
import { useEffect, useRef, useState } from "react";
import { LocalItemIcon } from "./AppIcon";
import { VirtualList } from "./ui/VirtualList";
import { api, type DriveInfo } from "../lib/api";
import { t, formatSize } from "../i18n";
import { cssStyles as css } from "../styles";
import { diagnostic, useDiagnostic } from "../hooks/useDiagnostic";
import { useLocationLabel, useOpenLocation } from "../hooks/useOpenLocation";
import { useReadFailure } from "../hooks/useReadFailure";
import type { DirSizeRow } from "../types";
import { useAssociationScan, scanCancelled } from "../hooks/useAssociationScan";
import { useRequestSeq } from "../hooks/useRequestSeq";
import { ScanProgressBar } from "./ScanProgressBar";
import { DiskRadarComparison, type RadarScope } from "./DiskRadarComparison";
import { RelativeSizeBar } from "./ui/RelativeSizeBar";

/** Off-screen text for the aggregate badge's description; never painted. */
const visuallyHidden = {
  position: "absolute",
  width: 1,
  height: 1,
  margin: -1,
  padding: 0,
  overflow: "hidden",
  clip: "rect(0 0 0 0)",
  whiteSpace: "nowrap",
  border: 0,
} as const;

/** What the current list does not show (drill-down only). */
type PartialInfo = { omitted: number; capped: boolean };

export type RadarInspectHandler = (row: DirSizeRow | undefined, opener: HTMLButtonElement, origin?: "growth") => void;

/** Disk usage radar — read-only. Open path / drill down; never deletes. */
export function DiskRadarPanel({
  onClose,
  onError,
  onInspect,
}: {
  onClose?: () => void;
  onError?: (msg: string) => void;
  onInspect?: RadarInspectHandler;
}) {
  const L = t();
  const [scanError, setScanError] = useDiagnostic();
  const reportScan = useReadFailure(onError);
  const { open, error: openError, clear: clearOpen } = useOpenLocation(null, onError);
  const [rows, setRows] = useState<DirSizeRow[] | null>(null);
  const locationLabel = useLocationLabel(rows);
  const rowAction = (label: string, row: DirSizeRow, index: number) =>
    rows && rows.length > 1 ? label + " · " + locationLabel(row.path, index) : label;
  const [partial, setPartial] = useState<PartialInfo | null>(null);
  const [drives, setDrives] = useState<DriveInfo[]>([]);
  const [drive, setDrive] = useState<string>("");
  const [busy, setBusy] = useState(false);
  const [crumbs, setCrumbs] = useState<DirSizeRow[]>([]);
  const [scope, setScope] = useState<RadarScope | null>(null);
  const [measuredAt, setMeasuredAt] = useState<number | null>(null);
  const { next: nextRequest, isCurrent: isCurrentRequest, invalidate: invalidateRequest } = useRequestSeq();
  const busyRef = useRef(false);
  const resultList = useRef<HTMLDivElement>(null);
  const { runReadOnly, cancel, progress } = useAssociationScan();

  const load = async (parent?: string, letter?: string, nextCrumbs: DirSizeRow[] = [], system = false, initialize = false) => {
    if (busyRef.current) return;
    busyRef.current = true;
    const seq = nextRequest();
    setBusy(true);
    try {
      if (initialize) {
        const list = await api.listLocalDrives();
        if (!isCurrentRequest(seq)) return;
        setDrives(list);
        const root = list.find(d => d.is_system) ?? list[0];
        letter = root?.letter;
        system = Boolean(root?.is_system);
      }
      const driveLetter = (parent ?? letter ?? "").match(/^[a-z](?=:|$)/i)?.[0];
      const mountedVolume = async () => {
        if (!driveLetter) return null;
        try { return await api.diskRadarVolumeId?.(driveLetter) ?? null; }
        catch { return null; }
      };
      const withVolume = async <T,>(work: () => Promise<T>) => {
        const before = await mountedVolume();
        const result = await work();
        const after = before ? await mountedVolume() : null;
        return { result, volume: before === after ? before : null };
      };
      const range = parent
        ? `directory:v1:${parent.slice(2).replaceAll("/", "\\").replace(/\\+$/, "")}`
        : system ? "system:v1" : "volume:v1";
      const { result, volume } = await runReadOnly(
        id => withVolume(async () => {
          if (!parent) return { rows: await api.listTopDirSizes(letter, id), partial: null };
          // Only drill-down reports rows dropped by the cutoff and whether the
          // parent scan was cut short. The top view marks per-row size floors.
          const children = await api.listDirChildren(parent, id);
          return {
            rows: children?.rows ?? [],
            partial: { omitted: children?.omitted ?? 0, capped: children?.capped ?? false },
          };
        }),
        r => r.result.rows.length,
      );
      if (isCurrentRequest(seq)) {
        setScanError(null);
        reportScan(null);
        clearOpen();
        setRows(result.rows);
        setPartial(result.partial);
        setCrumbs(nextCrumbs);
        setScope(driveLetter ? { volume, range, driveLetter } : null);
        setMeasuredAt(Date.now());
        if (!parent) setDrive(letter ?? "");
      }
    } catch (e) {
      if (isCurrentRequest(seq)) {
        // A cancel must not throw away what the user was already looking at;
        // the progress bar says the scan was stopped.
        if (!scanCancelled(e)) {
          const message = diagnostic(e);
          setScanError(message);
          reportScan(message);
        }
      }
    } finally {
      if (isCurrentRequest(seq)) {
        busyRef.current = false;
        setBusy(false);
      }
    }
  };

  useEffect(() => {
    void load(undefined, undefined, [], false, true);
    return () => { invalidateRequest(); busyRef.current = false; };
 // Mount-only: the first listing starts once; a later prop change must not restart it.
 // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const switchDrive = async (letter: string) => {
    await load(undefined, letter, [], Boolean(drives.find(d => d.letter === letter)?.is_system));
  };

  const current = drives.find((d) => d.letter === drive);
  const listEmpty = (rows ?? []).length === 0;
  const largest = rows?.reduce<DirSizeRow | null>((best, row) => {
    if (row.aggregate || row.size_kb <= 0) return best;
    return best && best.size_kb >= row.size_kb ? best : row;
  }, null) ?? null;
  // free_gb/total_gb are decimal GB (the backend divides bytes by 1e9); the
  // row sizes are 1024-based, so convert through bytes to speak one unit.
  const capacityKb = (gb: number) => Math.round((gb * 1e9) / 1024);

  return (
    <div style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }}
      data-scan-state={busy ? "pending" : progress?.status === "cancelled" ? "cancelled"
        : scanError || progress?.status === "failed" ? "failed" : rows === null ? "unknown"
        : partial?.omitted || partial?.capped || rows.some(row => row.capped) ? "partial" : "complete"}>
      <ToolPageHeader tool="diskradar" title={L.diskRadarTitle}
        headline={L.introRadar(crumbs.at(-1)?.name ?? (drive ? drive + ":" : ""))}
        hint={L.introRadarHint} art="drive"
        back={onClose && <BackButton onClick={onClose} />}>
        <div style={{ marginLeft: "auto", display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
          {onInspect && (
            <button type="button" style={css.btnGhost} onClick={event => onInspect(undefined, event.currentTarget)}>
              {L.folderInspectTitle}
            </button>
          )}
          {drives.map((d) => (
            <button
              key={d.letter}
              type="button"
              style={{
                ...css.btnGhost,
                height: 28,
                padding: "0 10px",
                fontWeight: drive === d.letter ? 700 : 500,
                borderColor: drive === d.letter ? "var(--accent)" : undefined,
              }}
              disabled={busy}
              aria-pressed={drive === d.letter}
              title={`${formatSize(capacityKb(d.free_gb))} / ${formatSize(capacityKb(d.total_gb))}`}
              onClick={() => void switchDrive(d.letter)}
            >
              {d.letter}:
            </button>
          ))}
          {current && (
            <span style={{ ...css.muted, fontFamily: "var(--mono)", fontSize: 11.5 }}>
              {formatSize(capacityKb(current.free_gb))} /{" "}
              {formatSize(capacityKb(current.total_gb))}
            </span>
          )}
          {crumbs.length > 0 && (
            <BackButton
              label={L.folderParent}
              disabled={busy}
              onClick={() => {
                const next = crumbs.slice(0, -1);
                void load(next[next.length - 1]?.path, drive, next, Boolean(current?.is_system));
              }}
            />
          )}
          <button
            style={{ ...css.btnGhost, height: 30 }}
            disabled={busy}
            onClick={() => {
              // Refresh re-scans what the user is looking at: the current
              // parent in a drill-down, the drive root on the top view.
              const parent = crumbs[crumbs.length - 1];
              const target = current ?? drives.find(d => d.is_system) ?? drives[0];
              void load(parent?.path, target?.letter, crumbs, Boolean(target?.is_system), drives.length === 0);
            }}
            title={busy ? L.radarScanning : undefined}
          >
            {L.manageReload}
          </button>
        </div>
      </ToolPageHeader>
      <SpaceReview drive={drive} mount={!busy && scope?.driveLetter===drive ? scope.volume : null}/>
      {scanError && <p role="alert" className="folder-reference-incomplete">{scanError}</p>}
      {openError && <p role="alert" className="folder-reference-incomplete" style={css.exactTarget}>{openError}</p>}
      <ScanProgressBar
        progress={progress}
        onCancel={cancel}
        cancelledLabel={rows === null ? L.diskRadarCancelledEmpty : L.diskRadarCancelled}
        failedLabel={L.diskRadarFailed}
        foundLabel={L.scanFoundRadar}
      />
      {busy && !listEmpty && (
        <div className="remova-tool-note" style={{ display: "flex", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
          <span>{L.diskRadarShowingPrevious}</span>
          <button type="button" style={css.btnGhost} onClick={() => {
            resultList.current?.focus({ preventScroll: true });
            resultList.current?.scrollIntoView?.({ block: "nearest" });
          }}>{L.diskRadarViewPrevious}</button>
        </div>
      )}
      {largest && <p className="remova-tool-note">
        {L.radarLargestMeasured(largest.name)}{" · "}
        {largest.capped ? L.diskRadarFloor(formatSize(largest.size_kb), largest.scanned)
          : L.diskSizeApprox(formatSize(largest.size_kb))}
      </p>}
      <DiskRadarComparison scope={scope} rows={rows} measuredAt={measuredAt} busy={busy}
        stale={progress?.status === "cancelled" || progress?.status === "failed"}
        onInspect={onInspect && ((row, opener) => onInspect(row, opener, "growth"))} />
      {!crumbs.length && current?.is_system && (
        <div style={{ ...css.muted, fontSize: 12, marginBottom: 6 }}>
          {L.diskRadarRootsHint}
        </div>
      )}
      <VirtualList
        viewportRef={resultList}
        items={rows ?? []}
        height={320}
        estimateSize={72}
        listRole
        ariaLabel={L.diskRadarTitle}
        empty={
          rows === null ? undefined : (
            <div style={css.muted}>
              {partial?.capped
                ? L.diskRadarPartial
                : crumbs.length > 0
                  ? L.diskRadarEmptyFolder
                  : L.radarEmpty}
            </div>
          )
        }
        keyOf={(r) => r.path}
        renderItem={(r, index) => (
          <div className="radar-entry" data-tone={index % 4}
            style={{
              display: "flex",
              gap: 10,
              alignItems: "center",
              padding: "10px 8px",
              borderBottom: "1px solid var(--border)",
              background: r.aggregate ? "var(--surface-2)" : "var(--surface)",
            }}
          >
            <LocalItemIcon path={r.path} kind="dir" />
            <div style={{ minWidth: 0, flex: 1 }}>
              <div style={{ display: "flex", alignItems: "center", gap: 6, minWidth: 0 }}>
                <span className="ell" style={{ fontWeight: 600, whiteSpace: "pre" }}>
                  {r.name}
                </span>
                {r.aggregate && (
                  <span
                    // The id must not contain whitespace: "C:\Program Files"
                    // would split the IDREF and lose the description. The
                    // explanation lives outside the badge so the accessible
                    // name stays the visible label.
                    aria-describedby={`radar-agg-${index}`}
                    style={{
                      flexShrink: 0,
                      fontSize: 10.5,
                      fontWeight: 600,
                      padding: "1px 6px",
                      borderRadius: 999,
                      border: "1px solid var(--border)",
                      color: "var(--muted)",
                    }}
                  >
                    {L.diskRadarAggregate}
                  </span>
                )}
                {r.aggregate && (
                  <span id={`radar-agg-${index}`} style={visuallyHidden}>
                    {L.diskRadarAggregateHint}
                  </span>
                )}
              </div>
              <div
                title={r.path}
                style={{
                  ...css.muted,
                  ...css.exactTarget,
                  fontSize: 11.5,
                }}
              >
                {r.capped
                  ? L.diskRadarFloor(r.size_kb > 0 ? formatSize(r.size_kb) : "0 KB", r.scanned)
                  : L.diskSizeApprox(formatSize(Math.max(0, r.size_kb)))} · {r.path}
              </div>
              {!r.aggregate && <RelativeSizeBar sizeKb={r.size_kb} maxKb={largest?.size_kb ?? 0} incomplete={r.capped} />}
            </div>
            <button
              style={{ ...css.btnGhost, height: 26, padding: "0 8px", flexShrink: 0 }}
              disabled={busy}
              aria-label={rowAction(L.detailShow, r, index)}
              onClick={() => {
                void load(r.path, drive, [...crumbs, r]);
              }}
            >
              {L.detailShow}
            </button>
            {onInspect && (
              <button type="button" style={css.btnGhost} aria-label={rowAction(L.folderInspectAction, r, index)}
                onClick={event => onInspect(r, event.currentTarget)}>
                {L.folderInspectAction}
              </button>
            )}
            <button
              style={{ ...css.btnGhost, height: 26, padding: "0 8px", flexShrink: 0 }}
              aria-label={rowAction(L.openLocation, r, index)}
              onClick={() => void open(r.path)}
            >
              {L.openLocation}
            </button>
          </div>
        )}
      />
      {!listEmpty && (partial?.omitted ?? 0) > 0 && (
        <div style={{ ...css.muted, fontSize: 12, marginTop: 6 }}>{L.scanOmitted(partial!.omitted)}</div>
      )}
      {!listEmpty && partial?.capped && (
        <div style={{ ...css.muted, fontSize: 12, marginTop: 2 }}>{L.diskRadarPartial}</div>
      )}
    </div>
  );
}
