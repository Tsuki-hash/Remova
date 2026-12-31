import { describe, expect, it, vi, beforeEach } from "vitest";
import { checkLatestRelease, openUpdateDownload, RELEASES_URL } from "../lib/updateCheck";

vi.mock("../lib/api", () => ({
  api: {
    checkGithubLatest: vi.fn(),
    onlineUpdateSupported: vi.fn().mockResolvedValue(false),
    openPath: vi.fn(),
  },
}));

const { api } = await import("../lib/api");

describe("updateCheck", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it.each(["nsis","msi","portable"] as const)("preserves the native %s channel through discovery", async channel => {
    vi.mocked(api.checkGithubLatest).mockResolvedValueOnce({
      version:"1.6.4", url:RELEASES_URL, channel, update_assets_available:true,
    });
    vi.mocked(api.onlineUpdateSupported).mockResolvedValueOnce(true);
    const result = await checkLatestRelease();
    expect(result).toMatchObject({ok:true,info:{channel,installInApp:true}});
  });

  it("maps a version payload to UpdateInfo", async () => {
    (api.checkGithubLatest as ReturnType<typeof vi.fn>).mockResolvedValue({
      version: "1.3.0",
      url: "https://example/r",
      download_url: "https://example/d.exe",
    });
    const r = await checkLatestRelease();
    expect(r.ok).toBe(true);
    if (r.ok) {
      expect(r.info?.version).toBe("1.3.0");
      expect(r.info?.downloadUrl).toBe("https://example/d.exe");
    }
  });

  it("returns info:null when no version", async () => {
    (api.checkGithubLatest as ReturnType<typeof vi.fn>).mockResolvedValue(null);
    const r = await checkLatestRelease();
    expect(r).toEqual({ ok: true, info: null });
  });

  it("reports failure reasons instead of throwing", async () => {
    (api.checkGithubLatest as ReturnType<typeof vi.fn>).mockRejectedValue("offline");
    const r = await checkLatestRelease();
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.reason).toContain("offline");
  });

  it("prefers downloadUrl when opening update", async () => {
    await openUpdateDownload({
      version: "1.3.0",
      url: RELEASES_URL,
      downloadUrl: "https://example/d.exe",
    });
    expect(api.openPath).toHaveBeenCalledWith("https://example/d.exe");
    await openUpdateDownload({ version: "1.3.0", url: RELEASES_URL });
    expect(api.openPath).toHaveBeenCalledWith(RELEASES_URL);
  });

  it("marks installInApp from the backend capability, failing closed", async () => {
    const supported = api.onlineUpdateSupported as ReturnType<typeof vi.fn>;
    (api.checkGithubLatest as ReturnType<typeof vi.fn>).mockResolvedValue({
      version: "1.3.0",
      url: "https://example/r",
      update_assets_available: true,
    });
    supported.mockResolvedValue(true);
    const r = await checkLatestRelease();
    expect(r.ok).toBe(true);
    if (r.ok) expect(r.info?.installInApp).toBe(true);
    supported.mockResolvedValue(false);
    const r2 = await checkLatestRelease();
    expect(r2.ok).toBe(true);
    if (r2.ok) expect(r2.info?.installInApp).toBe(false);
    supported.mockRejectedValue(new Error("ipc gone"));
    const r3 = await checkLatestRelease();
    expect(r3.ok).toBe(true);
    if (r3.ok) expect(r3.info?.installInApp).toBe(false);
  });

  it("keeps manual downloads when the release has no verified asset listing", async () => {
    (api.checkGithubLatest as ReturnType<typeof vi.fn>).mockResolvedValue({ version: "1.5.3" });
    const r = await checkLatestRelease();
    expect(r.ok && r.info?.installInApp).toBe(false);
    expect(api.onlineUpdateSupported).not.toHaveBeenCalled();
  });

  it("falls back to the release page when the asset URL cannot be opened", async () => {
    const openPath = api.openPath as ReturnType<typeof vi.fn>;
    openPath.mockImplementation((target: string) =>
      target === "https://example/d.exe"
        ? Promise.reject(new Error("open failed"))
        : Promise.resolve(),
    );
    await openUpdateDownload({
      version: "1.3.0",
      url: RELEASES_URL,
      downloadUrl: "https://example/d.exe",
    });
    expect(openPath).toHaveBeenCalledWith("https://example/d.exe");
    expect(openPath).toHaveBeenLastCalledWith(RELEASES_URL);
  });

  it("propagates failure when no target can be opened", async () => {
    const openPath = api.openPath as ReturnType<typeof vi.fn>;
    openPath.mockRejectedValue(new Error("no shell"));
    await expect(
      openUpdateDownload({ version: "1.3.0", url: RELEASES_URL }),
    ).rejects.toThrow("no shell");
  });

  it("skips the old release page if a newer check supersedes a pending download", async () => {
    const openPath = vi.mocked(api.openPath);
    let fail!: (error: Error) => void;
    let current = true;
    openPath.mockImplementationOnce(() => new Promise((_resolve, reject) => { fail = reject; }));
    const pending = openUpdateDownload(
      { version: "1.3.0", url: RELEASES_URL, downloadUrl: "https://example/d.exe" },
      () => current,
    );
    current = false;
    fail(new Error("no shell"));
    await pending;
    expect(openPath).toHaveBeenCalledExactlyOnceWith("https://example/d.exe");
  });
});

it.each(["type", "environment", "rate_limited", "assets", "elevated", "registration"] as const)(
  "keeps the manual reason for %s", async reason => {
    vi.mocked(api.checkGithubLatest).mockResolvedValueOnce({
      version: "1.8.0", url: RELEASES_URL, manual_reason: reason, update_assets_available: false,
    });
    const result = await checkLatestRelease();
    expect(result.ok && result.info?.manualReason).toBe(reason);
    expect(api.openPath).not.toHaveBeenCalled();
  },
);

it("shares only an in-flight discovery and releases it on failure before retry", async () => {
  const { trackNativeCall, updateSlotAvailable } = await import("../lib/nativeActivity");
  let settle!: () => void;
  const github = vi.mocked(api.checkGithubLatest);
  github.mockClear();
  github.mockImplementation(() => trackNativeCall(
    () => new Promise((_, reject) => { settle = () => reject(new Error("update:network")); }),
    "check_github_latest",
  ));
  const startup = checkLatestRelease();
  const manual = checkLatestRelease();
  expect.soft(github).toHaveBeenCalledTimes(1);
  expect(updateSlotAvailable()).toBe(false);
  settle();
  expect(await manual).toEqual({ok: false, reason: "update:network"});
  expect(github).toHaveBeenCalledTimes(1);
  expect(await startup).toEqual(await manual);
  expect(updateSlotAvailable()).toBe(true);
  github.mockResolvedValue({ version: "2.0.0", url: RELEASES_URL, update_assets_available: true });
  vi.mocked(api.onlineUpdateSupported).mockResolvedValue(true);
  const [first, repeated] = await Promise.all([checkLatestRelease(), checkLatestRelease()]);
  expect(github).toHaveBeenCalledTimes(2);
  expect(first.ok && first.info?.installInApp).toBe(true);
  expect(first).toEqual(repeated);
  expect(updateSlotAvailable()).toBe(true);
});
