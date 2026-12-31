/** GitHub latest-release check via Rust command (WebView fetch is unreliable). */
import { api } from "./api";

export type ManualReason = "type" | "environment" | "rate_limited" | "assets" | "elevated" | "registration";
export type UpdateChannel = "nsis" | "msi" | "portable";
export type UpdateInfo = {
  channel?: UpdateChannel;
  version: string;
  url: string;
  downloadUrl?: string;
  installInApp?: boolean;
  manualReason?: ManualReason;
};

export type UpdateCheckResult =
  | { ok: true; info: UpdateInfo | null }
  | { ok: false; reason: string };

export const RELEASES_URL = "https://github.com/Tsuki-hash/Remova/releases";

/** Fetch latest release; always report *why* a check failed (never a silent null). */
let checking: Promise<UpdateCheckResult> | undefined;

export function checkLatestRelease(): Promise<UpdateCheckResult> {
  // Startup and manual requests share only the active read. Each caller
  // retains its own presentation generation, and a later retry reads afresh.
  checking ??= discoverLatestRelease().finally(() => { checking = undefined; });
  return checking;
}

async function discoverLatestRelease(): Promise<UpdateCheckResult> {
  try {
    const raw = await api.checkGithubLatest();
    if (!raw?.version) {
      return { ok: true, info: null };
    }
    const installInApp = !raw.manual_reason && raw.update_assets_available === true
      && await api.onlineUpdateSupported().catch(() => false);
    return {
      ok: true,
      info: {
        version: raw.version,
        channel: raw.channel ?? undefined,
        url: raw.url || RELEASES_URL,
        downloadUrl: raw.download_url || undefined,
        installInApp,
        manualReason: installInApp ? undefined : raw.manual_reason ??
          (raw.update_assets_available ? "environment" : "assets"),
      },
    };
  } catch (e) {
    const reason = typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
    return { ok: false, reason: reason || "unknown error" };
  }
}

/** Open the installer download when available; on failure fall back to the
 * release page (never re-open the same dead download URL). */
export async function openUpdateDownload(info: UpdateInfo, isCurrent = () => true): Promise<void> {
  if (!isCurrent()) return;
  if (info.downloadUrl) {
    try {
      await api.openPath(info.downloadUrl);
      return;
    } catch {
      // fall through to the release page
    }
  }
  if (isCurrent()) await api.openPath(info.url || RELEASES_URL);
}
