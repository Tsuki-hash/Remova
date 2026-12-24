import { api, type VendorReview } from "./api";
import type { InstalledApp } from "../types";
import { t } from "../i18n";
import { requestConfirm } from "./confirm";
import { formatError, sourceLabel } from "./format";
import { toast } from "./toast";

export function vendorCopy(app: InstalledApp, review: VendorReview, backup: boolean) {
  const L = t();
  const labels = {
    accounts: L.reviewAccounts, keys: L.reviewKeys, connections: L.reviewConnections,
    messages: L.reviewMessages, database: L.reviewDatabase, saves: L.reviewSaves,
    external: L.reviewExternal, shared: L.reviewShared, unverified: L.reviewUnknown,
  };
  return [
    [L.reviewVendorTarget, [app.name, app.version, sourceLabel(app.source, L)].filter(Boolean).join(" · "),
      app.install_location || app.registry_key].join("\n"),
    review.siblings.length && [L.reviewVendorOther, ...review.siblings].join("\n"),
    review.reasons.length ? [L.reviewVendorFound, ...review.reasons.map(r => "• " + (labels[r] || L.reviewUnknown))].join("\n")
      : L.reviewVendorClean,
    L.reviewVendorWarning,
    backup ? L.reviewVendorBackup : L.reviewVendorNoBackup,
  ].filter(Boolean).join("\n\n");
}

export async function confirmVendor(app: InstalledApp, backup: boolean,
  read?: (work: (id: number) => Promise<VendorReview>, count: (value: VendorReview) => number) => Promise<VendorReview>,
  current = () => true,
): Promise<string | undefined> {
  const work = (id: number) => api.reviewBeforeUninstall(app, id);
  let review: VendorReview;
  if (read) review = await read(work, r => r.locations.length);
  else {
    const scan = await api.beginAssociationScan();
    try { review = await work(scan); }
    finally { void api.cancelAssociationScan(scan).catch(() => {}); }
  }
  if (!current() || !review.id) return;
  const L = t();
  const ok = await requestConfirm({
    title: L.reviewVendorTitle, message: vendorCopy(app, review, backup),
    confirmLabel: L.reviewVendorProceed, cancelLabel: L.reviewVendorCancel, danger: true, holdMs: 0,
    actions: review.locations.map(path => ({
      label: L.openLocation + " · " + path,
      run: () => { void api.openPath(path).catch(e => toast.error(formatError(e))); },
    })),
  });
  if (ok && current()) return review.id;
}
