import {processedLabel} from "./spaceMeter";
import { t, formatSize } from "../i18n";
import type { FullCleanupReport } from "../types";

/** A zero floor without complete measurements cannot establish an empty result. */
export function reportSizes(report: FullCleanupReport, markdown = false) {
  const old=legacySizes(report,markdown);
  if (!report.processed) return old ? old+" · "+(markdown?"Original estimate":t().oldEstimate) : "";
  return [processedLabel(report.processed,markdown),old].filter(Boolean).join(" · ");
}

function legacySizes(report:FullCleanupReport,markdown:boolean){
  const partial = report.size_incomplete;
  if (!report.reclaimed_kb && !report.kept_kb && !report.delayed_kb &&
      !partial?.reclaimed && !partial?.kept && !partial?.delayed) return "";
  const L = t();
  const size = (kb?: number, incomplete?: boolean) => {
    if (kb === undefined || (incomplete && kb === 0)) return markdown ? "unknown" : L.reportSizeUnknown;
    const value = markdown || !kb ? kb + " KB" : formatSize(kb);
    return incomplete ? "≥ " + value : value;
  };
  const removed = size(report.reclaimed_kb, partial?.reclaimed);
  const kept = size(report.kept_kb, partial?.kept);
  const waiting = size(report.delayed_kb, partial?.delayed);
  if (markdown) return "Estimated sizes · Deleted " + removed + " · Protected " + kept + " · Deferred " + waiting;
  const total = L.reportReclaimedKept(removed, kept);
  return report.delayed || report.delayed_kb || partial?.delayed
    ? total + " · " + L.reportPendingKb(waiting) : total;
}
