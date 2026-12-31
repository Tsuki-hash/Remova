import { readPreference, rememberPreference } from "../lib/optionalPreferences";
import { useEffect, useRef, useState } from "react";
import { api } from "../lib/api";
import { formatError, manualUpdateMessage } from "../lib/format";
import { diagnostic, type Diagnostic } from "./useDiagnostic";
import { requestConfirm } from "../lib/confirm";
import { toast } from "../lib/toast";
import { t } from "../i18n";
import { compareSemver } from "../semver";
import { checkLatestRelease, type UpdateInfo } from "../lib/updateCheck";
import { consumeQuitIntent, markQuitIntent, loadCloseMode, resolveCloseAction } from "../lib/closeMode";
import { hasPendingNativeWrites, nativeWriteGeneration, withNativeExit } from "../lib/nativeActivity";
import type { InstalledAppsSnapshot } from "../types";
import { useRequestSeq } from "./useRequestSeq";

declare const __APP_VERSION__: string;

/** Launch bootstrap: list apps, admin/AI/ignore/disk, update check, close-guard. */
export function useAppBoot({
  startInventoryRequest,
  setInventory,
  setLoading,
  setError,
  setAdmin,
  setAiEnabled,
  setIgnoreLists,
  onIgnoreFailure,
  onInventoryFailure,
  home,
  setDisk,
  onDiskUsage,
  setUpdateInfo,
  busyRef,
}: {
  startInventoryRequest: () => () => boolean;
  setInventory: (inventory: InstalledAppsSnapshot) => void;
  setLoading: (v: boolean) => void;
  setError: (text: string, message: Diagnostic) => void;
  setAdmin: (v: boolean) => void;
  setAiEnabled: (v: boolean, config: import("../types").AiConfigView) => void;
  setIgnoreLists: (lists: import("../lib/api").IgnoreLists) => void;
  onIgnoreFailure?: () => void;
  onInventoryFailure?:()=>void;
  home?:boolean;
  setDisk: (v: string) => void;
  onDiskUsage?: (usage: import("../lib/api").DiskUsage | null) => void;
  setUpdateInfo: (v: UpdateInfo | null) => void;
  busyRef: { current: boolean };
}) {
  const updateRequests = useRequestSeq();
  useEffect(() => {
    let generation=0;
    const refresh=async () => {
      const token=++generation;
      try {
        const d=await api.diskUsage();
        if (generation!==token) return;
        const drive=(d.drive || readPreference("remova_disk_drive") || "C:").slice(0,2).toUpperCase();
        rememberPreference("remova_disk_drive",drive);
        onDiskUsage?.({ ...d, drive });
        setDisk(`${drive} ${d.free_gb.toFixed(1)} / ${d.total_gb.toFixed(0)} GB`);
      } catch { if (generation===token) { onDiskUsage?.(null); setDisk(""); } }
    };
    const onChange=()=>void refresh();
    onChange();
    window.addEventListener("remova:disk-changed",onChange);
    return () => { ++generation; window.removeEventListener("remova:disk-changed",onChange); };
  },[home,setDisk,onDiskUsage]);
  useEffect(() => {
    let cancelled = false;
    const isCurrentInventory = startInventoryRequest();
    void (async () => {
      try {
        const inventory = await api.listApps();
        if (!cancelled && isCurrentInventory()) setInventory(inventory);
      } catch (e) {
        if (!cancelled && isCurrentInventory()) {
          onInventoryFailure?.();
          const message = diagnostic(e);
          setError(message(), message);
        }
      } finally {
        if (!cancelled && isCurrentInventory()) setLoading(false);
      }
    })();
    void api
      .isElevated()
      .then((v) => {
        if (!cancelled) setAdmin(v);
      })
      .catch((e) => console.warn("[boot] isElevated", e));
    void api
      .getAiConfig()
      .then((c) => {
        if (!cancelled) setAiEnabled(c.ready ?? c.enabled, c);
      })
      .catch((e) => console.warn("[boot] getAiConfig", e));
    void api
      .loadIgnore()
      .then(ig => { if (!cancelled) setIgnoreLists(ig); })
      .catch(() => { if (!cancelled) onIgnoreFailure?.(); });
 // Silent update check on launch (never navigates)
    const updateRequest = updateRequests.next();
    void checkLatestRelease()
      .then((res) => {
        if (!updateRequests.isCurrent(updateRequest) || !res.ok) return;
        const update = newerRelease(res.info);
        setUpdateInfo(update);
        if (update) announceUpdate(update, t().versionNew, "info");
      })
      .catch(() => {});
 // Context menu --analyze handoff runs after apps load (see nav-assist hooks)
 // Custom chrome: close → tray (default) or quit; busy still asks first.
    let unlistenClose: (() => void) | null = null;
    let unlistenQuit: (() => void) | null = null;
    let unlistenElevate: (() => void) | null = null;
    let closePending = false;
    let chromeDisposed = false;
    const busy = () => busyRef.current || hasPendingNativeWrites();
    const approveBusyClose = () => requestConfirm({
      title: t().closeConfirmBusy,
      confirmLabel: t().confirmOk,
      cancelLabel: t().cancel,
      danger: true,
    });
    void (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        const win = getCurrentWindow();
        const unlisten = await win.onCloseRequested(async (event) => {
 // Tauri requires preventDefault SYNCHRONOUSLY or the window may
 // close before async policy/dialog runs (X appeared dead after choice).
          event.preventDefault();
          if (closePending) return;
          closePending = true;
          try {
            let approved = busy() ? nativeWriteGeneration() : undefined;
            if (approved !== undefined && !(await approveBusyClose())) {
              consumeQuitIntent();
              return;
            }
            if (chromeDisposed) return;
            const action = consumeQuitIntent() || loadCloseMode() === "quit"
              ? "quit" : await resolveCloseAction();
            if (action === "cancel" || chromeDisposed) return;
            // Work can start while the user is deciding how to close.
            while (busy() && approved !== nativeWriteGeneration()) {
              approved = nativeWriteGeneration();
              if (!(await approveBusyClose()) || chromeDisposed) return;
            }
            try {
              if (action === "quit") await withNativeExit(() => win.destroy());
              else await win.hide();
            } catch { /* The window may already have closed. */ }
          } finally { closePending = false; }
        });
 // the effect may already be gone when the dynamic import resolved.
        if (chromeDisposed) { unlisten(); return; }
        unlistenClose = unlisten;
        const quitUnlisten = await win.listen("remova:request-quit", () => {
          markQuitIntent();
          void win.close().catch(() => { consumeQuitIntent(); });
        });
        if (chromeDisposed) quitUnlisten();
        else unlistenQuit = quitUnlisten;
        const elevateUnlisten = await win.listen("remova:request-elevate", () => { void (async () => {
          if (closePending) return;
          closePending = true;
          try {
            await win.show();
            await win.unminimize();
            await win.setFocus();
            if (chromeDisposed) return;
            let approved: number | undefined;
            while (busy() && approved !== nativeWriteGeneration()) {
              approved = nativeWriteGeneration();
              if (!(await approveBusyClose()) || chromeDisposed) return;
            }
            // UAC cancellation/failure leaves the original window alive.
            const elevation = api.elevateRestart(true);
            await withNativeExit(async () => {
              await elevation;
              if (!chromeDisposed) await win.destroy();
            });
          } catch (e) {
            toast.error(formatError(e, "elevate"));
          } finally { closePending = false; }
        })(); });
        if (chromeDisposed) elevateUnlisten();
        else unlistenElevate = elevateUnlisten;
      } catch {
 // not in tauri
      }
    })();
    return () => {
      cancelled = true;
      updateRequests.invalidate();
      chromeDisposed = true;
      unlistenClose?.();
      unlistenQuit?.();
      unlistenElevate?.();
    };
 // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return () => {
    const request = updateRequests.next();
    return checkUpdateNow(setUpdateInfo, t, () => updateRequests.isCurrent(request));
  };
}

function newerRelease(info: UpdateInfo | null): UpdateInfo | null {
  return info && compareSemver(info.version, __APP_VERSION__) > 0 ? info : null;
}

function announceUpdate(info: UpdateInfo, label: string, level: "info" | "success") {
  const title = `${label}: v${info.version}`;
  if (info.installInApp) toast[level](title);
  else toast[level](title, { detail: manualUpdateMessage(info.manualReason) });
}

/** Keep the catalog and footer on the same check or install attempt. */
export function useUpdateActions(requestUpdate: () => Promise<void>) {
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const updateOperationRef = useRef<"check" | AbortController | null>(null);
  const checkUpdate = () => {
    if (updateOperationRef.current === "check") return;
    if (updateOperationRef.current) {
      toast.info(t().taskBusy);
      return;
    }
    updateOperationRef.current = "check";
    setCheckingUpdate(true);
    void requestUpdate().finally(() => {
      updateOperationRef.current = null;
      setCheckingUpdate(false);
    });
  };
  return { checkingUpdate, checkUpdate, updateOperationRef };
}

/** Manual update check from toolbox. */
export async function checkUpdateNow(
  setUpdateInfo: (v: UpdateInfo | null) => void,
  labels: () => {
    versionCheckFailed: string;
    versionNoRelease: string;
    versionNew: string;
    versionUpToDate: (v: string) => string;
    versionDownloadOpenFailed: string;
  },
  isCurrent = () => true,
) {
  // Check failures no longer auto-open the browser (usually offline anyway) —
  // the localized reason is the signal; the download CTA is the manual path.
  try {
    const res = await checkLatestRelease();
    if (!isCurrent()) return;
    if (!res.ok) {
      toast.error(formatError(res.reason));
      return;
    }
    const info = res.info;
    const update = newerRelease(info);
    const L = labels();
    setUpdateInfo(update);
    if (!info) {
      // A repository without a published release is a normal state, not a
      // failure — the backend maps the API 404 to this branch.
      toast.info(L.versionNoRelease);
      return;
    }
    if (update) {
      announceUpdate(update, L.versionNew, "success");
    } else {
      toast.success(L.versionUpToDate(__APP_VERSION__));
    }
  } catch (e) {
    if (isCurrent()) toast.error(formatError(e));
  }
}
