// @vitest-environment jsdom
// boot orchestration — app list load, boot race guard, manual
// update-check flows (useAppBoot was previously 0% covered).
import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderHook, act } from "@testing-library/react";
import type { InstalledApp, InstalledAppsSnapshot } from "../types";

const listApps = vi.fn();
const openPath = vi.fn();
const checkLatestRelease = vi.fn();
const openUpdateDownload = vi.fn();

vi.mock("../lib/api", () => ({
  api: {
    listApps: (...a: unknown[]) => listApps(...a),
    isElevated: vi.fn().mockResolvedValue(true),
    getAiConfig: vi.fn().mockResolvedValue({ enabled: false }),
    loadIgnore: vi.fn().mockResolvedValue({ publishers: [], names: [] }),
    diskUsage: vi.fn().mockResolvedValue({ free_gb: 10, total_gb: 100, drive: "C:" }),
    openPath: (...a: unknown[]) => openPath(...a),
    elevateRestart: vi.fn(),
  },
}));
vi.mock("../lib/updateCheck", () => ({
  RELEASES_URL: "https://example.com/releases",
  checkLatestRelease: (...a: unknown[]) => checkLatestRelease(...a),
  openUpdateDownload: (...a: unknown[]) => openUpdateDownload(...a),
}));
vi.mock("../lib/closeMode", async () => ({
  ...await vi.importActual<typeof import("../lib/closeMode")>("../lib/closeMode"),
  loadCloseMode: vi.fn().mockReturnValue(null),
  resolveCloseAction: vi.fn().mockResolvedValue("tray"),
}));
vi.mock("../lib/confirm", () => ({ requestConfirm: vi.fn() }));
vi.mock("../lib/toast", () => ({
  toast: { info: vi.fn(), error: vi.fn(), success: vi.fn() },
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: vi.fn().mockRejectedValue(new Error("not in tauri")),
}));

import { useAppBoot, checkUpdateNow } from "../hooks/useAppBoot";
import { toast } from "../lib/toast";
import { formatError } from "../lib/format";
import { trackNativeCall } from "../lib/nativeActivity";
import { requestConfirm } from "../lib/confirm";
import { resolveCloseAction } from "../lib/closeMode";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api } from "../lib/api";

function app(): InstalledApp {
  return {
    name: "DemoApp",
    version: "1",
    publisher: "P",
    install_location: "C:\\Program Files\\DemoApp",
    uninstall_string: "",
    quiet_uninstall_string: "",
    source: "HKLM64",
    registry_key: "k",
    estimated_size_kb: 0,
    install_date: "",
    display_icon: "",
  };
}

function inventory(...apps: InstalledApp[]): InstalledAppsSnapshot {
  return { apps, completeness: { status: "complete", roots_scanned: 4, failed_roots: [] } };
}

function bootSpies() {
  return {
    startInventoryRequest: () => () => true,
    setInventory: vi.fn(),
    setLoading: vi.fn(),
    setError: vi.fn(),
    setAdmin: vi.fn(),
    setAiEnabled: vi.fn(),
    setIgnoreLists: vi.fn(),
    setDisk: vi.fn(),
    setUpdateInfo: vi.fn(),
  };
}

function mountBoot(spies: ReturnType<typeof bootSpies>) {
  return renderHook(() =>
    useAppBoot({
      ...(spies as unknown as Parameters<typeof useAppBoot>[0]),
      busyRef: { current: false },
    }),
  );
}

it.each(["restore_session_by_name", "run_full_cleanup"])("guards window and tray exits during %s", async command => {
  vi.clearAllMocks();
  listApps.mockResolvedValue(inventory());
  checkLatestRelease.mockResolvedValue({ ok: false });
  let handleClose!: (event: { preventDefault: () => void }) => Promise<void>;
  let quit!: () => void;
  const closeOff = vi.fn(), quitOff = vi.fn(), preventDefault = vi.fn();
  const win = {
    onCloseRequested: vi.fn(async (handler: typeof handleClose) => { handleClose = handler; return closeOff; }),
    listen: vi.fn(async (name: string, handler: () => void) => {
      if (name === "remova:request-quit") { quit = handler; return quitOff; }
      return vi.fn();
    }),
    destroy: vi.fn(async () => {}), hide: vi.fn(async () => {}),
    close: vi.fn(async () => { await handleClose({ preventDefault }); }),
  };
  vi.mocked(getCurrentWindow).mockReturnValue(win as unknown as ReturnType<typeof getCurrentWindow>);
  const view = mountBoot(bootSpies());
  let finish!: () => void;
  const task = trackNativeCall(() => new Promise<void>(resolve => { finish = resolve; }), command);
  try {
    await vi.waitFor(() => expect(win.listen).toHaveBeenCalledTimes(2));
    let answer!: (ok: boolean) => void;
    vi.mocked(requestConfirm).mockImplementationOnce(() => new Promise(resolve => { answer = resolve; }));
    const closing = handleClose({ preventDefault });
    await handleClose({ preventDefault });
    expect(requestConfirm).toHaveBeenCalledOnce();
    await act(async () => { answer(false); await closing; });
    expect(preventDefault).toHaveBeenCalled();
    expect(win.destroy).not.toHaveBeenCalled();
    expect(win.hide).not.toHaveBeenCalled();
    vi.mocked(requestConfirm).mockResolvedValueOnce(false);
    await act(async () => { quit(); });
    expect(win.close).toHaveBeenCalledOnce();
    expect(win.destroy).not.toHaveBeenCalled();
    await act(async () => { finish(); await task; });
    await act(async () => { await handleClose({ preventDefault }); });
    expect(win.hide).toHaveBeenCalledOnce();
    expect(win.destroy).not.toHaveBeenCalled();
    const before = vi.mocked(requestConfirm).mock.calls.length;
    await act(async () => { quit(); });
    expect(win.destroy).toHaveBeenCalledOnce();
    expect(requestConfirm).toHaveBeenCalledTimes(before);
    const again = trackNativeCall(() => new Promise<void>(resolve => { finish = resolve; }), command);
    vi.mocked(requestConfirm).mockResolvedValueOnce(true);
    await act(async () => { quit(); });
    expect(win.destroy).toHaveBeenCalledTimes(2);
    finish(); await again;
  } finally {
    finish(); await task;
    view.unmount();
    expect(closeOff).toHaveBeenCalledOnce();
    expect(quitOff).toHaveBeenCalledOnce();
    vi.mocked(getCurrentWindow).mockImplementation(() => { throw new Error("not in tauri"); });
  }
});

it.each(["run_full_cleanup","restore_session_by_name"])("rechecks %s started while choosing to quit",async command=>{
  vi.clearAllMocks();
  listApps.mockResolvedValue(inventory());
  checkLatestRelease.mockResolvedValue({ok:false});
  let close!:(e:{preventDefault:()=>void})=>Promise<void>;
  const win={
    onCloseRequested:vi.fn(async(handler:typeof close)=>{close=handler;return vi.fn();}),
    listen:vi.fn(async()=>vi.fn()),destroy:vi.fn(),hide:vi.fn(),
  };
  vi.mocked(getCurrentWindow).mockReturnValue(win as unknown as ReturnType<typeof getCurrentWindow>);
  const view=mountBoot(bootSpies());
  let finish!:()=>void;
  let choose!:(choice:"quit")=>void;
  await vi.waitFor(()=>expect(win.listen).toHaveBeenCalledTimes(2));
  vi.mocked(resolveCloseAction).mockReturnValueOnce(new Promise(resolve=>{choose=resolve;}));
  vi.mocked(requestConfirm).mockResolvedValueOnce(false);
  const pending=close({preventDefault:vi.fn()});
  const task=trackNativeCall(()=>new Promise<void>(resolve=>{finish=resolve;}),command);
  try{
    await act(async()=>{choose("quit");await pending;});
    expect(requestConfirm).toHaveBeenCalledOnce();
    expect(win.destroy).not.toHaveBeenCalled();
    expect(win.hide).not.toHaveBeenCalled();
  }finally{
    finish();await task;view.unmount();
    vi.mocked(getCurrentWindow).mockImplementation(()=>{throw new Error("not in tauri");});
  }
});

it("does not reuse approval when the native write changes before quit", async () => {
  vi.clearAllMocks();
  listApps.mockResolvedValue(inventory());
  checkLatestRelease.mockResolvedValue({ok:false});
  let close!: (event: { preventDefault: () => void }) => Promise<void>;
  const win = {
    onCloseRequested: vi.fn(async (handler: typeof close) => { close = handler; return vi.fn(); }),
    listen: vi.fn(async () => vi.fn()), destroy: vi.fn(), hide: vi.fn(),
  };
  vi.mocked(getCurrentWindow).mockReturnValue(win as unknown as ReturnType<typeof getCurrentWindow>);
  const view = mountBoot(bootSpies());
  await vi.waitFor(() => expect(win.listen).toHaveBeenCalledTimes(2));
  let choose!: (choice: "quit") => void;
  vi.mocked(resolveCloseAction).mockReturnValueOnce(new Promise(resolve => { choose = resolve; }));
  vi.mocked(requestConfirm).mockResolvedValueOnce(true).mockResolvedValueOnce(false);
  let finish!: () => void;
  const first = trackNativeCall(() => new Promise<void>(resolve => { finish = resolve; }), "run_full_cleanup");
  const pending = close({ preventDefault: vi.fn() });
  finish();
  await first;
  const second = trackNativeCall(() => new Promise<void>(resolve => { finish = resolve; }), "restore_session_by_name");
  try {
    await act(async () => { choose("quit"); await pending; });
    expect(win.destroy).not.toHaveBeenCalled();
    expect(requestConfirm).toHaveBeenCalledTimes(2);
  } finally {
    finish();
    await second;
    view.unmount();
    vi.mocked(getCurrentWindow).mockImplementation(() => { throw new Error("not in tauri"); });
  }
});

it.each(["accept", "cancel", "uac-failure"])("confirms busy elevation before spawning: %s", async outcome => {
  vi.clearAllMocks();
  listApps.mockResolvedValue(inventory());
  checkLatestRelease.mockResolvedValue({ ok: false });
  let elevate!: () => void;
  let answer!: (ok: boolean) => void;
  const win = {
    onCloseRequested: vi.fn(async () => vi.fn()),
    listen: vi.fn(async (name: string, handler: () => void) => {
      if (name === "remova:request-elevate") elevate = handler;
      return vi.fn();
    }),
    show: vi.fn(async () => {}), unminimize: vi.fn(async () => {}), setFocus: vi.fn(async () => {}),
    destroy: vi.fn(async () => {}),
  };
  vi.mocked(getCurrentWindow).mockReturnValue(win as unknown as ReturnType<typeof getCurrentWindow>);
  vi.mocked(requestConfirm).mockImplementationOnce(() => new Promise(resolve => { answer = resolve; }));
  vi.mocked(api.elevateRestart).mockImplementation(async () => {
    if (outcome === "uac-failure") throw new Error("elevate:cancelled:1223");
  });
  const spies = bootSpies();
  const view = renderHook(() => useAppBoot({ ...spies, busyRef: { current: true } }));
  try {
    await vi.waitFor(() => expect(elevate).toBeTypeOf("function"));
    vi.useFakeTimers();
    await act(async () => { elevate(); });
    await act(async () => { await vi.advanceTimersByTimeAsync(16_000); });
    expect(api.elevateRestart).not.toHaveBeenCalled();
    expect(win.destroy).not.toHaveBeenCalled();
    await act(async () => { answer(outcome !== "cancel"); });
    if (outcome === "cancel") {
      expect(api.elevateRestart).not.toHaveBeenCalled();
      expect(win.destroy).not.toHaveBeenCalled();
    } else {
      expect(api.elevateRestart).toHaveBeenCalledWith(true);
      if (outcome === "accept") {
        // The old window may only destroy itself after the elevated copy has
        // been spawned — destroy-before-spawn would strand the handoff.
        expect(vi.mocked(api.elevateRestart).mock.invocationCallOrder[0]!).toBeLessThan(
          win.destroy.mock.invocationCallOrder[0]!,
        );
      }
      expect(win.destroy).toHaveBeenCalledTimes(outcome === "accept" ? 1 : 0);
      if (outcome === "uac-failure") expect(toast.error).toHaveBeenCalledOnce();
    }
  } finally {
    vi.useRealTimers();
    view.unmount();
    vi.mocked(getCurrentWindow).mockImplementation(() => { throw new Error("not in tauri"); });
  }
});

it("skips the busy confirm and spawns directly when nothing is in flight", async () => {
  vi.clearAllMocks();
  listApps.mockResolvedValue(inventory());
  checkLatestRelease.mockResolvedValue({ ok: false });
  let elevate!: () => void;
  const win = {
    onCloseRequested: vi.fn(async () => vi.fn()),
    listen: vi.fn(async (name: string, handler: () => void) => {
      if (name === "remova:request-elevate") elevate = handler;
      return vi.fn();
    }),
    show: vi.fn(async () => {}), unminimize: vi.fn(async () => {}), setFocus: vi.fn(async () => {}),
    destroy: vi.fn(async () => {}),
  };
  vi.mocked(getCurrentWindow).mockReturnValue(win as unknown as ReturnType<typeof getCurrentWindow>);
  // Own implementation: earlier tests leave a throwing elevateRestart behind.
  vi.mocked(api.elevateRestart).mockImplementation(async () => {});
  const spies = bootSpies();
  const view = renderHook(() => useAppBoot({ ...spies, busyRef: { current: false } }));
  try {
    await vi.waitFor(() => expect(elevate).toBeTypeOf("function"));
    await act(async () => { elevate(); });
    expect(requestConfirm).not.toHaveBeenCalled();
    expect(api.elevateRestart).toHaveBeenCalledWith(true);
    await vi.waitFor(() => expect(win.destroy).toHaveBeenCalledOnce());
  } finally {
    view.unmount();
    vi.mocked(getCurrentWindow).mockImplementation(() => { throw new Error("not in tauri"); });
  }
});

describe("useAppBoot", () => {
  it("discards delayed disk responses on drive changes and clears failed samples",async()=>{
    const spies=bootSpies();
    let finish!:()=>void;
    vi.mocked(api.diskUsage).mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve({drive:"C:",free_gb:1,total_gb:10});}))
      .mockResolvedValueOnce({drive:"D:",free_gb:18,total_gb:200}).mockRejectedValueOnce("offline");
    const view=mountBoot(spies);
    await act(async()=>{window.dispatchEvent(new Event("remova:disk-changed"));});
    await act(async()=>finish());
    expect(spies.setDisk).toHaveBeenLastCalledWith("D: 18.0 / 200 GB");
    await act(async()=>{window.dispatchEvent(new Event("remova:disk-changed"));});
    expect(spies.setDisk).toHaveBeenLastCalledWith("");
    view.unmount();
  });
  beforeEach(() => {
    vi.clearAllMocks();
 // Boot's silent update check must no-op unless a test overrides it.
    checkLatestRelease.mockResolvedValue({ ok: false });
    localStorage.clear();
  });

  it("loads the app list on mount and clears loading", async () => {
    const snapshot = inventory(app());
    listApps.mockResolvedValue(snapshot);
    const spies = bootSpies();
    mountBoot(spies);
    await vi.waitFor(() => expect(spies.setInventory).toHaveBeenCalledWith(snapshot));
    expect(spies.setLoading).toHaveBeenCalledWith(false);
    expect(spies.setAdmin).toHaveBeenCalledWith(true);
    expect(spies.setIgnoreLists).toHaveBeenCalledWith({publishers:[],names:[]});
    expect(spies.setDisk).toHaveBeenCalledWith("C: 10.0 / 100 GB");
  });

  it("maps a list failure to a formatted error and still clears loading", async () => {
    listApps.mockRejectedValue("boot:broken");
    const spies = bootSpies();
    mountBoot(spies);
    await vi.waitFor(() => expect(spies.setError).toHaveBeenCalled());
    expect(String(spies.setError.mock.calls[0]![0])).toContain("boot:broken");
    expect(spies.setInventory).not.toHaveBeenCalled();
    expect(spies.setLoading).toHaveBeenCalledWith(false);
  });

  it("ignores the list result when unmounted first (boot race)", async () => {
    let resolveList!: (v: InstalledAppsSnapshot) => void;
    listApps.mockReturnValue(new Promise((r) => (resolveList = r)));
    const spies = bootSpies();
    const { unmount } = mountBoot(spies);
    unmount();
    await act(async () => {
      resolveList(inventory(app()));
      await Promise.resolve();
    });
    expect(spies.setInventory).not.toHaveBeenCalled();
    expect(spies.setLoading).not.toHaveBeenCalled();
    expect(spies.setError).not.toHaveBeenCalled();
  });

  it("late side-channel boot responses after unmount do not touch state", async () => {
    const { api } = await import("../lib/api");
    let resolveElevated!: (v: boolean) => void;
    vi.mocked(api.isElevated).mockReturnValue(
      new Promise<boolean>((r) => (resolveElevated = r)),
    );
    const spies = bootSpies();
    const { unmount } = mountBoot(spies);
    await vi.waitFor(() => expect(spies.setInventory).toHaveBeenCalled());
    unmount();
    await act(async () => {
      resolveElevated(true);
      await Promise.resolve();
    });
    expect(spies.setAdmin).not.toHaveBeenCalled();
  });
});

describe("checkUpdateNow flows", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("keeps manual checks in Remova and explains the explicit download option", async () => {
    checkLatestRelease.mockResolvedValue({
      ok: true,
      info: { version: "99.0.0", downloadUrl: "https://example.com/dl" },
    });
    const setUpdateInfo = vi.fn();
    const L = {
      versionCheckFailed: "检查失败",
      versionNoRelease: "还没有已发布版本",
      versionNew: "发现新版本",
      versionUpToDate: () => "已是最新",
      versionDownloadOpenFailed: "无法打开浏览器",
    };
    await act(async () => {
      await checkUpdateNow(setUpdateInfo, () => L);
    });
    expect(setUpdateInfo).toHaveBeenCalledWith(
      expect.objectContaining({ version: "99.0.0" }),
    );
    expect(toast.success).toHaveBeenCalled();
    expect(openUpdateDownload).not.toHaveBeenCalled();
    expect(openPath).not.toHaveBeenCalled();
    expect(toast.success).toHaveBeenCalledWith("发现新版本: v99.0.0", expect.objectContaining({detail: expect.any(String)}));
  });

  it("keeps in-app installs inside the app instead of opening a browser", async () => {
    checkLatestRelease.mockResolvedValue({
      ok: true,
      info: { version: "99.0.0", downloadUrl: "https://example.com/dl", installInApp: true },
    });
    const setUpdateInfo = vi.fn();
    const L = {
      versionCheckFailed: "检查失败",
      versionNoRelease: "还没有已发布版本",
      versionNew: "发现新版本",
      versionUpToDate: () => "已是最新",
      versionDownloadOpenFailed: "无法打开浏览器",
    };
    await act(async () => {
      await checkUpdateNow(setUpdateInfo, () => L);
    });
    expect(setUpdateInfo).toHaveBeenCalled();
    expect(openUpdateDownload).not.toHaveBeenCalled();
  });

  it("keeps quiet when up to date", async () => {
    checkLatestRelease.mockResolvedValue({
      ok: true,
      info: { version: "0.0.1" },
    });
    const setUpdateInfo = vi.fn();
    const L = {
      versionCheckFailed: "检查失败",
      versionNoRelease: "还没有已发布版本",
      versionNew: "发现新版本",
      versionUpToDate: () => "已是最新",
      versionDownloadOpenFailed: "无法打开浏览器",
    };
    await act(async () => {
      await checkUpdateNow(setUpdateInfo, () => L);
    });
    expect(setUpdateInfo).toHaveBeenCalledWith(null);
    expect(toast.success).toHaveBeenCalledWith("已是最新");
    expect(openPath).not.toHaveBeenCalled();
  });

  it("reports an unpublished repository as info instead of failure", async () => {
    checkLatestRelease.mockResolvedValue({ ok: true, info: null });
    const setUpdateInfo = vi.fn();
    const L = {
      versionCheckFailed: "检查失败",
      versionNoRelease: "还没有已发布版本",
      versionNew: "发现新版本",
      versionUpToDate: () => "已是最新",
      versionDownloadOpenFailed: "无法打开浏览器",
    };
    await act(async () => {
      await checkUpdateNow(setUpdateInfo, () => L);
    });
    expect(toast.info).toHaveBeenCalledWith("还没有已发布版本");
    expect(toast.error).not.toHaveBeenCalled();
    expect(setUpdateInfo).toHaveBeenCalledWith(null);
    expect(openPath).not.toHaveBeenCalled();
  });

  it("falls back to the Releases page when the check fails", async () => {
    checkLatestRelease.mockResolvedValue({ ok: false, reason: "offline" });
    const setUpdateInfo = vi.fn();
    const L = {
      versionCheckFailed: "检查失败",
      versionNoRelease: "还没有已发布版本",
      versionNew: "发现新版本",
      versionUpToDate: () => "已是最新",
      versionDownloadOpenFailed: "无法打开浏览器",
    };
    await act(async () => {
      await checkUpdateNow(setUpdateInfo, () => L);
    });
    // The reason goes through the shared error formatter — known update:*
    // tokens become localized text instead of leaking internals. A failed
    // check no longer auto-opens the browser.
    expect(toast.error).toHaveBeenCalledWith(formatError("offline"));
    expect(setUpdateInfo).not.toHaveBeenCalled();
    expect(openPath).not.toHaveBeenCalled();
  });

  it.each(["en","zh"] as const)("uses the language at manual update completion (%s)",async lang=>{
    const {t,setLang}=await import("../i18n");
    setLang(lang==="en"?"zh":"en");
    let finish!:()=>void;
    checkLatestRelease.mockResolvedValueOnce({ok:true,info:null}).mockImplementationOnce(()=>new Promise(resolve=>{
      finish=()=>resolve({ok:true,info:null});
    }));
    const spies=bootSpies();
    const {result,unmount}=mountBoot(spies);
    try {
      let job!:Promise<void>;
      await act(async()=>{job=result.current();});
      setLang(lang);
      await act(async()=>{finish();await job;});
      expect(toast.info).toHaveBeenLastCalledWith(t().versionNoRelease);
      expect(openUpdateDownload).not.toHaveBeenCalled();
    } finally {unmount();setLang("zh");}
  });

  it("ignores a late startup check after a manual check confirms no release", async () => {
    let finishStartup!: (result: { ok: true; info: { version: string } }) => void;
    checkLatestRelease.mockImplementationOnce(() => new Promise(resolve => { finishStartup = resolve; }))
      .mockResolvedValueOnce({ ok: true, info: null });
    const spies = bootSpies();
    const { result, unmount } = mountBoot(spies);
    await act(async () => { await result.current(); });
    await act(async () => { finishStartup({ ok: true, info: { version: "99.0.0" } }); });
    expect(spies.setUpdateInfo.mock.calls).toEqual([[null]]);
    expect(openUpdateDownload).not.toHaveBeenCalled();
    unmount();
  });

  it("localizes known update tokens instead of leaking the raw reason", async () => {
    checkLatestRelease.mockResolvedValue({ ok: false, reason: "update:http_failed" });
    const setUpdateInfo = vi.fn();
    const L = {
      versionCheckFailed: "检查失败",
      versionNoRelease: "还没有已发布版本",
      versionNew: "发现新版本",
      versionUpToDate: () => "已是最新",
      versionDownloadOpenFailed: "无法打开浏览器",
    };
    await act(async () => {
      await checkUpdateNow(setUpdateInfo, () => L);
    });
    const shown = String(vi.mocked(toast.error).mock.calls[0]?.[0]);
    expect(shown).not.toContain("update:http_failed");
    expect(openPath).not.toHaveBeenCalled();
  });
});

it.each(["read", "write", "native", "normal"])("separates disk sampling from preference failure: %s", async mode => {
  vi.clearAllMocks();
  listApps.mockResolvedValue(inventory());
  checkLatestRelease.mockResolvedValue({ ok: false });
  const disk = vi.mocked(api.diskUsage);
  const unavailable = () => { throw new DOMException("Unavailable", "SecurityError"); };
  if (mode === "read") vi.spyOn(Storage.prototype, "getItem").mockImplementation(unavailable);
  if (mode === "write") vi.spyOn(Storage.prototype, "setItem").mockImplementation(unavailable);
  if (mode === "native") disk.mockRejectedValueOnce(new Error("No disk"));
  else disk.mockResolvedValueOnce({ drive: mode === "read" ? "" : "D:", free_gb: 18, total_gb: 200 });
  const spies = bootSpies();
  const view = mountBoot(spies);
  try {
    await vi.waitFor(() => expect(spies.setDisk).toHaveBeenCalled());
    expect(spies.setDisk).toHaveBeenLastCalledWith(mode === "native" ? "" :
      (mode === "read" ? "C:" : "D:") + " 18.0 / 200 GB");
    expect(disk).toHaveBeenCalledOnce();
  } finally {
    view.unmount();
    vi.restoreAllMocks();
  }
});
