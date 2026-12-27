import { api } from "./api";
import { t } from "../i18n";
import { requestConfirmEx } from "./confirm";
import { toast } from "./toast";
import { formatError } from "./format";

// Match complete backend refusals. A registry value, path or diagnostic
// embedded in another error must never turn into an elevation offer.
const adminRefusals = new Set([
  "administrator privileges are required for machine-wide records",
  "administrator privileges are required to delete firewall rules",
  "administrator privileges are required to analyze the component store",
]);
export function needsAdminRights(error: unknown): boolean {
  const raw = error instanceof Error ? error.message : String(error);
  return adminRefusals.has(raw.trim().toLowerCase());
}

/** Unknown is not a refusal; leave the decision to the backend in that case. */
export async function isKnownNonElevated(): Promise<boolean> {
  try {
    return (await api.isElevated()) === false;
  } catch {
    return false;
  }
}

/**
 * Offer an elevated restart before an admin-only action or after an admin-rights refusal.
 * The caller supplies the feature-specific reason. Returns true when the restart was initiated.
 */
export async function offerElevatedRestart(message: string, signal?: AbortSignal): Promise<boolean> {
  if (signal?.aborted) return false;
  const L = t();
  const { ok } = await requestConfirmEx({
    ...(signal && {signal}),
    title: L.elevateAskTitle,
    message,
    confirmLabel: L.elevateAskOk,
  });
  if (!ok || signal?.aborted) return false;
  try {
    await api.elevateRestart();
    return true;
  } catch (e) {
    toast.error(formatError(e, "elevate"));
    return false;
  }
}
