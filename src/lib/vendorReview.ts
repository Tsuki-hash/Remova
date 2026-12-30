import { api, type VendorReview } from "./api";
import type { InstalledApp } from "../types";
import { t } from "../i18n";
import { captureConfirmIdle, requestConfirm, type ConfirmOptions } from "./confirm";
import { formatError, sourceLabel } from "./format";
import { toast } from "./toast";
import { branch, exportFirst } from "./saveCopy";

function vendorSections(review: VendorReview, backup: boolean, jointCount?: number) {
  const L = t();
  const labels = {
    accounts: L.reviewAccounts, keys: L.reviewKeys, connections: L.reviewConnections,
    messages: L.reviewMessages, database: L.reviewDatabase, saves: L.reviewSaves,
    external: L.reviewExternal, shared: L.reviewShared, unverified: L.reviewUnknown,
  };
  const sections: NonNullable<ConfirmOptions["sections"]> = [];
  const kept = review.reasons.filter(r => r !== "external" && r !== "unverified");
  const unknown = review.reasons.filter(r => r === "external" || r === "unverified");
  if (review.siblings.length) sections.push({ heading: L.reviewVendorOther, text: review.siblings.map(item =>
    [item.name, item.version || L.unknownField, sourceLabel(item.source, L), item.location, item.registration].filter(Boolean).join(" · ")).join("\n") });
  if (kept.length) sections.push({ heading: L.reviewVendorFound,
    text: kept.map(r => labels[r] || L.reviewUnknown).join(" · ") });
  if (unknown.length) sections.push({ heading: L.reviewInspect, text: unknown.map(r => labels[r]).join(" · "), caution: true });
  if (!review.reasons.length) sections.push({ heading: L.reviewInspect, text: L.reviewVendorClean });
  const scope = jointCount === undefined ? (backup ? L.reviewVendorBackup : L.reviewVendorNoBackup)
    : L.reviewJointScope(jointCount, backup);
  sections.push({ heading: L.reviewBackupScope, text: scope });
  sections.push({ heading: L.reviewVendorRisk, text: L.reviewVendorWarning, caution: true });
  return sections;
}

export function vendorOptions(app: InstalledApp, review: VendorReview, backup: boolean, jointCount?: number, onExport?: () => void): ConfirmOptions {
  const L = t();
  const version = app.version || L.unknownField;
  return {
    title: L.reviewVendorTitle,
    message: [L.reviewVendorTarget + " · " + [app.name, version, sourceLabel(app.source,L)].join(" · "),
      app.install_location, app.registry_key?.split("\\").at(-1)].filter(Boolean).join("\n"),
    sections: vendorSections(review, backup, jointCount),
    confirmLabel: L.reviewVendorProceed + " · " + version,
    cancelLabel: L.reviewVendorCancel, danger: true, holdMs: 0,
    actions: [...(review.exportable && onExport ? [branch(L.exportFirst,onExport)] : []), ...review.locations.map(path => ({
      label: L.openLocation + " · " + path,
      run: () => { void api.openPath(path).catch(e => toast.error(formatError(e))); },
    }))],
  };
}

export async function confirmVendor(app: InstalledApp, backup: boolean,
  read?: (work: (id: number) => Promise<VendorReview>, count: (value: VendorReview) => number) => Promise<VendorReview>,
  current = () => true,
  jointTargets?: string[] | (() => string[]),
  signal?: AbortSignal,
  originalStamp?: string,
): Promise<string | undefined> {
  const active = () => !signal?.aborted && current();
  if (!active()) return;
  const idle=captureConfirmIdle();
  const work = (id: number) => api.reviewBeforeUninstall(app, id, originalStamp);
  let review: VendorReview;
  if (read) review = await read(work, r => r.locations.length);
  else {
    let scan: number | undefined;
    let released = false;
    const release = () => {
      if (released || scan === undefined) return;
      released = true;
      void api.cancelAssociationScan(scan).catch(() => {});
    };
    try {
      scan = await api.beginAssociationScan();
      if (!active()) return;
      signal?.addEventListener("abort", release, { once:true });
      review = await work(scan);
    } catch (error) {
      if (!active()) return;
      throw error;
    } finally {
      signal?.removeEventListener("abort", release);
      release();
    }
  }
  if (!active() || !review.id || !idle()) return;
  if (originalStamp && originalStamp !== review.stamp) throw new Error("personal:identity");
  let exporting=false;
  const targets=typeof jointTargets==="function"?jointTargets():jointTargets;
  const ok = await requestConfirm({ ...vendorOptions(app, review, backup, targets?.length,()=>{exporting=true;}),
    targets, ...(signal && { signal }) });
  if (exporting && active()) {
    if (await exportFirst(app,{vendorReview:review.id},active,signal) && active()) {
      if (!review.stamp) throw new Error("personal:identity");
      return confirmVendor(app,backup,read,current,jointTargets,signal,review.stamp);
    }
    return;
  }
  if (ok && active()) return review.id;
}
