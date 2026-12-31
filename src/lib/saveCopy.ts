import type { InstalledApp } from "../types";
import { t } from "../i18n";
import { api, type ConfigGrant, type CopyReport } from "./api";
import { captureConfirmIdle, getConfirm, requestConfirm, requestConfirmEx, settleConfirm } from "./confirm";
import { formatError, sourceLabel } from "./format";
import { toast } from "./toast";

export function copyMessage(error: unknown) {
  const L = t();
  switch (String(error).replace(/^Error: /,"")) {
    case "copy:busy": return L.copyBusy;
    case "copy:private": return L.copyPrivate;
    case "copy:folder": case "copy:scope": return L.copyFolder;
    case "copy:unsupported": return L.copyUnsupported;
    case "copy:cancel": return L.copyCancelled;
    case "config:missing": return L.configMissing;
    case "config:shared": return L.configShared;
    case "config:unsupported": return L.configIneligible;
    case "config:read": case "copy:source": case "copy:write": return L.copyFailed;
    case "config:stale": case "personal:changed": case "copy:account": case "copy:changed": return L.copyStale;
    default: return L.copyUnknown;
  }
}

export function branch(label: string, choose: () => void) {
  return { label, run: () => {
    const dialog = getConfirm();
    if (!dialog) return;
    choose();
    settleConfirm(false,dialog.id);
  }};
}

export const openCopyFolder = (folder: string) => ({
  label:t().copyOpen,
  run:()=>{ void api.openPath(folder).catch(e=>toast.error(formatError(e))); }
});

/** Settling a progress dialog requests cancellation. Only the native reply
 * decides whether a copy was already committed. */
export async function runCopy(kind:"config"|"member", name:string,
  start:(id:string)=>Promise<CopyReport>, signal?:AbortSignal) {
  const L=t();
  if (signal?.aborted || getConfirm()) throw new Error("copy:cancel");
  const id=crypto.randomUUID();
  const progress=new AbortController();
  let running=false;
  let requested=false;
  const stop=()=>{
    if(!running || requested)return;
    requested=true;
    toast.info(t().copyStopping);
    void api.cancelCopy(kind,id).catch(()=>{});
  };
  // Deliver owner cancellation immediately. Dialog settlement runs later
  // and can race the native reply in the same event loop turn.
  const abort=()=>{stop();progress.abort();};
  signal?.addEventListener("abort",abort,{once:true});
  void requestConfirmEx({title:L.copyProgress,message:name,progress:true,cancelLabel:L.copyStop,
    signal:progress.signal}).then(stop);
  try {
    if(signal?.aborted)throw new Error("copy:cancel");
    running=true;
    return await start(id);
  } finally {
    running=false;
    signal?.removeEventListener("abort",abort);
    progress.abort();
  }
}

/** The only positive outcome here is to request a fresh review. */
export async function exportFirst(app:InstalledApp,grant:ConfigGrant,current:()=>boolean,signal?:AbortSignal) {
  const idle=captureConfirmIdle();
  const active=()=>!signal?.aborted && current() && !getConfirm();
  let preview:Awaited<ReturnType<typeof api.previewConfigExport>> | undefined;
  let report:CopyReport|undefined;
  let submitted:string|undefined;
  let message: string;
  try {
    try {
      preview=await api.previewConfigExport(app,grant);
      if (!active() || !idle()) return false;
      const {id,name,bytes}=preview;
      const L=t();
      const choice=await requestConfirmEx({title:L.exportFirst,signal,
        message:[app.name+" · "+app.version+" · "+sourceLabel(app.source,L), L.exportHelp, L.copyIndependent].join("\n\n"),
        checkbox:{label:name+" · "+bytes.toLocaleString()+" B",required:true,defaultChecked:false},
        confirmLabel:L.copyChoose,cancelLabel:L.copyReturn});
      if (!active()) return false;
      if (!choice.ok || !choice.checked) return true;
      report=await runCopy("config",name,op=>{
        submitted=op;
        return api.exportConfig(id,name,op);
      },signal);
      const item=report.items[0];
      const labels=t();
      message=item?.state==="saved" ? labels.copyExported : item?.state==="skipped" ? (item.reason ? copyMessage(item.reason) : labels.copySkipped) :
        item?.state==="unverified" ? labels.copyUnknown : copyMessage(item?.reason);
    } catch(error) {
      message=copyMessage(error);
      if(!preview && message===t().copyUnknown) message=t().copyStale;
    }
    const saved=report?.items[0]?.state==="saved";
    if(!active() || (!preview && !idle())) {
      // Losing the right to resume this uninstall cannot revoke a completed
      // copy. Keep the receipt outside the dialog owned by a later action.
      if(submitted) {
        const receipt={sticky:true,copy:true,channel:submitted,detail:preview?.name,
          action:report?.folder ? openCopyFolder(report.folder) : undefined};
        if(saved)toast.success(message,receipt);
        else toast.info(message,receipt);
      }
      return false;
    }
    const L=t();
    return await requestConfirm({title:L.exportFirst, message, signal,
      actions:report?.folder ? [openCopyFolder(report.folder)] : [],
      confirmLabel:saved ? L.copyReturn : L.configAbandon, cancelLabel:L.cancel});
  } finally {
    if(preview) await api.closeConfigExport(preview.id);
  }
}
