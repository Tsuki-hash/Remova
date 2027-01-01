// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { check } from "@tauri-apps/plugin-updater";
import { invoke } from "@tauri-apps/api/core";
import { ShellFooter } from "../components/ShellChrome";
import { ConfirmHost } from "../components/ui/ConfirmHost";
import { usePendingAnalyze } from "../hooks/useAppNavAssist";
import { t } from "../i18n";
import { getToasts, dismissToast } from "../lib/toast";
import { settleConfirm } from "../lib/confirm";
import { trackNativeCall, updateSlotAvailable } from "../lib/nativeActivity";

const event = vi.hoisted(() => ({ listener: undefined as (() => void) | undefined }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (_event: string, listener: () => void) => {
    event.listener = listener;
    return () => { event.listener = undefined; };
  },
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  Channel: class {},
  Resource: class { async close() {} },
}));
vi.mock("@tauri-apps/plugin-updater", () => ({ check: vi.fn() }));

afterEach(() => {
  cleanup();
  settleConfirm(false);
  for (const toast of getToasts()) dismissToast(toast.id);
  vi.resetAllMocks();
});

it.each(["idle", "forwarded", "unsupported", "cancel", "download failed", "during check", "real task"])(
  "a confirmed update and the pending analysis queue stay independent (%s)", async mode => {
    const busy = { current: false };
    const info = { version:"1.6.4", installInApp:true, url:"https://example.test/releases" };
    const setQ = vi.fn();
    function Scene() {
      usePendingAnalyze({ blocked:false, busyRef:busy, apps:[], analyze:async () => true, setQ });
      return <><ConfirmHost /><ShellFooter updateInfo={info} busyRef={busy} /></>;
    }
    let eligibility = 0;
    let allow!: (value:boolean) => void;
    const pending = new Promise<boolean>(resolve => { allow = resolve; });
    let releaseRead!: () => void;
    const slowRead = new Promise<void>(resolve => { releaseRead = resolve; });
    let delayed = false;
    let path: string | null = null;
    const calls: string[] = [];
    vi.mocked(invoke).mockImplementation(async command => {
      calls.push(command);
      if (command === "take_pending_analyze") {
        if (delayed) await slowRead;
        const result = path;
        path = null;
        return result;
      }
      if (command === "online_update_supported") return ++eligibility === 2 ? pending : true;
      if (command === "download_verified_update") {
        if (mode === "download failed") throw new Error("update:download_failed");
        return 11;
      }
      if (command === "install_verified_update") return;
      throw new Error(command);
    });
    vi.mocked(check).mockResolvedValue({rid:7,version:info.version,close:vi.fn(async () => {})} as unknown as Awaited<ReturnType<typeof check>>);
    render(<Scene />);
    await waitFor(() => expect(event.listener).toBeTypeOf("function"));
    await waitFor(() => expect(updateSlotAvailable()).toBe(true));
    const L = t();
    fireEvent.click(screen.getByRole("button", { name: L.versionInstall + " v" + info.version }));
    const confirm = await screen.findByRole("button", { name: L.versionInstallClose });
    calls.length = 0;
    delayed = true;
    if (mode !== "idle" && mode !== "real task" && mode !== "during check") {
      path = "queued.exe";
      event.listener?.();
    }
    const work = mode === "real task" ? trackNativeCall(() => slowRead, "run_full_cleanup") : null;
    try {
      await act(async () => {
        await Promise.resolve();
        fireEvent.click(mode === "cancel" ? screen.getByRole("button", { name:L.cancel }) : confirm);
        // Let the queue's zero-delay wakeup run before the second IPC reply.
        await new Promise(resolve => setTimeout(resolve, 10));
      });
      if (mode !== "cancel" && mode !== "real task") {
        expect(eligibility).toBe(2);
        if (mode === "during check") {
          path = "queued.exe";
          event.listener?.();
          event.listener?.();
        }
        expect.soft(calls).not.toContain("take_pending_analyze");
        expect.soft(updateSlotAvailable()).toBe(false);
        expect.soft(setQ).not.toHaveBeenCalled();
      }
      await act(async () => { allow(mode !== "unsupported"); });
      const transfers = calls.filter(c => c.endsWith("_verified_update"));
      expect.soft(transfers).toEqual(
        mode === "idle" || mode === "forwarded" || mode === "during check" ? ["download_verified_update", "install_verified_update"] :
        mode === "download failed" ? ["download_verified_update"] : []);
      expect.soft(getToasts().some(item => item.message === L.taskBusy)).toBe(mode === "real task");
    } finally {
      await act(async () => { allow(false); releaseRead(); await work; });
    }
    if (mode !== "idle" && mode !== "real task") {
      await waitFor(() => expect(setQ).toHaveBeenCalledExactlyOnceWith("queued.exe"));
    }
    expect(busy.current).toBe(false);
    expect(updateSlotAvailable()).toBe(true);
  });
