// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { check } from "@tauri-apps/plugin-updater";
import { ShellFooter } from "../components/ShellChrome";
import { CloseChoiceHost } from "../components/ui/CloseChoiceHost";
import { requestCloseChoice, settleCloseChoice } from "../lib/closeMode";
import { ConfirmHost } from "../components/ui/ConfirmHost";
import { setLang, t } from "../i18n";
import { api } from "../lib/api";
import { trackNativeCall } from "../lib/nativeActivity";
import { getConfirm, requestConfirm, settleConfirm } from "../lib/confirm";
import { dismissToast, getToasts } from "../lib/toast";

vi.mock("@tauri-apps/plugin-updater", () => ({ check: vi.fn() }));
vi.mock("../lib/api", () => ({ api: { openPath: vi.fn(), onlineUpdateSupported: vi.fn(), downloadVerifiedUpdate: vi.fn() } }));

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

async function begin(onCheckUpdate = vi.fn()) {
  const busyRef = { current: false };
  const L = t();
  const scene = (blocked = false, update: typeof info | null = info, pending = false) => <>
    <ConfirmHost />
    <button>Other task</button>
    <ShellFooter updateInfo={update} busyRef={busyRef} updateBlocked={blocked} checkingUpdate={pending} onCheckUpdate={onCheckUpdate} />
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
  return { opener, manual, other, confirm, show: (blocked = false, update?: typeof info | null, pending = false) => view.rerender(scene(blocked, update, pending)) };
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
      if (mode === "check") {
        expect(opener.isConnected).toBe(false);
        expect(document.activeElement).toBe(screen.getByRole("button",{name:t().versionCheck}));
      } else {
        expect(opener.matches(":enabled")).toBe(true);
        expect(document.activeElement).toBe(opener);
      }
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

for (const lang of ["zh", "en"] as const) {
  it.each(["dialog", "closed", "modal", "removed", "replacement", "monitor", "busy", "native", "unmount", "normal"])(
    "respects actions before the first update check returns in " + lang + " (%s)", async mode => {
      setLang(lang);
      const busy = { current: false };
      const scene = (release: typeof info | null, blocked = false) => <>
        <ConfirmHost />
        <ShellFooter updateInfo={release} busyRef={busy} updateBlocked={blocked} />
      </>;
      const view = render(scene(info));
      let finish!: (ok: boolean) => void;
      vi.mocked(api.onlineUpdateSupported).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
      const opener = screen.getByRole("button", { name: t().versionInstall + " v" + info.version });
      opener.focus();
      fireEvent.click(opener);
      fireEvent.click(opener);
      expect(api.onlineUpdateSupported).toHaveBeenCalledOnce();
      const other = vi.fn();
      let releaseTask!: () => void;
      const task = mode === "native" ? trackNativeCall(() => new Promise<void>(resolve => {
        releaseTask = resolve;
      }), "run_full_cleanup") : null;
      const modal = document.createElement("div");
      try {
        if (mode === "dialog" || mode === "closed") {
          act(() => { void requestConfirm({ title: "Feedback" }).then(other); });
          if (mode === "closed") await act(async () => settleConfirm(false));
        }
        if (mode === "modal") {
          modal.setAttribute("aria-modal", "true");
          document.body.appendChild(modal);
        }
        if (mode === "unmount") view.unmount();
        if (mode === "removed") view.rerender(scene(null));
        if (mode === "replacement") view.rerender(scene({ ...info, version: "2.1.0" }));
        if (mode === "monitor") view.rerender(scene(info, true));
        if (mode === "busy") busy.current = true;
        const owner = getConfirm();
        await act(async () => finish(true));
        if (mode === "normal") {
          expect(getConfirm()?.title).toBe(t().versionInstall + " v" + info.version);
          await act(async () => settleConfirm(false));
        } else {
          expect(getConfirm()).toBe(owner);
          if (mode === "dialog") {
            expect(other).not.toHaveBeenCalled();
            await act(async () => settleConfirm(true));
            expect(other).toHaveBeenCalledWith(true);
          }
        }
        expect(check).not.toHaveBeenCalled();
        expect(api.downloadVerifiedUpdate).not.toHaveBeenCalled();
      } finally {
        modal.remove();
        if (task) { releaseTask(); await task; }
      }
    },
  );
}

it.each(["confirm", "recheck"])("retires an old update during %s and lets the new one start", async phase => {
  const { show, confirm } = await begin();
  let finish!: (value: boolean) => void;
  if (phase === "recheck") {
    vi.mocked(api.onlineUpdateSupported).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
    await confirm();
  }
  const next = { ...info, version: "2.1.0" };
  show(false, next);
  await act(async () => { if (phase === "recheck") finish(true); });
  expect(getConfirm()).toBeNull();
  expect(check).not.toHaveBeenCalled();
  await act(async () => { fireEvent.click(screen.getByText(t().versionInstall + " v" + next.version)); });
  expect(getConfirm()?.title).toBe(t().versionInstall + " v" + next.version);
  await act(async () => settleConfirm(false));
  expect(api.downloadVerifiedUpdate).not.toHaveBeenCalled();
});

it.each(["zh","en"] as const)("leaves an independent window decision in control on recheck (%s)",async lang=>{
  setLang(lang);
  const {confirm}=await begin();
  render(<CloseChoiceHost/>);
  let answer!: (v:boolean)=>void;
  vi.mocked(api.onlineUpdateSupported).mockReturnValueOnce(new Promise(resolve=>{answer=resolve;}));
  await confirm();
  act(()=>{ void requestCloseChoice(); });
  try {
    const active=document.activeElement;
    await act(async()=>answer(true));
    expect(document.activeElement).toBe(active);
    expect(check).not.toHaveBeenCalled();
    expect(api.downloadVerifiedUpdate).not.toHaveBeenCalled();
  } finally {act(()=>settleCloseChoice("cancel"));}
});

for(const initial of ["zh","en"] as const){
  it.each(["first","confirmed","downloaded"])("reports an unconfirmed update environment in the current language from "+initial+" (%s)",async stage=>{
    setLang(initial);
    const install=vi.fn(), close=vi.fn(async()=>{});
    let reply!:(ok:boolean)=>void;
    const blocked=new Promise<boolean>(resolve=>{reply=resolve;});
    const eligibility=vi.mocked(api.onlineUpdateSupported);
    if(stage!=="first")eligibility.mockResolvedValueOnce(true);
    if(stage==="downloaded")eligibility.mockResolvedValueOnce(true);
    eligibility.mockReturnValueOnce(blocked);
    vi.mocked(check).mockResolvedValue({version:info.version,rid:7,close:async()=>{}} as Metadata);
    vi.mocked(api.downloadVerifiedUpdate).mockResolvedValue({install,close});
    const busyRef={current:false};
    const scene=()=> <><ConfirmHost/><ShellFooter updateInfo={info} busyRef={busyRef}/></>;
    const view=render(scene());
    await act(async()=>fireEvent.click(screen.getByRole("button",{name:t().versionInstall+" v"+info.version})));
    if(stage!=="first")await act(async()=>fireEvent.click(screen.getByRole("button",{name:t().versionInstallClose})));
    const next=initial==="zh"?"en":"zh";
    setLang(next);view.rerender(scene());
    await act(async()=>reply(false));
    const message=getToasts().at(-1);
    expect(message?.message).toBe(t().versionInstallFailed);
    expect(message?.detail).toMatch(next==="zh"?/原.*渠道/:/same.*channel/i);
    expect(message?.detail).not.toMatch(/管理员|administrator/i);
    expect(check).toHaveBeenCalledTimes(stage==="downloaded"?1:0);
    expect(close).toHaveBeenCalledTimes(stage==="downloaded"?1:0);
    expect(install).not.toHaveBeenCalled();
    expect(busyRef.current).toBe(false);
  });
}

it.each(["zh","en"] as const)("uses current language for both manual download failures in %s",async lang=>{
  setLang(lang==="zh"?"en":"zh");
  let fail!:()=>void;
  const request={...info,downloadUrl:info.url+"/file"};
  const open=vi.mocked(api.openPath).mockImplementationOnce(()=>new Promise((_,reject)=>{fail=()=>reject(new Error("offline"));}))
    .mockRejectedValueOnce(new Error("offline"));
  const scene=()=> <ShellFooter updateInfo={request} busyRef={{current:false}}/>;
  const view=render(scene());
  fireEvent.click(screen.getByRole("button",{name:t().versionDownload+" v"+info.version}));
  setLang(lang);view.rerender(scene());
  await act(async()=>fail());
  expect(open.mock.calls).toEqual([[request.downloadUrl],[request.url]]);
  expect(getToasts().at(-1)?.message).toBe(t().versionDownloadOpenFailed);
});

it.each(["zh", "en"] as const)("explains manual updates before explicit navigation in %s", async lang => {
  setLang(lang);
  const L = t();
  const reasons = {
    type: L.updateManualOnlyType,
    rate_limited: L.versionRateLimited,
    elevated: L.updateReopenNormally,
    registration: L.updateOriginalInstall,
    environment: L.updateManualOnlyEnvironment,
    assets: L.updateAssetsUnavailable,
  };
  const view = render(<ShellFooter updateInfo={null} />);
  for (const reason of Object.keys(reasons) as Array<keyof typeof reasons>) {
    view.rerender(<ShellFooter updateInfo={{ ...info, installInApp: false, manualReason: reason }} />);
    const button = screen.getByRole("button", { name: L.versionDownload + " v" + info.version });
    expect(button.getAttribute("aria-description")).toBe(reasons[reason]);
    expect(button.title).toBe(reasons[reason]);
  }
  expect(api.openPath).not.toHaveBeenCalled();
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: L.versionDownload + " v" + info.version })); });
  expect(api.openPath).toHaveBeenCalledExactlyOnceWith(info.url);
});

it.each(["zh", "en"] as const)("keeps plugin check errors private and actionable in %s", async lang => {
  setLang(lang);
  const logger = vi.spyOn(console, "error").mockImplementation(() => {});
  try {
    const { confirm, opener } = await begin();
    vi.mocked(check).mockRejectedValueOnce(new Error("internal plugin detail"));
    await confirm();
    expect(logger.mock.calls.flat().map(String).join(" ")).not.toContain("internal plugin detail");
    expect(getToasts().at(-1)?.detail).toBe(t().versionCheckFailed);
    expect(document.activeElement).toBe(opener);
    expect(api.downloadVerifiedUpdate).not.toHaveBeenCalled();
  } finally { logger.mockRestore(); }
});

for (const lang of ["zh","en"] as const) {
  it.each(["changed","missing","native","assets"])("retires stale update actions in "+lang+" (%s)", async mode=>{
    setLang(lang);
    const close = vi.fn(async()=>{});
    vi.mocked(check).mockResolvedValueOnce(mode==="missing"?null:{
      version:mode==="changed"?"2.0.1":info.version,rid:17,close
    } as unknown as Metadata);
    vi.mocked(api.downloadVerifiedUpdate).mockRejectedValueOnce(mode==="assets"?"update:assets":"update:version_changed");
    const recheck = vi.fn();
    const {confirm,manual,opener,show}=await begin(recheck);
    await confirm();
    expect(manual.isConnected).toBe(false);
    expect(opener.isConnected).toBe(false);
    expect(api.openPath).not.toHaveBeenCalled();
    expect(close).toHaveBeenCalledTimes(mode==="missing"?0:1);
    expect(document.activeElement).toBe(screen.getByRole("button",{name:t().versionCheck}));
    fireEvent.click(screen.getByRole("button",{name:t().versionCheck}));
    expect(recheck).toHaveBeenCalledOnce();
    expect(api.openPath).not.toHaveBeenCalled();
    show(false,{...info,version:"2.0.2"});
    expect(screen.getByText(t().versionInstall+" v2.0.2")).toBeTruthy();
  });
}
it("does not recommend waiting or a manual install after an interrupted writer", async()=>{
  const {confirm}=await begin();
  vi.mocked(check).mockResolvedValueOnce({rid:7,version:info.version,close:vi.fn(async()=>{})} as unknown as Metadata);
  vi.mocked(api.downloadVerifiedUpdate).mockRejectedValueOnce("cleanup:interrupted");
  await confirm();
  expect(getToasts().at(-1)?.message).toBe(t().writerInterrupted);
});

for (const lang of ["zh","en"] as const) {
  it.each(["same","new","empty","failed"])("freezes old links during a refresh in "+lang+" (%s)", async mode => {
    setLang(lang);
    const busyRef={current:false};
    const page=(data:typeof info|null,pending:boolean)=><><ConfirmHost/>
      <ShellFooter updateInfo={data} busyRef={busyRef} checkingUpdate={pending}/></>;
    const view=render(page(info,true));
    const L=t();
    for(const label of [L.versionDownload,L.versionInstall]){
      await act(async()=>fireEvent.click(screen.getByRole("button",{name:label+" v"+info.version})));
    }
    expect(api.openPath).not.toHaveBeenCalled();
    expect(api.onlineUpdateSupported).not.toHaveBeenCalled();
    expect(getConfirm()).toBeNull();
    const next=mode==="empty"?null:mode==="failed"?info:{...info,version:mode==="new"?"2.1.0":info.version};
    view.rerender(page(next,false));
    if(next) {
      const opener=screen.getByRole("button",{name:L.versionInstall+" v"+next.version});
      await act(async()=>fireEvent.click(opener));
      expect(getConfirm()).toBeTruthy();
    }else expect(screen.queryByText(L.versionDownload+" v"+info.version)).toBeNull();
  });
  it.each(["new","empty","away","blocked"])("keeps focus after a retry in "+lang+" (%s)",async mode=>{
    setLang(lang);
    vi.mocked(check).mockResolvedValueOnce(null);
    const {confirm,show,other}=await begin();
    await confirm();
    const recheck=screen.getByRole("button",{name:t().versionCheck});
    expect(document.activeElement).toBe(recheck);
    fireEvent.click(recheck);
    if(mode==="away")other.focus();
    show(mode==="blocked", mode==="empty"?null:{...info,version:"2.0.2"});
    expect(document.activeElement).toBe(mode==="away"?other:mode==="empty"?recheck:screen.getByRole("button",{
      name:(mode==="blocked"?t().versionDownload:t().versionInstall)+" v2.0.2"
    }));
  });
}

it("waits for the new action to become usable before handing back focus",async()=>{
  vi.mocked(check).mockResolvedValueOnce(null);
  const {confirm,show}=await begin();
  await confirm();
  fireEvent.click(screen.getByRole("button",{name:t().versionCheck}));
  const next={...info,version:"2.0.3"};
  show(false,next,true);
  show(false,next,false);
  expect(document.activeElement).toBe(screen.getByRole("button",{name:t().versionInstall+" v2.0.3"}));
});

for (const lang of ["zh", "en"] as const) {
  it.each(["install", "manual", "away", "pending"])(
    "restores the live update action after the window decision in " + lang + " (%s)", async mode => {
      setLang(lang);
      vi.mocked(check).mockResolvedValueOnce(null);
      const { confirm, show, other } = await begin();
      await confirm();
      const retry = screen.getByRole("button", { name: t().versionCheck });
      fireEvent.click(retry);
      if (mode === "away") other.focus();
      render(<CloseChoiceHost />);
      act(() => { void requestCloseChoice(); });
      try {
        const active = document.activeElement;
        const next = { ...info, version: "2.1.1", installInApp: mode !== "manual" };
        show(false, next, mode === "pending");
        expect(document.activeElement).toBe(active);
        fireEvent.keyDown(window, { key: "Escape" });
        if (mode === "pending") show(false, next, false);
        const name = (mode === "manual" ? t().versionDownload : t().versionInstall) + " v" + next.version;
        expect(document.activeElement).toBe(mode === "away" ? other : screen.getByRole("button", { name }));
        expect(api.openPath).not.toHaveBeenCalled();
      } finally { act(() => settleCloseChoice("cancel")); }
    },
  );
}

it("retires a pending manual download fallback when a new check starts", async () => {
  const old = { ...info, downloadUrl: info.url + "/old" };
  const next = { ...info, version: "2.2.0", downloadUrl: info.url + "/new" };
  let fail!: () => void;
  const open = vi.mocked(api.openPath).mockImplementationOnce(() =>
    new Promise((_, reject) => { fail = () => reject(new Error("offline")); }));
  const view = render(<ShellFooter updateInfo={old} />);
  fireEvent.click(screen.getByRole("button", { name: t().versionDownload + " v" + old.version }));
  view.rerender(<ShellFooter updateInfo={old} checkingUpdate />);
  await act(async () => fail());
  expect(open.mock.calls).toEqual([[old.downloadUrl]]);
  expect(getToasts()).toHaveLength(0);
  view.rerender(<ShellFooter updateInfo={next} />);
  fireEvent.click(screen.getByRole("button", { name: t().versionDownload + " v" + next.version }));
  expect(open.mock.calls).toEqual([[old.downloadUrl], [next.downloadUrl]]);
});
