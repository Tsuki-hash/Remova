import { formatInstallDate } from "../lib/decision";
import { ToolPageHeader } from "./ToolPage";
import { ToolEmpty } from "./MoreToolCard";
import { confirmVendor } from "../lib/vendorReview";
import { BackButton } from "./ui/BackButton";
import { useEffect, useState, useRef, useMemo, useLayoutEffect } from "react";
import { InstallHealthResults, type HealthView } from "./InstallHealthResults";
import type { InstallHealth } from "../lib/installHealth";
import { panelWrites, usePanelWrites } from "../hooks/usePanelWrites";
import { onVendorChange } from "../lib/pendingSources";
import { panelSource, usePanelRead } from "../hooks/usePanelRead";
import { InstalledAppIcon } from "./AppIcon";
import { api } from "../lib/api";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import { formatError } from "../lib/format";
import { diagnostic, publishDiagnostic } from "../hooks/useDiagnostic";
import { installIdentity } from "../lib/batchSelection";
import { backendErrorText, uninstallNeedsRestart } from "../lib/backendText";
import { isKnownNonElevated, needsAdminRights, offerElevatedRestart } from "../lib/elevate";
import { notifyUninstall, observeVendor, uninstallFeedback } from "../lib/uninstallFeedback";
import { toast } from "../lib/toast";
import { getConfirm, requestConfirmEx } from "../lib/confirm";
import type { BrokenInstall } from "../types";
import { normalizeScan } from "../lib/scopedScan";
import { appKey } from "../lib/appKey";
import { ActionResult, actionResults } from "./ActionResult";
import { ScanCompletenessNotice } from "./ScanCompletenessNotice";

/** A record is its registration and its product code. Two registrations can
 * share a product code, so neither alone names the record the user chose. */
const results = actionResults();
const recordWrites = panelWrites<{
  row: BrokenInstall; position?: number; phase: "review" | "vendor" | "remove";
}>();
const scanBroken = async () => normalizeScan(await api.brokenInstalls());
// Opening a panel may join another initial read. Confirmation, explicit
// reloads and post-write checks always have their own observation window.
type Inventory=Awaited<ReturnType<typeof scanBroken>> & {health?:InstallHealth};
const brokenSource = panelSource<Inventory>(scanBroken);
const openPanels=new Set<()=>void>();
function useInventory(unified:boolean){
  const [early,setEarly]=useState<InstallHealth>();
  const controller=useRef<AbortController|null>(null);
  const source=useMemo(()=>unified?panelSource<Inventory>(async()=>{
    controller.current?.abort();
    const read=new AbortController();
    controller.current=read;
    setEarly(undefined);
    const current=()=>controller.current===read && !read.signal.aborted;
    try{
      const health=await api.scanInstallHealth(read.signal,data=>{
        if(current())setEarly({...data,pending:true,items:[],retry:[],
          products:data.products.map(p=>({...p,action:null}))});
      });
      if(current())setEarly(undefined);
      return {...normalizeScan(health),health};
    }catch(error){
      const reason=String(error).replace(/^Error: /,"");
      // Only the still-current worker's partial evidence can survive
      // transport failure. Losing visibility invalidates even its names.
      if(current() && (reason==="inventory:rules" || reason.startsWith("scan:") ||
          reason==="inventory:stale" || reason==="inventory:expired" || reason==="AbortError")){
        setEarly(undefined);
      }
      throw error;
    }finally{
      if(controller.current===read)controller.current=null;
    }
  }):brokenSource,[unified]);
  useLayoutEffect(()=>{
    const refresh=()=>source.refresh();
    openPanels.add(refresh);
    return ()=>{
      openPanels.delete(refresh);
      controller.current?.abort();
    };
  },[source]);
  return {source,early,setEarly};
}
const machine=(r:BrokenInstall)=>r.cleanup?.some(k=>/^HKLM/i.test(k.path));
const recordKey = (row: BrokenInstall) => `${appKey(row.app)}\0${row.guid}`;
const recordContext = ({app}: BrokenInstall) =>
  [app.version, app.publisher, formatInstallDate(app.install_date), app.source, app.registry_key].filter(Boolean).join(" · ");
const recordDetails = (row: BrokenInstall, labels: ReturnType<typeof t>, position?: string) =>
  [position, recordContext(row), labels.brokenInstallsTarget(row.app.install_location, row.guid)]
    .filter(Boolean).join("\n");
const selectedDetails = (row: BrokenInstall, labels: ReturnType<typeof t>, position?: number) =>
  recordDetails(row, labels, position ? labels.brokenSelectedPosition(position) : undefined);
const sameRecord = (a: BrokenInstall, b: BrokenInstall) =>
  recordKey(a) === recordKey(b) && a.app.version === b.app.version &&
  a.app.install_location === b.app.install_location && a.app.publisher === b.app.publisher &&
  a.app.install_date === b.app.install_date;

/**
 * M1 (SOP §9.7): an MSI product whose install directory was deleted by hand
 * keeps its Uninstall record, so Programs & Features can no longer remove it.
 * Detection is read-only; the first action is re-running the vendor uninstaller.
 */
export function BrokenInstallsPanel({
  onClose,
  onError,
  readInventory = api.listApps,
  entry,
}: {
  entry?: HealthView;
  readInventory?: () => Promise<import("../types").InstalledAppsSnapshot | undefined>;
  onClose: () => void;
  onError: (msg: string, render?: () => string) => void;
}) {
  const L = t();
  const writes = usePanelWrites(recordWrites, "broken");
  const {source,early,setEarly}=useInventory(!!entry);
  const [view,setView]=useState<HealthView>(entry??"broken");
  const [chosen,choose]=useState<number>();
  const from=useRef<HTMLButtonElement|null>(null);
  const detail=useRef<HTMLDivElement|null>(null);
  const heading=useRef<HTMLHeadingElement>(null);
  useLayoutEffect(()=>{
    if(chosen!==undefined)detail.current?.focus();
    else if(from.current){
      from.current.focus();
      from.current=null;
    }
  },[chosen]);
  const closeRecord=()=>{
    writes.retire();
    choose(undefined);
  };
  const showMsi=view==="msi" && chosen===undefined;
  // Every newer inventory (including a vendor exit or a failed refresh)
  // retires preflight checks and dialogs. Dispatched results remain valid.
  const { result, setResult, setLoadError, failRead, loadError, mounted, reading, scan, afterWrite } =
    usePanelRead(source,onError,{clearOnStart:!!entry,onStart:()=>{
      writes.retire();setEarly(undefined);choose(undefined);
    }});
  const health=reading || loadError ? early : result?.health;
  const retryRead=(event:React.MouseEvent<HTMLButtonElement>)=>{
    if(document.activeElement===event.currentTarget)heading.current?.focus();
    void scan();
  };
  const eligible=(r:BrokenInstall)=>!entry || (!!result?.health && chosen!==undefined && result.items[chosen]===r &&
    result.health.products.some(p=>p.action===chosen && !p.conflict && !p.hidden));
  const canRetry=(r:BrokenInstall)=>eligible(r) && !!r.retry_stamp && !r.observing && (!entry ||
    (chosen!==undefined && result?.health?.retry.includes(chosen)));
  const refreshAfterWrite=(next?:(value:Inventory)=>void)=>{
    if(!mounted.current){openPanels.forEach(refresh=>refresh());return;}
    afterWrite(next);
  };
  useEffect(() => onVendorChange(() => { void scan(); }), [scan]);
  const rows = result?.items;
  const canRemove = (row: BrokenInstall) => eligible(row) && !row.observing && !!row.cleanup?.length &&
    result?.completeness.status === "complete" && !result.completeness.failed_roots.length;
  const running = writes.progress;
  // A new inventory can reuse both the registration key and product code.
  // Only the unique, confirmed record may inherit a row-level activity label.
  const activeRow = running && rows?.filter(row => sameRecord(running.row,row));
  const identified = activeRow?.length === 1 ? activeRow[0] : undefined;
  const normalized = (value: string) => value.replace(/\s+/g," ").trim();
  const showIdentity = running && (!identified ||
    rows?.some(row => row !== identified && normalized(row.app.name) === normalized(running.row.app.name)));
  const busy = reading || writes.busy;
  const restoreFocus=useRef<{button:HTMLButtonElement;row:BrokenInstall}|null>(null);
  useLayoutEffect(()=>{
    if(busy || !restoreFocus.current)return;
    const {button,row}=restoreFocus.current;
    restoreFocus.current=null;
    const doc=button.ownerDocument;
    if(!button.isConnected || button.disabled || !rows?.includes(row) || !eligible(row) ||
        getConfirm() || doc.querySelector('dialog[open], [aria-modal="true"]'))return;
    if(doc.activeElement===doc.body || doc.activeElement===detail.current)button.focus();
  });
  const labelFor = (action: string, item: BrokenInstall) =>
    L.brokenInstallsActionFor(action, item.app.name, item.app.install_location, item.guid);
  const keyFor = (item: BrokenInstall) => normalized(labelFor("",item));
  const counts = new Map<string,number>();
  for (const item of rows ?? []) {
    const id=keyFor(item);
    counts.set(id,(counts.get(id) ?? 0) + 1);
  }
  const positionOf = (item:BrokenInstall, index:number) =>
    counts.get(keyFor(item)) === 1 ? undefined : index + 1;
  // A rescan may reorder or replace records. Only a unique match can
  // borrow the current row number. Receipts refer to the original list.
  const currentPosition = identified && rows ? positionOf(identified, rows.indexOf(identified)) : undefined;
  const progressDetails = running && showIdentity && (identified
    ? recordDetails(running.row, L, currentPosition ? L.brokenRecordPosition(currentPosition) : undefined)
    : selectedDetails(running.row, L, running.position));
  const actionName = (action:string,item:BrokenInstall,index:number) => {
    const label=labelFor(action,item);
    // Only a hint for this list. Requests still use the confirmed record.
    const position = positionOf(item,index);
    return position ? [label,recordContext(item),L.brokenRecordPosition(position)].join(" · ") : label;
  };

  const prepare = async (row:BrokenInstall, button:HTMLButtonElement, options: Parameters<typeof requestConfirmEx>[0]) => {
    const operation = writes.begin();
    if (!operation) return;
    try {
      const {ok} = await requestConfirmEx({...options, signal:operation.signal});
      if (ok && !operation.signal.aborted && mounted.current) return operation;
      if (!operation.signal.aborted && mounted.current) restoreFocus.current={button,row};
    } catch (error) {
      if (!operation.signal.aborted && mounted.current) publishDiagnostic(onError, diagnostic(error));
    }
    operation.finish();
  };

  const rerun = async (row: BrokenInstall, button: HTMLButtonElement, position?: number) => {
    const original = row.retry_stamp;
    if (busy || !original || !canRetry(row) || !rows) return;
    // The rows on screen may predate a restore of the install directory, and
    // the MSI path runs with /qn — no Windows confirmation appears afterwards.
    // State the app and the silent start, then re-check the record itself.
    // Two records can share a display name; the path and product code say
    // which one this action is for.
    const target = L.brokenInstallsTarget(row.app.install_location, row.guid);
    const operation = await prepare(row,button,{
      title: L.brokenInstallsRerun,
      message: L.brokenInstallsRerunConfirm(row.app.name, target),
      targets: [selectedDetails(row,L,position)],
      targetsLabel: L.actionDetails,
      confirmLabel: L.brokenInstallsRerun,
      danger: true,
    });
    if (!operation || operation.signal.aborted) return;
    const {signal} = operation;
    const current = () => !signal.aborted && mounted.current;
    operation.describe({row,position,phase:"review"});
    let dispatched: ReturnType<typeof results.begin> | undefined;
    try {
      const latest = await scanBroken();
      if (!current()) return;
      if(!entry)setResult(latest);
      // A scan that cannot confirm the record no longer proves the directory is
      // missing, so the entry stays closed until a clean scan says otherwise.
      // The product code alone is not the record: another registration can
      // carry it, and handing that one the confirmed action would run an
      // uninstaller the user never chose. Only the record still listed once.
      const confirmed = latest.items.filter((r) => sameRecord(r, row));
      const candidate = confirmed.length === 1 ? confirmed[0] : undefined;
      const complete = latest.completeness.status === "complete" && !latest.completeness.failed_roots.length;
      const inventory = complete && candidate?.retry_stamp === original && !candidate.observing
        ? await readInventory() : undefined;
      if (!current()) return;
      if (!complete || !candidate || (entry && installIdentity(row.app)!==installIdentity(candidate.app)) || inventory?.completeness.status !== "complete" || inventory.completeness.failed_roots.length ||
          inventory.apps.filter(app => appKey(app) === appKey(candidate.app)).length !== 1 ||
          !inventory.apps.some(app => installIdentity(app) === installIdentity(candidate.app))) {
        results.show(labels => ({subject:row.app.name, message:labels.brokenInstallsRerunStale, error:true,
          detail:selectedDetails(row,labels,position)}));
        toast.info(t().brokenInstallsRerunStale);
        if(entry)void scan();
        return;
      }
      const review = await confirmVendor(candidate.app, false, undefined, current, undefined, signal, original);
      if (!current()) return;
      if (!review) {
        // The legacy list adopts the rechecked row. The diagnostic view
        // retains its original snapshot until a new scan is requested.
        restoreFocus.current={button,row:entry?row:candidate};
        return;
      }
      if (!operation.dispatch({row,position,phase:"vendor"})) return;
      // Starting a check must not retire an earlier vendor observation.
      // Commit ownership only when this exact uninstaller is dispatched.
      const show = results.begin();
      dispatched = show;
      const result = await api.officialUninstall(candidate.app, review);
      const publish = (remains: boolean, resultToShow = result) => show(labels => {
        const result = resultToShow;
        const outcome = uninstallFeedback(result);
        const summary = outcome.kind === "success" ? labels.brokenInstallsRerunOk :
          outcome.detail ? labels.brokenInstallsFailed(outcome.detail) : outcome.message;
        return {
          subject:row.app.name,
          message:[summary, result.review_record_failed && labels.pendingReviewSaveFailed].filter(Boolean).join(" "),
          error:outcome.kind === "error" || result.review_record_failed,
          restart:result.reboot_initiated || uninstallNeedsRestart(result.message) || result.message.startsWith("vendor:"),
          detail:[selectedDetails(row,labels,position), remains && labels.brokenInstallsStillBroken]
            .filter(Boolean).join("\n"),
        };
      }, resultToShow !== result);
      publish(false);
      notifyUninstall(result);
      observeVendor(candidate.app, result.operation_id, late => publish(false, late),
        () => publish(false, {...result, message:"vendor:wait"}));
      // A new inventory is independent of the vendor outcome. Its failure
      // must not replace a restart warning or turn it into an uninstall error.
      // The write is over. Only the current inventory request owns the
      // loading state, whichever order the two follow-up reads finish in.
      refreshAfterWrite(next => {
        if (uninstallFeedback(result).kind === "error" && !result.reboot_initiated &&
            next.items.some(r => sameRecord(r,row)) && publish(true)) {
          toast.info(t().brokenInstallsStillBroken);
        }
      });
    } catch (e) {
      // Preparation belongs to the open panel. Only a dispatched action
      // can deliver its outcome to a panel opened later.
      if (!dispatched && !current()) return;
      (dispatched ?? results.show)(labels => ({subject:row.app.name,message:formatError(e),error:true,
        detail:selectedDetails(row,labels,position)}));
      if (!mounted.current) return;
      if (!dispatched) {
        failRead(e);
      } else {
        const message = diagnostic(e);
        // A later successful scan cannot retire a failed uninstall.
        setResult(null);
        setLoadError(message);
        publishDiagnostic(onError, message);
      }
    } finally {
      operation.finish();
    }
  };

  const remove = async (row: BrokenInstall, button: HTMLButtonElement, position?: number) => {
    if (busy || !canRemove(row)) return;
    const vault=!!result?.health?.backup_requires_admin;
    if(entry && (machine(row) || vault)){
      const checking=writes.begin();
      if(!checking)return;
      try{
        if(await isKnownNonElevated()){
          if(!checking.signal.aborted)await offerElevatedRestart(machine(row)?t().healthAdmin:t().healthVault,checking.signal);
          if(!checking.signal.aborted)restoreFocus.current={button,row};
          return;
        }
        if(checking.signal.aborted)return;
      }finally{checking.finish();}
    }
    const L=t();
    const operation = await prepare(row,button,{
      title: L.brokenInstallsRemove,
      message: L.brokenInstallsRemoveConfirm(
        row.app.name,
        L.brokenInstallsTarget(row.app.install_location, row.guid),
      ),
      targets: row.cleanup?.map(key => key.path),
      targetContext: [recordContext(row), position && L.brokenSelectedPosition(position)].filter(Boolean).join(" · "),
      confirmLabel: L.brokenInstallsRemove,
      danger: true,
    });
    if (!operation || !operation.dispatch({row,position,phase:"remove"})) return;
    const {signal} = operation;
    const show = results.begin();
    try {
      const report = await api.cleanupBrokenInstall(row);
      show(labels => ({
        subject: row.app.name,
        report: {
          ...report,
          failed: report.failed.map(line => line.replace(
            /: (broken:[a-z_]+|inventory:rules|broken install record no longer present)$/,
            (_, reason: string) => " · " + formatError(reason),
          )),
        },
        detail: selectedDetails(row,labels,position),
      }));
      if (report.failed.length > 0) {
        toast.error(t().brokenInstallsRemovePartial(report.failed.length), {
          detail: report.backup_dir,
        });
      } else {
        toast.success(t().brokenInstallsRemoveOk, { detail: report.backup_dir });
      }
      refreshAfterWrite();
    } catch (e) {
      // Match the raw refusal — formatError would already localize it away.
      const raw = typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
      show(labels => ({ subject:row.app.name, error:true,
        message:needsAdminRights(raw) ? labels.brokenInstallsNeedAdmin : labels.brokenInstallsRemoveFailed(backendErrorText(formatError(e))),
        detail:selectedDetails(row,labels,position) }));
      if (needsAdminRights(raw)) {
        if (signal.aborted) toast.error(t().brokenInstallsNeedAdmin);
        else await offerElevatedRestart(t().brokenInstallsNeedAdmin, signal);
      } else {
        toast.error(t().brokenInstallsRemoveFailed(backendErrorText(formatError(e))));
      }
    } finally {
      operation.finish();
    }
  };

  return (
    <section style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }}
      data-scan-state={busy ? "pending" : loadError ? "failed" : result?.completeness.status ?? "unknown"}>
      <ToolPageHeader tool={entry??"broken"} titleRef={heading} title={showMsi?L.msiTitle:L.brokenInstallsTitle}
        headline={showMsi?L.introMsi:L.introBroken}
        hint={showMsi?L.introMsiHint:L.introBrokenHint} art="report"
        back={<BackButton onClick={chosen===undefined?onClose:closeRecord} />}>
        <div style={{ marginLeft: "auto", display: "flex", gap: 8 }}>
          <button style={{ ...css.btnGhost, height: 30 }} disabled={busy} onClick={retryRead}>
            {L.manageReload}
          </button>
        </div>
      </ToolPageHeader>
      {running && <div role="status" style={{...css.muted,...css.exactText}}>
        <span>{running.row.app.name} · {running.phase === "review" ? L.brokenInstallsVerifying
          : running.phase === "remove" ? L.brokenInstallsRemoving : L.brokenInstallsRunning}</span>
        {progressDetails && <div style={css.exactTarget}>{progressDetails}</div>}
      </div>}
      <ActionResult source={results} returnTo={heading}/>
      {entry && health && <div hidden={chosen!==undefined}><InstallHealthResults data={health} busy={busy} view={view}
        interruptedRead={!!loadError} refresh={retryRead} change={value=>{closeRecord();setView(value);}}
        review={(id,button)=>{writes.retire();from.current=button;choose(id);}}/></div>}
      {result && <ScanCompletenessNotice completeness={result.completeness} />}
      {loadError ? (
        <div role="alert" style={{ ...css.muted, padding: "10px 0", color: "var(--danger)" }}>
          {loadError}{" "}
          <button style={{ ...css.btnGhost, height: 26 }} onClick={retryRead}>
            {L.manageReload}
          </button>
        </div>
      ) : entry && health && chosen===undefined ? null : !rows ? (
        <div role="status" style={{ ...css.muted, padding: "10px 0" }}>{L.loadingGeneric}</div>
      ) : rows.length === 0 ? (
        result.completeness.status === "complete" && <ToolEmpty>{L.brokenInstallsEmpty}</ToolEmpty>
      ) : (
        <div className="tool-results" ref={detail} tabIndex={entry?-1:undefined}>
          {rows.map((row,index) => entry && chosen!==index?null:(
            <div
              key={recordKey(row)} className="tool-record"
            >
              <InstalledAppIcon app={row.app} />
              <div className="tool-record-text">
                <div style={{ ...css.exactText, fontWeight: 600 }}>{row.app.name}</div>
                <div style={{ ...css.muted, fontSize: 11.5 }}>
                  {L.brokenInstallsMissingDir}:{" "}
                  <span style={css.exactTarget}>{row.app.install_location}</span>
                </div>
                <details className="remova-tool-row-detail">
                  <summary>{L.brokenInstallsGuid}{counts.get(keyFor(row)) !== 1 && " · "+L.brokenRecordPosition(index+1)}</summary>
                  <span style={css.exactTarget}>{row.guid} · {recordContext(row)}</span>
                </details>
                {row.observing ? <span role="status">{L.brokenInstallsWaiting}</span> :
                  !canRemove(row) && <span style={css.muted}>{L.brokenOwnerUnverified}</span>}
              </div>
              <div className="remova-tool-actions">
                {/* The visible label is the action; the accessible name also
                    says which record, for same-named products. */}
                <button
                  style={{ ...css.btn, height: 28, fontSize: 12, opacity: busy || !canRetry(row) ? 0.5 : 1 }}
                  disabled={busy || !canRetry(row)}
                  aria-label={actionName(L.brokenInstallsRerun,row,index)}
                  onClick={event => void rerun(row,event.currentTarget,positionOf(row,index))}
                >
                  {row === identified && running?.phase === "vendor" ? L.brokenInstallsRunning : L.brokenInstallsRerun}
                </button>
                {entry && canRemove(row) && (machine(row)||result?.health?.backup_requires_admin) &&
                  <span style={css.muted}>{machine(row)?L.healthAdmin:L.healthVault}</span>}
                {entry && !canRemove(row) && !canRetry(row) && !row.observing && <span>{L.healthNoAccess}</span>}
                <button
                  style={{ ...css.btnGhost, height: 28, color: "var(--danger-text)" }}
                  disabled={busy || !canRemove(row)}
                  aria-label={actionName(L.brokenInstallsRemove,row,index)}
                  onClick={event => void remove(row,event.currentTarget,positionOf(row,index))}
                >
                  {L.brokenInstallsRemove}
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
