import { beforeEach, describe, expect, it, vi } from "vitest";
import { installUpdate, updateErrorMessage } from "../lib/installUpdate";
import { acquireUpdateSlot, trackNativeCall } from "../lib/nativeActivity";
import { check } from "@tauri-apps/plugin-updater";
import { api } from "../lib/api";
import { requestConfirm } from "../lib/confirm";

vi.mock("@tauri-apps/plugin-updater", () => ({ check: vi.fn() }));
vi.mock("../lib/api", () => ({ api: { onlineUpdateSupported: vi.fn(), downloadVerifiedUpdate: vi.fn() } }));
vi.mock("../lib/confirm", async load => ({
  ...await load<typeof import("../lib/confirm")>(), requestConfirm: vi.fn(),
}));

const info = { version: "1.3.1", url: "https://github.com/Tsuki-hash/Remova/releases", installInApp: true };
const update = { rid: 7, version: "1.3.1", download: vi.fn(), install: vi.fn(), close: vi.fn() };

const releasePayload=vi.fn();
beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(api.onlineUpdateSupported).mockResolvedValue(true);
  vi.mocked(requestConfirm).mockResolvedValue(true);
  vi.mocked(check).mockResolvedValue(update as unknown as Awaited<ReturnType<typeof check>>);
  vi.mocked(api.downloadVerifiedUpdate).mockImplementation(async (rid, version, progress) => {
    expect(rid).toBe(7);
    expect(version).toBeTruthy();
    let total: number | undefined;
    await update.download((event: { event: string; data: { contentLength?: number; chunkLength?: number } }) => {
      if(event.event==="Started") total=event.data.contentLength;
      if(event.event==="Progress") progress(event.data.chunkLength ?? 0,total);
    });
    return { install: update.install, close: releasePayload };
  });
  releasePayload.mockResolvedValue(undefined);
  update.download.mockResolvedValue(undefined);
  update.install.mockResolvedValue(undefined);
  update.close.mockResolvedValue(undefined);
});

describe("safe online update", () => {
  it.each(["msi","portable"] as const)("confirms and requests only the %s channel", async channel => {
    await installUpdate({ ...info, channel }, { current: false }, () => false, vi.fn());
    expect(check).toHaveBeenCalledWith({ target: "windows-x86_64-" + channel, timeout: 30000 });
    expect(vi.mocked(requestConfirm).mock.calls[0]?.[0].message).toMatch(channel === "msi" ? /MSI/ : /ZIP/);
    expect(update.install).toHaveBeenCalledOnce();
  });
  it.each(["msi","portable"] as const)("stops %s after eligibility changes during confirmation", async channel => {
    vi.mocked(api.onlineUpdateSupported).mockResolvedValueOnce(true).mockResolvedValueOnce(false);
    await expect(installUpdate({ ...info, channel }, {current:false},()=>false,vi.fn())).rejects.toThrow("update:manual_only_env");
    expect(check).not.toHaveBeenCalled();
    expect(update.install).not.toHaveBeenCalled();
  });
  it("holds the native slot through verification and installation, then releases it", async () => {
    const busy = { current: false };
    update.download.mockImplementation(async () => {
      expect(busy.current).toBe(true);
      expect(acquireUpdateSlot()).toBeNull();
      await expect(trackNativeCall(async () => "restore")).rejects.toThrow("update:busy");
    });
    await installUpdate(info, busy, () => false, vi.fn());
    expect(check).toHaveBeenCalledWith({ target: "windows-x86_64-nsis", timeout: 30000 });
    expect(update.install).toHaveBeenCalledOnce();
    expect(api.downloadVerifiedUpdate).toHaveBeenCalledWith(7, "1.3.1", expect.any(Function));
    expect(releasePayload).toHaveBeenCalledOnce();
    expect(update.close).toHaveBeenCalledOnce();
    expect(busy.current).toBe(false);
    expect(await trackNativeCall(async () => "available")).toBe("available");
  });

  it("never installs after a signature or download failure and permits retry", async () => {
    update.download.mockRejectedValueOnce(new Error("invalid signature"));
    const busy = { current: false };
    await expect(installUpdate(info, busy, () => false, vi.fn())).rejects.toThrow("invalid signature");
    expect(update.install).not.toHaveBeenCalled();
    expect(update.close).toHaveBeenCalledOnce();
    expect(busy.current).toBe(false);
    await installUpdate(info, busy, () => false, vi.fn());
    expect(update.install).toHaveBeenCalledOnce();
  });

  it("does not check or download when the user cancels", async () => {
    vi.mocked(requestConfirm).mockResolvedValue(false);
    await installUpdate(info, { current: false }, () => false, vi.fn());
    expect(check).not.toHaveBeenCalled();
  });

  it("rechecks tasks after confirmation to prevent a race", async () => {
    const busy = { current: false };
    vi.mocked(requestConfirm).mockImplementation(async () => { busy.current = true; return true; });
    await expect(installUpdate(info, busy, () => false, vi.fn())).rejects.toThrow("update:busy");
    expect(check).not.toHaveBeenCalled();
  });

  it("refuses installation while a native restore or management call is running", async () => {
    let finish!: () => void;
    const pending = trackNativeCall(() => new Promise<void>((resolve) => { finish = resolve; }));
    try {
      await expect(installUpdate(info, { current: false }, () => false, vi.fn())).rejects.toThrow("update:busy");
      expect(check).not.toHaveBeenCalled();
    } finally { finish(); await pending; }
  });

  it("blocks installation during monitoring or for unsupported launches", async () => {
    await expect(installUpdate(info, { current: false }, () => true, vi.fn())).rejects.toThrow("update:busy");
    vi.mocked(api.onlineUpdateSupported).mockResolvedValue(false);
    await expect(installUpdate(info, { current: false }, () => false, vi.fn())).rejects.toThrow("update:manual_only_env");
    expect(requestConfirm).not.toHaveBeenCalled();
    expect(check).not.toHaveBeenCalled();
  });

  it("does not install a newly published version that the user has not confirmed", async () => {
    vi.mocked(check).mockResolvedValue({ ...update, version: "1.4.0" } as unknown as Awaited<ReturnType<typeof check>>);
    await expect(installUpdate(info, { current: false }, () => false, vi.fn())).rejects.toThrow("update:version_changed");
    expect(update.download).not.toHaveBeenCalled();
    expect(update.install).not.toHaveBeenCalled();
    expect(update.close).toHaveBeenCalledOnce();
  });

  it.each(["V1.3.1", "1.3.1+build.7"])("accepts equivalent update version %s", async (version) => {
    vi.mocked(check).mockResolvedValueOnce({ ...update, version } as unknown as Awaited<ReturnType<typeof check>>);
    await installUpdate({ ...info, version: "1.3.1" }, { current: false }, () => false, vi.fn());
    expect(update.install).toHaveBeenCalledOnce();
  });

  it("refuses a different prerelease before downloading", async () => {
    vi.mocked(check).mockResolvedValueOnce({ ...update, version: "1.3.1-beta.2" } as unknown as Awaited<ReturnType<typeof check>>);
    await expect(installUpdate({ ...info, version: "1.3.1-beta.1" }, { current: false }, () => false, vi.fn())).rejects.toThrow("update:version_changed");
    expect(update.download).not.toHaveBeenCalled();
  });

  it("reports download progress in percent and installs after the download", async () => {
    update.download.mockImplementation(async (cb: (e: { event: string; data: { chunkLength?: number; contentLength?: number } }) => void) => {
      cb({ event: "Started", data: { contentLength: 200 } });
      cb({ event: "Progress", data: { chunkLength: 50 } });
      cb({ event: "Progress", data: { chunkLength: 150 } });
    });
    const progress = vi.fn();
    await installUpdate(info, { current: false }, () => false, progress);
    expect(progress).toHaveBeenCalledWith({ phase: "downloading", percent: 25 });
    expect(progress).toHaveBeenCalledWith({ phase: "downloading", percent: 100 });
    expect(progress).toHaveBeenLastCalledWith(null);
    expect(update.install).toHaveBeenCalledOnce();
  });

  it("refuses in-app install when this install type cannot update in place", async () => {
    await expect(
      installUpdate({ ...info, installInApp: false }, { current: false }, () => false, vi.fn()),
    ).rejects.toThrow("update:manual_only_type");
    expect(check).not.toHaveBeenCalled();
  });

  it("maps update failure tokens to text without leaking internals", async () => {
    for (const token of [
      "update:busy",
      "update:manual_only_type",
      "update:manual_only_env",
      "update:check_failed",
      "update:version_changed",
      "update:http_failed",
    ]) {
      const msg = updateErrorMessage(new Error(token));
      expect(msg).not.toContain("update:");
      expect(msg).not.toBe(token);
    }
    // Unknown / plugin errors collapse to the generic message — the raw
    // English string must never reach the toast.
    const generic = updateErrorMessage(new Error("download failed: hyper::x"));
    expect(generic).not.toContain("hyper");
    expect(generic).toBe(updateErrorMessage(new Error("anything else")));
  });

  it("releases both slots when launching the installer fails", async () => {
    update.install.mockRejectedValueOnce(new Error("installer launch failed"));
    const busy = { current: false };
    const progress = vi.fn();
    await expect(installUpdate(info, busy, () => false, progress)).rejects.toThrow("installer launch failed");
    expect(busy.current).toBe(false);
    expect(progress).toHaveBeenLastCalledWith(null);
    expect(await trackNativeCall(async () => true)).toBe(true);
  });
});


it.each(["confirmation","download"] as const)("does not hand off if the install channel changes during %s",async phase=>{
  let eligible=true;
  vi.mocked(api.onlineUpdateSupported).mockImplementation(async()=>eligible);
  if(phase==="confirmation") vi.mocked(requestConfirm).mockImplementation(async()=>{eligible=false;return true;});
  else update.download.mockImplementation(async()=>{eligible=false;});
  const busy={current:false};
  await expect(installUpdate(info,busy,()=>false,vi.fn())).rejects.toThrow("update:manual_only_env");
  expect(update.download).toHaveBeenCalledTimes(phase==="confirmation"?0:1);
  expect(releasePayload).toHaveBeenCalledTimes(phase==="confirmation"?0:1);
  expect(update.install).not.toHaveBeenCalled();
  expect(busy.current).toBe(false);
  expect(await trackNativeCall(async()=>true)).toBe(true);
});

it("refuses a monitoring session started before installer handoff",async()=>{
  let watching=false;
  update.download.mockImplementation(async()=>{watching=true;});
  await expect(installUpdate(info,{current:false},()=>watching,vi.fn())).rejects.toThrow("update:busy");
  expect(update.install).not.toHaveBeenCalled();
  expect(update.close).toHaveBeenCalledOnce();
});

it.each(["zh","en"] as const)("distinguishes check, download, verification and launch failures in %s",async lang=>{
  const {setLang}=await import("../i18n");
  setLang(lang);
  try {
    const messages=["check_failed","download_failed","verification_failed","launch_failed"].map(stage=>updateErrorMessage("update:"+stage));
    expect(new Set(messages).size).toBe(4);
    const { t } = await import("../i18n");
    expect(updateErrorMessage("update:assets")).toBe(t().updateAssetsUnavailable);
    expect(updateErrorMessage("update:rate_limited")).toBe(t().versionRateLimited);
    for(const msg of messages) expect(msg).not.toContain("update:");
  } finally {setLang("zh");}
});

it.each([true,false])("publishes distinct download percentages for tiny chunks (known %s)", async known => {
  const count = 8192;
  vi.mocked(api.downloadVerifiedUpdate).mockImplementation(async (_rid,_version,chunk) => {
    for(let i=0;i<count;i++) chunk(1024,known ? count*1024 : undefined);
    return {install:update.install, close:releasePayload};
  });
  const progress = vi.fn();
  await installUpdate(info,{current:false},()=>false,progress);
  const phases = progress.mock.calls.map(([value])=>value);
  const values = phases.filter(p=>p?.phase==="downloading").map(p=>p.percent);
  expect(values.length).toBe(new Set(values).size);
  expect(values.at(-1)).toBe(known ? 100 : undefined);
  expect(phases.at(-2)?.phase).toBe("installing");
  expect(phases.at(-1)).toBeNull();
  expect(update.install).toHaveBeenCalledOnce();
});
