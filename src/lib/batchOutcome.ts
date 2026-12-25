import type { FullCleanupReport, OfficialUninstallResult } from "../types";
import { t } from "../i18n";
import { hasHistorySaveWarning } from "./cleanupFeedback";

/** Keep identity-free warnings independent of the delivery path. */
export function saveWarnings(report?: FullCleanupReport, exit?: OfficialUninstallResult | null) {
  return {
    ...(report && hasHistorySaveWarning(report) && { historyWarning: t().cleanupHistorySaveFailed }),
    ...((report?.review_record_failed || exit?.review_record_failed) && { reviewRecordFailed: true }),
    ...((report?.reboot_gate_persisted === false || exit?.reboot_gate_persisted === false) && { gateSaveFailed: true }),
  };
}
