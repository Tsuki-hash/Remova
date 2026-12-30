import { moveReloadFocus } from "./ToolPage";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { panelWrites, usePanelWrites } from "../hooks/usePanelWrites";
import { PageActions } from "./PageActions";
import { AppStack } from "./AppStack";
import { SearchBox } from "./ui/SearchBox";
import { ToolGlyph } from "./ToolIcons";
import { BackButton } from "./ui/BackButton";
import { flushSync } from "react-dom";
import { api } from "../lib/api";
import { useVirtualizer } from "@tanstack/react-virtual";
import { t } from "../i18n";
import { ManageItemIcon } from "./AppIcon";
import { cssStyles as css } from "../styles";
import { diagnostic, publishDiagnostic } from "../hooks/useDiagnostic";
import { formatError, isAccessDeniedError } from "../lib/format";
import { requestConfirm } from "../lib/confirm";
import { toast } from "../lib/toast";
import { useManageList, type ManageTabId } from "../lib/useManageList";
import { looksMicrosoft } from "../lib/manageFilter";
import type { ManageItem } from "../types";
import { ScanProgressBar } from "./ScanProgressBar";
import { useListViewportHeight } from "../hooks/useListViewportHeight";
import { taskName, TaskWorkspace } from "./TaskWorkspace";

export type ManagePageTab = ManageTabId;

const ROW_H = 64;
const manageWrites = { startup: panelWrites(), services: panelWrites(), tasks: panelWrites() };

/** Offer one-click elevate when an admin-gated action fails or is attempted. */
async function ensureElevatedForManage(signal: AbortSignal): Promise<boolean> {
  try {
    const elevated = await api.isElevated();
    if (elevated) return !signal.aborted;
  } catch {
 // fall through to prompt
  }
  if (signal.aborted) return false;
  const L = t();
  const ok = await requestConfirm({
    signal,
    title: L.elevateAskTitle,
    message: L.elevateAskBody,
    confirmLabel: L.elevateAskOk,
  });
  if (!ok || signal.aborted) return false;
  try {
    await api.elevateRestart();
  } catch (e) {
    toast.error(formatError(e, "elevate"));
  }
  return false;
}

function startupSourceLabel(it: ManageItem, L: ReturnType<typeof t>) {
  const loc = it.location || "";
  if (loc.startsWith("PACKAGED::")) return L.manageSourceStore;
  if (loc.startsWith("SVC::")) return L.manageSourceService;
  if (loc.startsWith("FOLDER::")) return L.manageSourceFolder;
  return L.manageSourceRegistry;
}

function displayName(it: ManageItem) {
  return it.display_name || it.name;
}

function entrySource(it: ManageItem, tab: ManagePageTab, L: ReturnType<typeof t>) {
  if (tab === "services") return it.system_service ? L.manageSystemService : L.manageService;
  return startupSourceLabel(it, L);
}

function entryDescription(it: ManageItem) {
  const detail = it.detail?.trim();
  return detail && ![displayName(it), it.name, it.path, it.location]
    .some((value) => value?.trim().toLowerCase() === detail.toLowerCase()) ? detail : "";
}

function entryGlyph(it: ManageItem, tab: ManagePageTab) {
  if (it.system_service) return "system-service";
  if (tab === "services" || it.location.startsWith("SVC::")) return "services";
  if (it.location.startsWith("FOLDER::")) return "folder";
  if (it.location.startsWith("PACKAGED::")) return "installers";
  return "startup";
}

function startTypeLabel(it: ManageItem, L: ReturnType<typeof t>) {
  switch (it.start_type) {
    case "auto":
      return L.manageStartAuto;
    case "manual":
      return L.manageStartManual;
    case "disabled":
      return L.manageStartDisabledLabel;
    case "other":
      return L.manageStartOther;
    default:
      return it.enabled ? L.manageStatusEnabled : L.manageStatusDisabled;
  }
}

function enabledLabel(it: ManageItem, L: ReturnType<typeof t>) {
  return it.enabled ? L.manageStatusEnabled : L.manageStatusDisabled;
}

function runLabel(it: ManageItem, L: ReturnType<typeof t>) {
  return it.running ? L.manageStatusRunning : L.manageStatusStopped;
}

export function ManageListPage({
  tab,
  onError,
}: {
  tab: ManagePageTab;
  onError?: (msg: string) => void;
}) {
  const L = t();
  const [q, setQ] = useState("");
  const [onlyOn, setOnlyOn] = useState(true);
  const [hideMicrosoft, setHideMicrosoft] = useState(tab === "services");
  const [helpOpen, setHelpOpen] = useState(false);
  const [uncertain, setUncertain] = useState(false);
  const [detailsItem, setDetailsItem] = useState<ManageItem | null>(null);
  const helpId = useId();
  const detailsTitleId = useId();
  const detailsRef = useRef<HTMLDialogElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  useListViewportHeight(scrollRef);

  const writes = usePanelWrites(manageWrites[tab], tab);
  const { items, busy, reload, cancel, progress } = useManageList(tab, onError, writes.revision);
  const locked = busy || writes.busy;

  useEffect(() => {
    setHideMicrosoft(tab === "services");
    setUncertain(false);
  }, [tab]);

  const change = async (item: ManageItem, action: "enable" | "disable" | "start" | "stop") => {
    if (locked || (tab === "startup" && uncertain)) return;
    const operation = writes.begin();
    if (!operation) return;
    const { signal } = operation;
    const name = tab === "tasks" ? taskName(item) : displayName(item);
    const running = action === "start" || action === "stop";
    const enabling = action === "enable";
    try {
      if (!await ensureElevatedForManage(signal) || signal.aborted) return;
      if (!enabling) {
        const labels = t();
        const title = action === "start" ? labels.manageStartBtn
          : action === "stop" ? labels.manageStop : labels.manageDisable;
        const message = action === "start" ? labels.confirmStartService(name)
          : action === "stop" ? labels.confirmStopService(name)
            : tab === "services" ? labels.confirmDisableServiceVsStop(name)
              : tab === "tasks" ? labels.confirmDisableTask(item.location) : labels.confirmDisableStartup(name);
        const ok = await requestConfirm({ signal, title, message, confirmLabel: title,
          danger: tab === "services" && action !== "start" });
        if (!ok) return;
      }
      if (!operation.dispatch()) return;
      if (running) {
        await api.setServiceRunning(item.name, action === "start");
      } else if (tab === "startup") {
        try {
          if (item.source_id) await api.setStartupEnabled(item.location, enabling, item.source_id);
          else await api.setStartupEnabled(item.location, enabling);
        } catch (error) {
          // Restoring the file name and updating StartupApproved are distinct writes.
          if (!item.location.toLowerCase().endsWith(".remova-disabled")) throw error;
          const message = /^manage:startup_(conflict|changed)::/.test(String(error instanceof Error ? error.message : error))
            ? diagnostic(error) : () => t().wsUnconfirmed;
          if (!signal.aborted) {
            setUncertain(true);
            publishDiagnostic(onError, message);
          }
          toast.error(message());
          return;
        }
      } else if (tab === "services") {
        await api.setServiceStartDisabled(item.name, !enabling);
      } else {
        await api.setTaskEnabled(item.name, enabling);
      }
      const labels = t();
      toast.success(action === "start" ? labels.manageStartDone(name)
        : action === "stop" ? labels.manageStopDone(name)
          : enabling ? labels.manageEnabledDone(name) : labels.manageDisabledDone(name));
      if (!signal.aborted && tab === "tasks" && document.activeElement?.closest(".remova-task-detail")) {
        searchRef.current?.focus({ preventScroll: true });
      }
    } catch (error) {
      toast.error(publishDiagnostic(signal.aborted ? undefined : onError, diagnostic(error)));
      if (!signal.aborted && isAccessDeniedError(error)) await ensureElevatedForManage(signal);
    } finally {
      operation.finish();
    }
  };

  const setEnabled = (item: ManageItem, enabled: boolean) => change(item, enabled ? "enable" : "disable");
  const setRunning = (item: ManageItem, run: boolean) => change(item, run ? "start" : "stop");

  const rows = useMemo(() => {
    const needle = q.trim().toLowerCase();
    return items.filter((it) => {
      if (onlyOn && !it.enabled && !(tab === "services" && it.running)) return false;
      if (hideMicrosoft && looksMicrosoft(it)) return false;
      if (!needle) return true;
      const program = it.task_action?.kind === "program" ? it.task_action.program : "";
      return [it.display_name, it.name, it.detail, it.path, it.location, program]
        .some((value) => value?.toLowerCase().includes(needle));
    });
  }, [items, q, onlyOn, hideMicrosoft, tab]);

  const virtualizer = useVirtualizer({
    count: tab === "tasks" ? 0 : rows.length,
    getScrollElement: () => tab === "tasks" ? null : scrollRef.current,
    estimateSize: () => ROW_H,
    overscan: 10,
  });
  const emptyLabel = !busy && (!progress || progress.status === "complete")
    ? (q.trim() || onlyOn || hideMicrosoft ? L.emptySearch : L.emptyList)
    : undefined;
  const searchPlaceholder = tab === "startup" ? L.searchStartup : tab === "services" ? L.searchServices : L.searchTasks;

  return (
    <>
      <section className="home-overview page-summary">
        <AppStack variant="startup" />
        <h2>{busy ? L.loadingManage : uncertain || (progress && progress.status !== "complete") ? L.rvUnknown :
          (tab === "startup" ? L.bootStartup : L.bootEnabled)(items.filter(item => item.enabled).length)}</h2>
        <p>{tab === "startup" ? L.bootHint : tab === "services" ? L.svcHint : L.tasksHint}</p>
      </section>
    <div className="remova-manage" data-tab={tab}
      style={{ ...css.card, flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}>
      <div className="remova-manage-toolbar">
        <PageActions>
        <div className="page-search"><SearchBox
          ref={searchRef}
          aria-label={tab === "tasks" ? L.manageTaskSearch : searchPlaceholder}
          placeholder={searchPlaceholder}
          value={q}
          onChange={(e) => setQ(e.target.value)}
        /></div>
        </PageActions>
        <label
          style={{ fontSize: 12, color: "var(--muted)", display: "flex", gap: 6, alignItems: "center" }}
        >
          <input type="checkbox" checked={onlyOn} onChange={(e) => setOnlyOn(e.target.checked)} />
          {L.filterOnlyOn}
        </label>
        {tab === "services" && (
          <label
            style={{ fontSize: 12, color: "var(--muted)", display: "flex", gap: 6, alignItems: "center" }}
          >
            <input
              type="checkbox"
              checked={hideMicrosoft}
              onChange={(e) => setHideMicrosoft(e.target.checked)}
            />
            {L.filterHideMs}
          </label>
        )}
        <div className="remova-manage-tools">
          {(!busy || items.length > 0) && <span className="remova-manage-count">
            {L.manageResultCount(rows.length, items.length)}
          </span>}
          {tab !== "tasks" && <button
            type="button"
            style={css.btnGhost}
            aria-expanded={helpOpen}
            aria-controls={helpId}
            onClick={() => setHelpOpen((open) => !open)}
          >{L.manageHelp}</button>}
          <button type="button" style={css.btnGhost} disabled={locked} onClick={event => { moveReloadFocus(event,searchRef.current); setUncertain(false); void reload(); }}>
            <ToolGlyph name="refresh" size={15} />{L.manageReload}
          </button>
        </div>
      </div>
      {tab !== "tasks" && <div id={helpId} className="remova-manage-help" hidden={!helpOpen}>
        {tab === "startup" ? L.startupHint : L.servicesHint}
      </div>}
      <div title={busy ? L.loadingManage : undefined}>
        <ScanProgressBar progress={progress} onCancel={cancel}
          stages={tab === "startup" ? ["preparing", "registry", "files", "tasks", "services"] : undefined} />
      </div>
      {tab === "tasks" ? (
        <TaskWorkspace rows={rows} scrollRef={scrollRef} busy={locked} emptyLabel={emptyLabel} onSetEnabled={setEnabled} />
      ) : <div
        ref={scrollRef}
        style={{ ...css.scroll, padding: "0 8px", position: "relative" }}
      >
        {emptyLabel && rows.length === 0 && (
          <div style={{ ...css.muted, padding: 28, textAlign: "center" as const }}>
            {emptyLabel}
          </div>
        )}
        {rows.length > 0 && (
          <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
            {virtualizer.getVirtualItems().map((vr) => {
              const it = rows[vr.index];
              if (!it) return null;
              const name = displayName(it);
              const source = tab === "startup" || it.system_service ? entrySource(it, tab, L) : "";
              const summary = entryDescription(it) || source;
              const statusTone = it.enabled ? "var(--ok-ink)" : "var(--muted)";
              return (
                <div
                  key={it.location + it.name}
                  className="remova-manage-row remova-manage-entry"
                  style={{
                    height: vr.size,
                    transform: `translateY(${vr.start}px)`,
                  }}
                >
                  <span className="remova-manage-icon"><ManageItemIcon item={it} glyph={entryGlyph(it, tab)} /></span>
                  <div style={{ flex: 1, minWidth: 0, overflow: "hidden" }}>
                    <div
                      style={{ fontWeight: 600, fontSize: 14 }}
                      className="ell"
                      title={name}
                    >
                      {name}
                    </div>
                    {summary && <div className="ell remova-manage-summary" title={summary}>
                      {summary}
                    </div>}
                  </div>
                  {source && source !== summary && <span className="remova-manage-source ell" title={source}>{source}</span>}
                  <div
                    style={{
                      display: "flex",
                      flexDirection: "column",
                      alignItems: "flex-end",
                      gap: 2,
                      flexShrink: 0,
                      overflow: "hidden",
                    }}
                  >
                    {tab === "startup" && (
                      <span className="remova-manage-status"
                        style={{
                          fontSize: 12,
                          fontWeight: 600,
                          color: statusTone,
                          whiteSpace: "nowrap",
                        }}
                      >
                        {tab === "startup" && uncertain && L.wsPrevious + " · "}{enabledLabel(it, L)}
                      </span>
                    )}
                    {tab === "services" && (
                      <>
                        <span className="remova-manage-status"
                          style={{
                            fontSize: 12,
                            fontWeight: 600,
                            color: it.running ? "var(--ok-ink)" : "var(--muted)",
                            whiteSpace: "nowrap",
                          }}
                        >
                          {runLabel(it, L)}
                        </span>
                        <span style={{ ...css.muted, fontSize: 11, whiteSpace: "nowrap" }}>
                          {L.manageStartType}: {startTypeLabel(it, L)}
                        </span>
                      </>
                    )}
                  </div>
                  <div
                    style={{
                      display: "flex",
                      gap: 6,
                      flexShrink: 0,
                      alignItems: "center",
                    }}
                  >
                    {tab === "services" && (
                      <button
                        style={{
                          ...css.btnSm,
                          height: 32,
                          borderColor: it.running ? "var(--danger)" : "var(--border)",
                          color: it.running ? "var(--danger-text)" : "var(--accent)",
                        }}
                        disabled={locked}
                        title={it.running ? L.confirmStopService(name) : L.confirmStartService(name)}
                        aria-label={`${it.running ? L.manageStop : L.manageStartBtn}: ${name}`}
                        onClick={() => void setRunning(it, !it.running)}
                      >
                        {it.running ? L.manageStop : L.manageStartBtn}
                      </button>
                    )}
                    <button
                      style={{
                        ...css.btnSm,
                        height: 32,
                        borderColor: it.enabled ? "var(--border)" : "var(--accent)",
                        color: it.enabled ? "var(--muted)" : "var(--accent)",
                      }}
                      disabled={locked || (tab === "startup" && uncertain)}
                      aria-label={`${it.enabled ? L.manageDisable : L.manageEnable}: ${name}`}
                      title={tab === "services" && it.enabled ? L.confirmDisableServiceVsStop(name) : undefined}
                      onClick={() => void setEnabled(it, !it.enabled)}
                    >
                      {it.enabled ? L.manageDisable : L.manageEnable}
                    </button>
                    <button
                      type="button"
                      className="remova-manage-more"
                      aria-label={`${L.manageItemDetails} · ${name}`}
                      title={L.manageItemDetails}
                      aria-haspopup="dialog"
                      onClick={() => {
                        // Native dialog focus can announce the title during showModal().
                        flushSync(() => setDetailsItem(it));
                        detailsRef.current?.showModal();
                      }}
                    >…</button>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>}
      {tab !== "tasks" && <dialog ref={detailsRef} className="remova-manage-dialog" aria-labelledby={detailsTitleId}>
        <header>
          {detailsItem && <ManageItemIcon item={detailsItem} glyph={entryGlyph(detailsItem, tab)} />}
          <h2 id={detailsTitleId}>{detailsItem && displayName(detailsItem)}</h2>
          <form method="dialog"><BackButton type="submit" label={L.closePreview} /></form>
        </header>
        {detailsItem && <>
          {entryDescription(detailsItem) && <p>{entryDescription(detailsItem)}</p>}
          <dl>
            <dt>{L.manageDetailSource}</dt><dd>{entrySource(detailsItem, tab, L)}</dd>
            <dt>{L.manageDetailId}</dt><dd>{detailsItem.name}</dd>
            {detailsItem.path && <><dt>{L.manageDetailProgram}</dt><dd>{detailsItem.path}</dd></>}
            <dt>{L.manageDetailLocation}</dt><dd>{detailsItem.location}</dd>
          </dl>
        </>}
      </dialog>}
    </div>
    </>
  );
}
