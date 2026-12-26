// @vitest-environment jsdom
// The toolbox keeps an always-visible Releases entry beside the update check.
import { afterEach, expect, it, vi } from "vitest";
import { getConfirm, settleConfirm } from "../lib/confirm";
import { toast } from "../lib/toast";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MorePage } from "../components/MorePage";
import { useMoreRestore } from "../hooks/useMoreRestore";
import type { ComponentProps } from "react";
import { api } from "../lib/api";
import { RELEASES_URL } from "../lib/updateCheck";
import { setLang, t } from "../i18n";
import { requestBackupSession } from "../lib/backupSessionNavigation";

vi.mock("../lib/api", () => ({
  api: { openPath: vi.fn().mockResolvedValue(undefined),
    rebootGateStatus: vi.fn().mockResolvedValue("clear"),
    clearCorruptRebootGate: vi.fn().mockResolvedValue(true),
    backupSessions: vi.fn().mockResolvedValue([{ name: "newest", size_kb: 1, created_at: "2", sealed: true }, { name: "requested", size_kb: 1, created_at: "1", sealed: true }]),
    previewRestore: vi.fn(async (name: string) => ({ name, files: 0, registry: 0, path_entries: 0, existing: 0, unavailable: 0, entries: [] })),
    cancelRestorePreview: vi.fn(async () => true),
    restoreSessionByName: vi.fn() },
}));

afterEach(() => { cleanup(); setLang("zh"); });

function Toolbox(props: Omit<ComponentProps<typeof MorePage>, "restore">) {
  const restore = useMoreRestore(props.onError);
  return <MorePage {...props} restore={restore} />;
}

it.each(["zh", "en"] as const)("opens the Releases page alongside the update check in %s", async lang => {
  setLang(lang);
  render(
    <Toolbox
      settingsOnly
      selected={null}
      monitoring={false}
      monitorDiff={null}
      lastReport={null}
      closeMode={null}
      onCloseModeChange={vi.fn()}
      onIgnorePublisher={vi.fn()}
      onToggleMonitor={vi.fn()}
      onMonitorToCleanup={vi.fn()}
      onDismissMonitor={vi.fn()}
      onExportReport={vi.fn()}
      onError={vi.fn()}
      onCheckUpdate={vi.fn()}
      onGoSoftware={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: t().groupHelp }));
  fireEvent.click(await screen.findByRole("button", { name: t().openReleases }));
  await waitFor(() => expect(api.openPath).toHaveBeenCalledWith(RELEASES_URL));
  expect(screen.getByRole("button", { name: t().versionCheck }).hasAttribute("aria-expanded")).toBe(false);
  expect(screen.getByRole("button", { name: t().openReleases }).hasAttribute("aria-expanded")).toBe(false);
  vi.mocked(api.openPath).mockClear();
  const feedback=screen.getByRole("button",{name:t().openFeedback});
  fireEvent.click(feedback);
  expect(api.openPath).not.toHaveBeenCalled();
  expect(getConfirm()?.message).toBe(t().feedbackPrivacy);
  await act(async()=>settleConfirm(false));
  expect(api.openPath).not.toHaveBeenCalled();
  fireEvent.click(feedback);
  await act(async()=>settleConfirm(true));
  expect(api.openPath).toHaveBeenCalledWith("https://github.com/Tsuki-hash/Remova/issues/new/choose");
  const discussions=screen.getByRole("button",{name:t().openDiscussions});
  fireEvent.click(discussions);
  expect(api.openPath).toHaveBeenCalledWith("https://github.com/Tsuki-hash/Remova/discussions");
  const error=vi.spyOn(toast,"error").mockImplementation(()=>1);
  vi.mocked(api.openPath).mockRejectedValueOnce(Error("open_path:failed"));
  fireEvent.click(discussions);
  await waitFor(()=>expect(error).toHaveBeenCalledOnce());
  error.mockRestore();
  fireEvent.click(screen.getByRole("button", { name: t().groupGeneral }));
  expect(screen.getByRole("button", { name: t().aiSettings }).getAttribute("aria-expanded")).toBe("false");
});

it("opens the requested backup from the toolbox", async () => {
  render(
    <Toolbox
      selected={null}
      monitoring={false}
      monitorDiff={null}
      lastReport={null}
      closeMode={null}
      onCloseModeChange={vi.fn()}
      onIgnorePublisher={vi.fn()}
      onToggleMonitor={vi.fn()}
      onMonitorToCleanup={vi.fn()}
      onDismissMonitor={vi.fn()}
      onExportReport={vi.fn()}
      onError={vi.fn()}
      onCheckUpdate={vi.fn()}
      onGoSoftware={vi.fn()}
    />,
  );
  requestBackupSession("requested");
  await waitFor(() => expect(api.previewRestore).toHaveBeenCalledWith("requested", expect.any(String)));
  expect(api.previewRestore).not.toHaveBeenCalledWith("newest", expect.any(String));
  expect(api.restoreSessionByName).not.toHaveBeenCalled();
});

it("offers a recovery action for a corrupt reboot gate", async () => {
  vi.mocked(api.rebootGateStatus).mockResolvedValueOnce("corrupt");
  render(
    <Toolbox
      selected={null}
      monitoring={false}
      monitorDiff={null}
      lastReport={null}
      closeMode={null}
      onCloseModeChange={vi.fn()}
      onIgnorePublisher={vi.fn()}
      onToggleMonitor={vi.fn()}
      onMonitorToCleanup={vi.fn()}
      onDismissMonitor={vi.fn()}
      onExportReport={vi.fn()}
      onError={vi.fn()}
      onCheckUpdate={vi.fn()}
      onGoSoftware={vi.fn()}
    />,
  );
  const button = await screen.findByRole("button", { name: t().rebootGateCorruptReset });
  fireEvent.click(button);
  await waitFor(() => expect(api.clearCorruptRebootGate).toHaveBeenCalled());
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: t().rebootGateCorruptReset })).toBeNull(),
  );
});

for(const lang of ["zh","en"] as const) {
  it.each(["pending","clear","corrupt","unknown"])("re-reads restart protection on repair in "+lang+" (%s)", async state=>{
    setLang(lang);
    const error=vi.fn();
    const status=vi.mocked(api.rebootGateStatus);
    const repair=vi.mocked(api.clearCorruptRebootGate);
    repair.mockClear();
    status.mockResolvedValueOnce("corrupt");
    if (state==="unknown") status.mockRejectedValueOnce("unavailable");
    else status.mockResolvedValueOnce(state);
    const { watchPendingWrite } = await import("../lib/pendingSources");
    repair.mockImplementationOnce(() => watchPendingWrite("clear_corrupt_reboot_gate",
      state === "clear" ? Promise.resolve(false) :
        Promise.reject(Error(state === "corrupt" ? "reboot:gate_rename_failed" : "reboot:gate_not_corrupt"))));
    render(<Toolbox selected={null} monitoring={false} monitorDiff={null} lastReport={null} closeMode={null}
      onCloseModeChange={vi.fn()} onIgnorePublisher={vi.fn()} onToggleMonitor={vi.fn()}
      onMonitorToCleanup={vi.fn()} onDismissMonitor={vi.fn()} onExportReport={vi.fn()} onError={error}
      onCheckUpdate={vi.fn()} onGoSoftware={vi.fn()}/>);
    const button=await screen.findByRole("button",{name:t().rebootGateCorruptReset});
    fireEvent.click(button);
    fireEvent.click(button);
    if (state==="corrupt") {
      await waitFor(()=>expect(error).toHaveBeenCalledOnce());
      expect(button.hasAttribute("disabled")).toBe(false);
    } else {
      await waitFor(()=>expect(screen.queryByText(t().rebootGateCorruptTitle)).toBeNull());
      if (state==="pending") expect(screen.getByText(t().rebootGatePending)).toBeTruthy();
      if (state==="unknown") expect(screen.getByText(t().rebootGateUnknown)).toBeTruthy();
      expect(error).not.toHaveBeenCalled();
    }
    expect(repair).toHaveBeenCalledOnce();
  });
}
