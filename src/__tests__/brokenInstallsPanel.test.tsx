// @vitest-environment jsdom
// M1 (SOP §9.7): broken MSI records are detected read-only and the first
// action is re-running the vendor uninstaller, followed by a rescan.
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { BrokenInstallsPanel } from "../components/BrokenInstallsPanel";
import { setLang, t } from "../i18n";
import type { BrokenInstall } from "../types";

const complete = (items: BrokenInstall[]) => ({
  items,
  completeness: { status: "complete", roots_scanned: 4, failed_roots: [] },
});
const row: BrokenInstall = {
  guid: "{11111111-1111-1111-1111-111111111111}",
  reason: "broken_install_missing_dir",
  app: {
    name: "Broken App",
    version: "1.2.3",
    publisher: "Vendor",
    install_location: "C:\\Program Files\\Broken App",
    uninstall_string: 'MsiExec.exe /X{11111111-1111-1111-1111-111111111111}',
    quiet_uninstall_string: "",
    source: "HKLM64",
    registry_key: "broken-app",
    estimated_size_kb: 1024,
    install_date: "2024-01-01",
    display_icon: "",
  },
};

const brokenInstalls = vi.fn();
const officialUninstall = vi.fn();
const cleanupBrokenInstall = vi.fn();
const elevateRestart = vi.fn();
const requestConfirmEx = vi.hoisted(() =>
  vi.fn(async (_options: { title: string; message?: string }) => ({ ok: true, checked: false })),
);
vi.mock("../lib/api", () => ({
  api: {
    appIconData: vi.fn(async () => null),
    brokenInstalls: (...a: unknown[]) => brokenInstalls(...a),
    officialUninstall: (...a: unknown[]) => officialUninstall(...a),
    cleanupBrokenInstall: (...a: unknown[]) => cleanupBrokenInstall(...a),
    elevateRestart: (...a: unknown[]) => elevateRestart(...a),
  },
}));
vi.mock("../lib/confirm", () => ({ requestConfirmEx }));
vi.mock("../lib/toast", () => ({
  toast: { success: vi.fn(), error: vi.fn(), info: vi.fn() },
}));
afterEach(cleanup);
beforeEach(() => {
  vi.clearAllMocks();
  setLang("zh");
});

const panel = () =>
  render(<BrokenInstallsPanel onClose={vi.fn()} onError={vi.fn()} />);

it("lists a broken MSI record with its missing path and GUID", async () => {
  brokenInstalls.mockResolvedValue(complete([row]));
  panel();
  await screen.findByText("Broken App");
  const L = t();
  expect(screen.getByText(row.app.install_location, { exact: false })).toBeTruthy();
  expect(screen.getByText(row.guid, { exact: false })).toBeTruthy();
  expect(screen.getByText(L.brokenInstallsMissingDir, { exact: false })).toBeTruthy();
});

it("says so when there is nothing to repair", async () => {
  brokenInstalls.mockResolvedValue(complete([]));
  panel();
  await screen.findByText(t().brokenInstallsEmpty);
});

it("re-runs the vendor uninstaller and rescans afterwards", async () => {
  // initial listing, the pre-launch re-check, then the post-uninstall rescan
  brokenInstalls
    .mockResolvedValueOnce(complete([row]))
    .mockResolvedValueOnce(complete([row]))
    .mockResolvedValueOnce(complete([]));
  officialUninstall.mockResolvedValue({ ok: true, message: "done", had_command: true });
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(screen.getByRole("button", { name: t().brokenInstallsRerun }));
  await waitFor(() => expect(officialUninstall).toHaveBeenCalledWith(row.app));
  await waitFor(() => expect(brokenInstalls).toHaveBeenCalledTimes(3));
  await screen.findByText(t().brokenInstallsEmpty);
});

it("names the app and the silent start before re-running the uninstaller", async () => {
  // Keep the confirmation open: nothing may reach the backend while the user
  // is still reading it.
  let settle: (result: { ok: boolean; checked: boolean }) => void = () => {};
  requestConfirmEx.mockImplementationOnce(
    () => new Promise(resolve => { settle = resolve; }),
  );
  brokenInstalls.mockResolvedValue(complete([row]));
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(screen.getByRole("button", { name: t().brokenInstallsRerun }));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledTimes(1));
  const options = requestConfirmEx.mock.calls[0]?.[0] as { title: string; message: string };
  expect(options.title).toBe(t().brokenInstallsRerun);
  expect(options.message).toBe(t().brokenInstallsRerunConfirm(row.app.name));
  expect(options.message).toContain(row.app.name);
  expect(options.message).toContain("静默");
  // While the dialog is open, no scan and no uninstall may have started.
  expect(brokenInstalls).toHaveBeenCalledTimes(1);
  expect(officialUninstall).not.toHaveBeenCalled();
  settle({ ok: false, checked: false });
  await waitFor(() => expect(officialUninstall).not.toHaveBeenCalled());
});

it("starts nothing when the re-run confirmation is declined", async () => {
  requestConfirmEx.mockResolvedValueOnce({ ok: false, checked: false });
  brokenInstalls.mockResolvedValue(complete([row]));
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(screen.getByRole("button", { name: t().brokenInstallsRerun }));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledTimes(1));
  expect(officialUninstall).not.toHaveBeenCalled();
});

it("does not launch when the re-check no longer lists the record", async () => {
  const { toast } = await import("../lib/toast");
  // The directory may have been restored: the fresh scan no longer reports it.
  brokenInstalls
    .mockResolvedValueOnce(complete([row]))
    .mockResolvedValueOnce(complete([]));
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(screen.getByRole("button", { name: t().brokenInstallsRerun }));
  await waitFor(() => expect(brokenInstalls).toHaveBeenCalledTimes(2));
  expect(officialUninstall).not.toHaveBeenCalled();
  expect(toast.info).toHaveBeenCalledWith(t().brokenInstallsRerunStale);
  await screen.findByText(t().brokenInstallsEmpty);
});

it("drops the rows when the re-check cannot be read", async () => {
  brokenInstalls
    .mockResolvedValueOnce(complete([row]))
    .mockRejectedValueOnce("scan failed");
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(screen.getByRole("button", { name: t().brokenInstallsRerun }));
  await waitFor(() => expect(brokenInstalls).toHaveBeenCalledTimes(2));
  expect(officialUninstall).not.toHaveBeenCalled();
  // No stale row may keep offering either action.
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: t().brokenInstallsRerun })).toBeNull(),
  );
  expect(screen.queryByRole("button", { name: t().brokenInstallsRemove })).toBeNull();
});

it("keeps the row usable when the uninstaller fails but the record is still listed", async () => {
  const { toast } = await import("../lib/toast");
  brokenInstalls.mockResolvedValue(complete([row]));
  officialUninstall.mockResolvedValue({ ok: false, message: "1603", had_command: true });
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(screen.getByRole("button", { name: t().brokenInstallsRerun }));
  await waitFor(() => expect(officialUninstall).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(toast.info).toHaveBeenCalledWith(t().brokenInstallsStillBroken));
  expect(screen.getByRole("button", { name: t().brokenInstallsRerun })).toBeTruthy();
});

it("removes a broken record only after confirmation and reports the backup", async () => {
  const { toast } = await import("../lib/toast");
  brokenInstalls.mockResolvedValueOnce(complete([row])).mockResolvedValueOnce(complete([]));
  cleanupBrokenInstall.mockResolvedValue({
    removed: [row.app.registry_key],
    failed: [],
    backup_dir: "C:\\ProgramData\\Remova\\Backup\\sess",
  });
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(screen.getByRole("button", { name: t().brokenInstallsRemove }));
  await waitFor(() =>
    expect(cleanupBrokenInstall).toHaveBeenCalledWith(
      row.app.name,
      row.app.registry_key,
      row.guid,
    ),
  );
  await waitFor(() => expect(toast.success).toHaveBeenCalled());
  await waitFor(() => expect(brokenInstalls).toHaveBeenCalledTimes(2));
});

it("offers an elevated restart when removal is refused for admin rights", async () => {
  const { toast } = await import("../lib/toast");
  brokenInstalls.mockResolvedValue(complete([row]));
  cleanupBrokenInstall.mockRejectedValue(
    "administrator privileges are required for machine-wide records",
  );
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(screen.getByRole("button", { name: t().brokenInstallsRemove }));
  await waitFor(() => expect(cleanupBrokenInstall).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledTimes(2));
  expect(requestConfirmEx).toHaveBeenLastCalledWith(
    expect.objectContaining({ message: t().brokenInstallsNeedAdmin }),
  );
  await waitFor(() => expect(elevateRestart).toHaveBeenCalledTimes(1));
  expect(toast.error).not.toHaveBeenCalled();
});

it("keeps standard privileges when the elevation prompt is declined", async () => {
  requestConfirmEx
    .mockResolvedValueOnce({ ok: true, checked: false })
    .mockResolvedValueOnce({ ok: false, checked: false });
  brokenInstalls.mockResolvedValue(complete([row]));
  cleanupBrokenInstall.mockRejectedValue(
    "administrator privileges are required for machine-wide records",
  );
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(screen.getByRole("button", { name: t().brokenInstallsRemove }));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledTimes(2));
  expect(elevateRestart).not.toHaveBeenCalled();
});

it("reports other removal failures without the elevation prompt", async () => {
  const { toast } = await import("../lib/toast");
  brokenInstalls.mockResolvedValue(complete([row]));
  cleanupBrokenInstall.mockRejectedValue("boom");
  panel();
  await screen.findByText("Broken App");
  fireEvent.click(screen.getByRole("button", { name: t().brokenInstallsRemove }));
  await waitFor(() => expect(toast.error).toHaveBeenCalled());
  expect(toast.error).toHaveBeenCalledWith(
    t().brokenInstallsRemoveFailed("操作失败：boom"),
  );
  expect(elevateRestart).not.toHaveBeenCalled();
});
