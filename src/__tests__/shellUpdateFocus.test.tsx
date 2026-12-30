// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { check } from "@tauri-apps/plugin-updater";
import { ShellFooter } from "../components/ShellChrome";
import { ConfirmHost } from "../components/ui/ConfirmHost";
import { setLang, t } from "../i18n";
import { api } from "../lib/api";
import { requestConfirm, settleConfirm } from "../lib/confirm";
import { dismissToast, getToasts } from "../lib/toast";

vi.mock("@tauri-apps/plugin-updater", () => ({ check: vi.fn() }));
vi.mock("../lib/api", () => ({ api: { onlineUpdateSupported: vi.fn(), downloadVerifiedUpdate: vi.fn() } }));

const info = { version: "2.0.0", url: "https://example.test/release", installInApp: true };
type Metadata = Awaited<ReturnType<typeof check>>;

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(api.onlineUpdateSupported).mockResolvedValue(true);
});

afterEach(() => {
  cleanup();
  settleConfirm(false);
  for (const toast of getToasts()) dismissToast(toast.id);
  setLang("zh");
});

async function begin() {
  const busyRef = { current: false };
  const L = t();
  const scene = (blocked = false, update: typeof info | null = info) => <>
    <ConfirmHost />
    <button>Other task</button>
    <ShellFooter updateInfo={update} busyRef={busyRef} updateBlocked={blocked} />
  </>;
  const view = render(scene());
  const opener = screen.getByRole("button", { name: L.versionInstall + " v" + info.version });
  const manual = screen.getByRole("button", { name: L.versionDownload + " v" + info.version });
  const other = screen.getByText("Other task");
  opener.focus();
  await act(async () => { fireEvent.click(opener); });
  expect(document.activeElement).toBe(screen.getByRole("button", { name: L.cancel }));
  const confirm = async () => {
    const button = screen.getByRole("button", { name: L.versionInstallClose });
    button.focus();
    await act(async () => { fireEvent.click(button); });
  };
  return { opener, manual, other, confirm, show: (blocked = false, update?: typeof info | null) => view.rerender(scene(blocked, update)) };
}

for (const lang of ["zh", "en"] as const) {
  it.each(["check", "download", "handoff", "complete"])(
    "returns focus after the update overlay closes in " + lang + " (%s)", async mode => {
      setLang(lang);
      let respond!: (value: Metadata) => void;
      const checking = new Promise<Metadata>(resolve => { respond = resolve; });
      const install = vi.fn(async () => { if (mode === "handoff") throw new Error("handoff failed"); });
      vi.mocked(api.downloadVerifiedUpdate).mockImplementation(async () => {
        if (mode === "download") throw new Error("download failed");
        return { install, close: async () => {} };
      });
      const { opener, confirm } = await begin();
      let recheck!: (ok: boolean) => void;
      vi.mocked(api.onlineUpdateSupported).mockReturnValueOnce(new Promise(resolve => { recheck = resolve; }));
      vi.mocked(check).mockImplementationOnce(() => {
        // Chromium blurs a disabled button before the overlay takes focus. jsdom does not.
        opener.blur();
        return checking;
      });
      await confirm();
      expect(document.activeElement).toBe(opener);
      await act(async () => { recheck(true); });
      const dialog = screen.getByRole("dialog");
      expect(document.activeElement).toBe(dialog);
      expect(opener.matches(":disabled")).toBe(true);
      fireEvent.keyDown(dialog, { key: "Escape" });
      expect(document.activeElement).toBe(dialog);
      await act(async () => {
        respond(mode === "check" ? null : { version: info.version, rid: 7, close: async () => {} } as Metadata);
      });
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(check).toHaveBeenCalledOnce();
      expect(api.downloadVerifiedUpdate).toHaveBeenCalledTimes(mode === "check" ? 0 : 1);
      expect(install).toHaveBeenCalledTimes(mode === "complete" || mode === "handoff" ? 1 : 0);
      expect(opener.matches(":enabled")).toBe(true);
      expect(document.activeElement).toBe(opener);
    },
  );
}

it("keeps keyboard access to manual download if another task blocks confirmation", async () => {
  const { show, manual, confirm } = await begin();
  show(true);
  await confirm();
  expect(check).not.toHaveBeenCalled();
  expect(api.downloadVerifiedUpdate).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(manual);
  show();
  expect(document.activeElement).toBe(manual);
});

it("leaves focus on the trigger after cancellation", async () => {
  const { opener } = await begin();
  await act(async () => { fireEvent.keyDown(document.activeElement!, { key: "Escape" }); });
  expect(document.activeElement).toBe(opener);
  expect(check).not.toHaveBeenCalled();
});

it.each(["other", "dialog", "removed", "replacement"])("respects focus ownership on a late reply (%s)", async mode => {
  const { opener, other, confirm, show } = await begin();
  let finish!: (ok: boolean) => void;
  vi.mocked(api.onlineUpdateSupported).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  await confirm();
  if (mode === "removed") show(false, null);
  else if (mode === "replacement") {
    opener.blur();
    show(false, { ...info, version: "2.1.0" });
  } else if (mode === "dialog") {
    act(() => { void requestConfirm({ title: "Next" }); });
  } else other.focus();
  const expected = document.activeElement;
  expect(expected).not.toBe(opener);
  await act(async () => { finish(false); });
  expect(document.activeElement).toBe(expected);
  expect(check).not.toHaveBeenCalled();
});
