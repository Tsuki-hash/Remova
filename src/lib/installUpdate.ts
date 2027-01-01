import { check } from "@tauri-apps/plugin-updater";
import { api } from "./api";
import { acquireUpdateSlot, updateSlotAvailable, UPDATE_BUSY } from "./nativeActivity";
import { formatError } from "./format";
import { captureConfirmIdle, requestConfirm } from "./confirm";
import { t } from "../i18n";
import { compareSemver } from "../semver";
import type { UpdateInfo } from "./updateCheck";

export type UpdateProgress = { phase: "checking" | "downloading" | "installing"; percent?: number };

// A window decision can be open independently of the shared confirmation
// store. Recheck both hosts after each asynchronous eligibility check.
function canContinue(signal: AbortSignal, idle: () => boolean) {
  return !signal.aborted && idle() &&
    (typeof document === "undefined" || !document.querySelector('dialog[open], [aria-modal="true"]'));
}

export async function installUpdate(
  info: UpdateInfo,
  busyRef: { current: boolean },
  isMonitoring: () => boolean,
  onProgress: (progress: UpdateProgress | null) => void,
  signal: AbortSignal = new AbortController().signal,
): Promise<void> {
  if (signal.aborted) return;
  if (busyRef.current || isMonitoring()) throw new Error(UPDATE_BUSY);
  if (!info.installInApp) throw new Error("update:manual_only_type");
  const canPrompt = captureConfirmIdle();
  const eligible = await api.onlineUpdateSupported();
  if (!canContinue(signal, canPrompt)) return;
  if (busyRef.current || isMonitoring() || !updateSlotAvailable()) throw new Error(UPDATE_BUSY);
  if (!eligible) throw new Error("update:manual_only_env");
  const L = t();
  if (!(await requestConfirm({
    signal,
    title: `${L.versionInstall} v${info.version}`,
    message: info.channel === "portable" ? L.versionPortableConfirm :
      info.channel === "msi" ? L.versionMsiConfirm : L.versionInstallConfirm,
    confirmLabel: L.versionInstallClose,
    cancelLabel: L.cancel,
  }))) return;
  // Recheck after confirmation. No other dialog may inherit this approval.
  if (signal.aborted) return;
  if (busyRef.current || isMonitoring()) throw new Error(UPDATE_BUSY);
  // Reserve synchronously after approval. Closing the confirmation wakes the
  // analysis queue, which must not race the following eligibility round trip.
  const stillIdle = captureConfirmIdle();
  const release = acquireUpdateSlot();
  if (!release) throw new Error(UPDATE_BUSY);
  busyRef.current = true;
  let update: Awaited<ReturnType<typeof check>> = null;
  let verified: Awaited<ReturnType<typeof api.downloadVerifiedUpdate>> | undefined;
  try {
    const supported = await api.onlineUpdateSupported();
    if (!canContinue(signal, stillIdle)) return;
    if (!supported) throw new Error("update:manual_only_env");
    if (isMonitoring()) throw new Error(UPDATE_BUSY);
    onProgress({ phase: "checking" });
    try {
      update = await check({ target: `windows-x86_64-${info.channel ?? "nsis"}`, timeout: 30000 });
    } catch {
      throw new Error("update:check_failed");
    }
    if (signal.aborted) return;
    if (!update || compareSemver(update.version, info.version) !== 0) {
      throw new Error("update:version_changed");
    }
    let downloaded = 0;
    let lastPercent: number | undefined;
    if (isMonitoring()) throw new Error(UPDATE_BUSY);
    onProgress({ phase: "downloading" });
    verified = await api.downloadVerifiedUpdate(update.rid, update.version, (length, total) => {
      downloaded += length;
      const percent = total ? Math.min(100, Math.floor(downloaded * 100 / total)) : undefined;
      if (percent === lastPercent || signal.aborted) return;
      lastPercent = percent;
      onProgress({ phase: "downloading", percent });
    });
    if (!(await api.onlineUpdateSupported())) throw new Error("update:manual_only_env");
    if (signal.aborted) return;
    if (isMonitoring()) throw new Error(UPDATE_BUSY);
    onProgress({ phase: "installing" });
    // The native command consumes its own signed payload exactly once.
    await verified.install();
  } finally {
    await verified?.close().catch(() => {});
    await update?.close().catch(() => {});
    busyRef.current = false;
    release();
    onProgress(null);
  }
}

/** User-facing message for an update-flow failure — never leaks internals.
 * `update:*` tokens map through the shared formatter (single token table);
 * anything else (updater-plugin errors, unknowns) collapses to the generic
 * install-failed string. */
export function updateErrorMessage(e: unknown): string {
  const raw = e instanceof Error ? e.message : typeof e === "string" ? e : String(e);
  if (raw.startsWith("update:") || raw === "cleanup:interrupted") return formatError(raw);
  return t().versionInstallFailed;
}

/** Screen-reader text for the update overlay — changes in 10% steps so the
 * aria-live region does not announce every download chunk. */
export function progressAnnouncement(
  progress: UpdateProgress,
  L: { versionCheck: string; versionDownloading: string; versionInstalling: string },
): string {
  if (progress.phase === "downloading") {
    if (progress.percent === undefined) return L.versionDownloading;
    const step = Math.min(100, Math.floor(progress.percent / 10) * 10);
    return `${L.versionDownloading} ${step}%`;
  }
  return progress.phase === "checking" ? L.versionCheck : L.versionInstalling;
}
