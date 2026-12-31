// @vitest-environment jsdom
// More-page information architecture: five groups and a labelled search.
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useRef, useState } from "react";
import { checkUpdateNow, useUpdateActions } from "../hooks/useAppBoot";
import type { UpdateInfo } from "../lib/updateCheck";
import { ShellFooter } from "../components/ShellChrome";
import { MorePage, type MorePageHandle } from "../components/MorePage";
import { Sidebar } from "../components/Shell";
import { ConfirmHost } from "../components/ui/ConfirmHost";
import { useMoreRestore } from "../hooks/useMoreRestore";
import { t,setLang } from "../i18n";
import { requestBackupSession } from "../lib/backupSessionNavigation";
import { api } from "../lib/api";
import { getConfirm, settleConfirm } from "../lib/confirm";

vi.mock("../lib/api", () => ({
  api: {
    openPath: vi.fn().mockResolvedValue(undefined),
    checkGithubLatest: vi.fn(),
    onlineUpdateSupported: vi.fn(async () => true),
    rebootGateStatus: vi.fn().mockResolvedValue("clear"),
    backupSessions: vi.fn().mockResolvedValue([]),
    history: vi.fn().mockResolvedValue([]),
    previewRestore: vi.fn(),
    cancelRestorePreview: vi.fn(async () => true),
    closeBackupMembers: vi.fn(async()=>{}),
    listBackupMembers: vi.fn(),
    retrieveBackupFile: vi.fn(),
    cancelCopy: vi.fn(async()=>true),
    deleteBackupSession: vi.fn(),
    restoreSessionByName: vi.fn(),
    cancelRestore: vi.fn(),
    listLocalDrives: vi.fn(async () => []),
    junctionLedger: vi.fn(async () => ({ entries: [], omitted: 0, degraded_roots: [] })),
    regenerableLayouts: vi.fn(async () => ({ items: [], omitted: 0, degraded_roots: [] })),
    spaceTriage: vi.fn(),
    migrateStatus: vi.fn(async () => "idle"),
  },
}));

const props = {
  selected: null,
  monitoring: false,
  monitorDiff: null,
  lastReport: null,
  closeMode: null,
  onCloseModeChange: vi.fn(),
  onIgnorePublisher: vi.fn(),
  onToggleMonitor: vi.fn(),
  onMonitorToCleanup: vi.fn(),
  onDismissMonitor: vi.fn(),
  onExportReport: vi.fn(),
  onError: vi.fn(),
  onCheckUpdate: vi.fn(),
  onGoSoftware: vi.fn(),
};

beforeEach(() => {
  localStorage.clear();
  vi.mocked(api.backupSessions).mockReset().mockResolvedValue([]);
  vi.mocked(api.previewRestore).mockReset();
  vi.mocked(api.deleteBackupSession).mockReset();
  vi.mocked(api.restoreSessionByName).mockReset();
  vi.mocked(api.cancelRestore).mockReset();
});
afterEach(() => { settleConfirm(false); cleanup(); vi.clearAllMocks(); setLang("zh"); });

function Toolbox({ visible = true, sidebar = false }: { visible?: boolean; sidebar?: boolean }) {
  const restore = useMoreRestore(props.onError);
  const more = useRef<MorePageHandle>(null);
  return <>
    <ConfirmHost />
    {sidebar && <Sidebar nav="more" onNav={() => more.current?.returnToRoot()} collapsed={false} />}
    {visible && <MorePage {...props} ref={more} restore={restore} />}
  </>;
}

function mountMore(records = true) {
  const view = render(<Toolbox />);
  if (records) fireEvent.click(screen.getByRole("button", { name: t().toolGroupRecords }));
  return view;
}

it("keeps the selected backup during a failed open and retry of another folder",async()=>{
  const first={...vaultSession("alpha"),folder:"C:\\Vault\\alpha"};
  const second={...vaultSession("bravo"),folder:"C:\\Vault\\bravo"};
  vi.mocked(api.backupSessions).mockResolvedValueOnce([first,second]);
  vi.mocked(api.previewRestore).mockImplementation(async name=>vaultPreview(name));
  vi.mocked(api.openPath).mockRejectedValueOnce("open_path:not_found").mockResolvedValueOnce(undefined);
  const retire=vi.fn();
  props.onError.mockReturnValueOnce(retire);
  mountMore();
  fireEvent.click(screen.getByText(t().restore).closest("button")!);
  const radios=await screen.findAllByRole("radio");
  await waitFor(()=>expect(api.previewRestore).toHaveBeenCalled());
  const check=()=>{
    expect(radios).toHaveLength(2);
    expect.soft(radios[0]).toHaveProperty("checked",true);
    expect.soft(radios[1]).toHaveProperty("checked",false);
    expect.soft(vi.mocked(api.previewRestore).mock.calls.map(([name])=>name)).toEqual(["alpha"]);
  };
  check();
  const buttons=screen.getAllByRole("button",{name:new RegExp(t().restoreOpenFolder)});
  expect(buttons).toHaveLength(2);
  fireEvent.click(buttons[1]!);
  await waitFor(()=>expect(props.onError).toHaveBeenCalledOnce());
  check();
  fireEvent.click(buttons[1]!);
  await waitFor(()=>expect(retire).toHaveBeenCalledOnce());
  check();
  expect(vi.mocked(api.openPath).mock.calls).toEqual([[second.folder],[second.folder]]);
  expect(api.restoreSessionByName).not.toHaveBeenCalled();
  expect(api.deleteBackupSession).not.toHaveBeenCalled();
});

it("retires the backup open failure on retry for a folder without metadata",async()=>{
  const name="1700000000_npm-globals_1";
  const folder="C:\\ProgramData\\Remova\\Backup\\"+name;
  vi.mocked(api.backupSessions).mockResolvedValueOnce([{name,folder,status:"missing_metadata",
    size_kb:null,sealed:false,created_at:"1700000000"}]);
  vi.mocked(api.openPath).mockRejectedValueOnce("open_path:not_found").mockResolvedValueOnce(undefined);
  const retire=vi.fn();
  props.onError.mockReturnValueOnce(retire);
  mountMore();
  fireEvent.click(screen.getByText(t().restore).closest("button")!);
  const open=await screen.findByRole("button",{name:new RegExp(t().restoreOpenFolder)});
  fireEvent.click(open);
  await waitFor(()=>expect(props.onError).toHaveBeenCalledOnce());
  expect(props.onError.mock.calls[0]![0]).toContain(t().restoreOpenFolderFailed);
  fireEvent.click(open);
  await waitFor(()=>expect(retire).toHaveBeenCalledOnce());
  expect(api.openPath).toHaveBeenCalledTimes(2);
  expect(vi.mocked(api.openPath).mock.calls).toEqual([[folder],[folder]]);
  expect(api.restoreSessionByName).not.toHaveBeenCalled();
});

it("groups the toolbox into the new sections and offers a search", async () => {
  mountMore(false);
  const L = t();
  expect(screen.getByLabelText(L.moreSearchTools)).toBeTruthy();
  expect(screen.getByPlaceholderText(L.moreSearchToolsHint)).toBeTruthy();
  const tabs = within(screen.getByRole("group", { name: L.toolboxTitle })).getAllByRole("button");
  expect(tabs.map(button => button.textContent)).toEqual([
    L.toolGroupApps, L.toolGroupSpace, L.toolGroupSystem, L.toolGroupDev, L.toolGroupRecords,
  ]);
  expect(screen.getByRole("button", {name: L.monitorInstall})).toBeTruthy();
  expect(screen.queryByRole("button", { name: L.versionCheck })).toBeNull();
  fireEvent.click(tabs[1]!);
  expect(screen.getByText(L.spaceRegen)).toBeTruthy();
  fireEvent.click(tabs[2]!);
  expect(screen.getByText(L.firewallTitle)).toBeTruthy();
  fireEvent.click(tabs[3]!);
  expect(screen.getByText(L.toolboxCli)).toBeTruthy();
  fireEvent.click(tabs[4]!);
  expect(screen.getByRole("button", { name: L.restore })).toHaveProperty("dataset", expect.objectContaining({ primary: "true" }));
  expect(screen.getByRole("button", { name: L.history })).toHaveProperty("dataset", expect.objectContaining({ quick: "true" }));
  expect(screen.getByRole("button", { name: L.versionCheck })).toBeTruthy();
});


it("coalesces a reboot check between tools and storage until an actual write",async()=>{
  const {watchPendingWrite}=await import("../lib/pendingSources");
  let finish!:()=>void;
  const read=vi.mocked(api.rebootGateStatus).mockReturnValueOnce(new Promise<string>(ok=>{finish=()=>ok("clear");})).mockResolvedValue("pending");
  function Page({area}:{area:"more"|"space"}) {
    const restore=useMoreRestore(props.onError);
    return <MorePage key={area} {...props} area={area} restore={restore}/>;
  }
  const view=render(<Page area="more"/>);
  view.rerender(<Page area="space"/>);
  view.rerender(<Page area="more"/>);
  expect(read).toHaveBeenCalledOnce();
  await act(async()=>{await watchPendingWrite("run_official_uninstall",Promise.resolve());});
  await act(async()=>finish());
  expect(read).toHaveBeenCalledTimes(2);
  expect(screen.getByText(t().rebootGatePending)).toBeTruthy();
  read.mockResolvedValue("clear");
});


it.each(["history", "remove_npm_globals", "delete_firewall_rules", "cleanup_broken_install"].flatMap(command =>
  ["late","settled","named"].map(timing=>({command,timing}))))("refreshes an open backup inventory after $command ($timing)", async ({command,timing})=>{
  const {notifyHistoryChanged}=await import("../lib/historyRevision");
  let finish!:()=>void;
  const requested=vaultSession("specified"), newest=vaultSession("added");
  const list = vi.mocked(api.backupSessions).mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve(timing==="named"?[requested]:[]);
  })).mockResolvedValue([newest,requested]);
  vi.mocked(api.previewRestore).mockImplementation(async name=>vaultPreview(name));
  mountMore();
  if (timing==="named") await act(async()=>requestBackupSession(requested.name));
  else fireEvent.click(screen.getByText(t().restore).closest("button")!);
  await waitFor(()=>expect(list).toHaveBeenCalledOnce());
  if(timing!=="late")await act(async()=>finish());
  const {watchPendingWrite}=await import("../lib/pendingSources");
  await act(async()=>{
    if (command==="history") notifyHistoryChanged();
    else {
      const operation = timing==="late" ? Promise.reject(Error("after export")) : Promise.resolve();
      await watchPendingWrite(command,operation).catch(()=>{});
    }
  });
  if(timing==="late")await act(async()=>finish());
  expect(list).toHaveBeenCalledTimes(2);
  expect(screen.getByText(newest.name)).toBeTruthy();
  expect(screen.queryByText(t().restoreNoSessions)).toBeNull();
  if(timing==="named") expect(vi.mocked(api.previewRestore).mock.calls.every(args=>args[0]===requested.name)).toBe(true);
  expect(api.restoreSessionByName).not.toHaveBeenCalled();
});

it("reuses an outstanding history read across tabs until explicitly refreshed",async()=>{
  const L=t();
  function Records(){
    const restore=useMoreRestore(props.onError);
    return <MorePage {...props} restore={restore} area="records"/>;
  }
  let complete!:()=>void;
  const promise=new Promise<[]>((resolve)=>{complete=()=>resolve([]);});
  const read=vi.mocked(api.history).mockReturnValue(promise);
  render(<Records/>);
  for(let i=0;i<3;i++){
    fireEvent.click(screen.getByRole("button",{name:L.batchHistory}));
    fireEvent.click(screen.getByRole("button",{name:L.history}));
  }
  await act(async()=>complete());
  expect(read).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button",{name:L.manageReload}));
  await waitFor(()=>expect(read).toHaveBeenCalledTimes(2));
});


it.each(["missing", "failed", "returns"] as const)("preserves a named restore target through a %s read",async kind=>{
  const a=vaultSession("alpha"), b=vaultSession("bravo");
  const read=vi.mocked(api.backupSessions);
  if(kind==="failed") read.mockRejectedValueOnce(Error("unavailable"));
  else read.mockResolvedValueOnce([a]);
  read.mockResolvedValueOnce(kind==="missing" ? [a] : [a,b]);
  vi.mocked(api.previewRestore).mockImplementation(async name=>vaultPreview(name));
  mountMore();
  await act(async()=>{requestBackupSession(b.name);});
  expect(api.previewRestore).not.toHaveBeenCalled();
  await act(async()=>{fireEvent.click(await screen.findByRole("button",{name:t().manageReload}));});
  expect(read).toHaveBeenCalledTimes(2);
  expect(vi.mocked(api.previewRestore).mock.calls.map(([name])=>name)).toEqual(kind==="missing"?[]:[b.name]);
  expect(api.restoreSessionByName).not.toHaveBeenCalled();
});

it.each([
  ["success",false], ["failure",false], ["success",true], ["failure",true],
] as const)("abandons a slow restore list after closing, %s named=%s",async (completing,named)=>{
  const onError=vi.fn();
  function Page({open}:{open:boolean}){
    const restore=useMoreRestore(onError);
    return open?<MorePage {...props} onError={onError} area="records" restore={restore}/>:null;
  }
  let finish!:()=>void;
  vi.mocked(api.backupSessions).mockImplementationOnce(()=>new Promise((ok,fail)=>{
    finish=()=>completing==="success"?ok([vaultSession("old")]):fail(Error("obsolete"));
  }));
  vi.mocked(api.previewRestore).mockImplementation(async name=>vaultPreview(name));
  const view=render(<Page open/>);
  if (named) await act(async () => { requestBackupSession("old"); });
  else fireEvent.click(screen.getByRole("button",{name:t().restore}));
  await waitFor(()=>expect(api.backupSessions).toHaveBeenCalledOnce());
  fireEvent.click(screen.getByRole("button",{name:t().history}));
  view.rerender(<Page open={false}/>);
  view.rerender(<Page open/>);
  await act(async()=>finish());
  await screen.findByRole("heading",{name:t().historyTotal(0)});
  expect(screen.getByRole("button",{name:t().history}).getAttribute("aria-pressed")).toBe("true");
  expect(api.previewRestore).not.toHaveBeenCalled();
  expect(onError).not.toHaveBeenCalled();
  expect(api.restoreSessionByName).not.toHaveBeenCalled();
});

it.each(["more","space"] as const)("keeps restart status live in %s",async area=>{
  const { watchPendingWrite }=await import("../lib/pendingSources");
  function Page(){
    const restore=useMoreRestore(props.onError);
    return <MorePage {...props} restore={restore} area={area}/>;
  }
  const read=vi.mocked(api.rebootGateStatus);
  read.mockResolvedValueOnce("clear").mockResolvedValueOnce("pending").mockResolvedValueOnce("clear");
  render(<Page/>);
  await waitFor(()=>expect(read).toHaveBeenCalledOnce());
  await act(async()=>{await watchPendingWrite("run_official_uninstall", Promise.resolve());});
  expect(await screen.findByText(t().rebootGatePending)).toBeTruthy();
  const { notifyHistoryChanged }=await import("../lib/historyRevision");
  await act(async()=>notifyHistoryChanged());
  await waitFor(()=>expect(screen.queryByText(t().rebootGatePending)).toBeNull());
  expect(read).toHaveBeenCalledTimes(3);
  read.mockReset().mockResolvedValue("clear");
});

it.each(["records", "more"] as const)("keeps an idle restore panel in its original area (%s)", async first => {
  function Area({area}:{area:"records"|"more"}) {
    const restore = useMoreRestore(props.onError);
    return <MorePage {...props} area={area} key={area} restore={restore}/>;
  }
  const L=t();
  const view=render(<Area area={first}/>);
  if (first==="more") fireEvent.click(screen.getByRole("button",{name:L.toolGroupRecords}));
  fireEvent.click(screen.getByRole("button",{name:L.restore}));
  await waitFor(()=>expect(api.backupSessions).toHaveBeenCalledOnce());
  view.rerender(<Area area={first==="records"?"more":"records"}/>);
  if (first==="records") expect(screen.getByLabelText(L.moreSearchTools).closest("details")?.open).toBe(true);
  else {
    expect(screen.getByRole("button", {name:L.history}).getAttribute("aria-pressed")).toBe("true");
    expect(await screen.findByRole("heading",{name:L.historyTotal(0)})).toBeTruthy();
  }
  expect(api.backupSessions).toHaveBeenCalledOnce();
  expect(api.restoreSessionByName).not.toHaveBeenCalled();
});

it("returns to the tool catalog when the selected toolbox entry is clicked", async () => {
  const L = t();
  render(<Toolbox sidebar />);
  const toolbox = screen.getByRole("button", { name: L.navMore });
  const search = screen.getByLabelText(L.moreSearchTools);
  fireEvent.change(search, { target: { value: L.history } });
  const history = screen.getByRole("button", { name: L.history });
  history.focus();
  fireEvent.click(history);
  const panel = screen.getByRole("region", { name: L.toolboxTitle });
  expect(await within(panel).findByRole("heading", { name: L.historyTitle })).toBeTruthy();
  fireEvent.click(toolbox);
  expect(within(panel).queryByRole("heading", { name: L.historyTitle })).toBeNull();
  expect(screen.getByLabelText(L.moreSearchTools)).toHaveProperty("value", L.history);
  expect(document.activeElement).toBe(history);
});

it("returns from a migration candidate to the open disk check before the toolbox", async () => {
  const L = t();
  const path = "C:\\Apps\\Editor";
  vi.mocked(api.spaceTriage).mockResolvedValue({
    entries: [{ path, class: "migrate_candidate", reason: "large_app_under_program_files", size_kb: 800000, size_capped: false }],
    truncated: false,
  });
  render(<Toolbox sidebar />);
  fireEvent.click(screen.getByRole("button", { name: L.toolGroupSpace }));
  fireEvent.click(screen.getByRole("button", { name: L.diskOverviewTitle }));
  fireEvent.click(await screen.findByRole("tab", { name: L.diskOverviewTabCleanup }));
  const candidateName = `${L.triageActionMigrate}: ${path}`;
  fireEvent.click(await screen.findByRole("button", { name: candidateName }));
  const panel = screen.getByRole("region", { name: L.toolboxTitle });
  expect(within(panel).getByRole("heading", { name: L.toolboxMigrate })).toBeTruthy();
  fireEvent.click(within(panel).getByRole("button", { name: L.navBack }));
  expect(screen.getByRole("tab", { name: L.diskOverviewTabCleanup })).toHaveProperty("ariaSelected", "true");
  expect(screen.getByRole("button", { name: candidateName })).toBeTruthy();
  expect(api.spaceTriage).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button", { name: L.navMore }));
  expect(screen.queryByRole("tab", { name: L.diskOverviewTabCleanup })).toBeNull();
  expect(screen.getByRole("button", { name: L.diskOverviewTitle })).toBeTruthy();
});

it("searching hides non-matching cards, reports the count and can be cleared", async () => {
  mountMore();
  const L = t();
  const search = screen.getByLabelText(L.moreSearchTools);
  fireEvent.change(search, { target: { value: L.firewallTitle } });
  expect(screen.getByText(L.firewallTitle)).toBeTruthy();
  expect(screen.queryByText(L.toolGroupSpace)).toBeNull();
  expect(screen.queryByText(L.restore)).toBeNull();
  expect(screen.getByRole("status").textContent).toBe(L.moreSearchResults(1));
  // Clearing restores the selected category and its navigation.
  fireEvent.click(screen.getByRole("button", { name: L.moreSearchClear }));
  expect(screen.getByText(L.toolGroupSpace)).toBeTruthy();
  expect(screen.getByText(L.restore)).toBeTruthy();
  expect(screen.queryByRole("status")).toBeNull();
});

it("shows an explicit empty state when nothing matches", async () => {
  mountMore();
  const L = t();
  fireEvent.change(screen.getByLabelText(L.moreSearchTools), {
    target: { value: "no-such-tool-xyz" },
  });
  expect(screen.getByText(L.moreSearchEmpty)).toBeTruthy();
  expect(screen.getByRole("status").textContent).toBe(L.moreSearchResults(0));
  // Escape clears the query as well.
  fireEvent.keyDown(screen.getByLabelText(L.moreSearchTools), { key: "Escape" });
  expect(screen.queryByText(L.moreSearchEmpty)).toBeNull();
  expect(screen.getByText(L.restore)).toBeTruthy();
});

it("opens a focused tool and keeps the filtered directory available", async () => {
  mountMore();
  const L = t();
  const search = screen.getByRole("textbox", { name: L.moreSearchTools });
  fireEvent.change(search, { target: { value: L.history } });
  const opener = screen.getByRole("button", { name: L.history });
  opener.focus();
  fireEvent.click(opener);
  const browse = screen.getByText(L.moreBrowseTools);
  const catalog = browse.closest("details")!;
  expect(catalog.open).toBe(false);
  fireEvent.click(browse);
  expect(catalog.open).toBe(true);
  expect(search).toHaveProperty("value", L.history);
  fireEvent.click(within(screen.getByRole("region", { name: L.toolboxTitle })).getByRole("button", { name: L.navBack }));
  expect(catalog.open).toBe(true);
  expect(document.activeElement).toBe(opener);
});

it.each(["history", "restore", "monitorInstall"] as const)("returns keyboard focus after leaving the %s tool", async title => {
  mountMore(title !== "monitorInstall");
  const L = t();
  const opener = screen.getByText(L[title]).closest("button")!;
  opener.focus();
  fireEvent.click(opener);
  const panel = screen.getByRole("region", { name: L.toolboxTitle });
  expect(document.activeElement).toBe(panel);
  const close = await within(panel).findByRole("button", { name: L.navBack });
  close.focus();
  fireEvent.click(close);
  expect(document.activeElement).toBe(opener);
});

it("focuses tool search after closing restore opened from another page", async () => {
  mountMore();
  const L = t();
  await act(async () => { requestBackupSession("other-page-backup"); });
  const panel = screen.getByRole("region", { name: L.toolboxTitle });
  const close = within(panel).getByRole("button", { name: L.navBack });
  close.focus();
  fireEvent.click(close);
  expect(document.activeElement).toBe(screen.getByLabelText(L.moreSearchTools));
});

const vaultSession = (name: string) => ({ name, size_kb: 2, created_at: "", sealed: true, status: "pending_verification" as const });
const vaultPreview = (name: string) => ({ name, review_version: "preview", files: 1, registry: 0, path_entries: 0, existing: 0, unavailable: 0, entries: [] });

it.each(["settled", "pending"])("retires the history read on a direct catalog switch (%s)", async mode => {
  const {useAppCoreState} = await import("../hooks/useAppCoreState");
  function RecordsView() {
    const core = useAppCoreState();
    const restore = useMoreRestore(core.setError);
    return <><output data-testid="global-error">{core.error}</output><MorePage {...props} onError={core.setError} restore={restore} /></>;
  }
  let reject!: () => void;
  vi.mocked(api.history).mockImplementationOnce(() => new Promise((_, fail) => {reject = () => fail(new Error("lost history"));}));
  const L=t();
  render(<RecordsView/>);
  fireEvent.click(screen.getByRole("button",{name:L.toolGroupRecords}));
  fireEvent.click(screen.getByText(L.history).closest("button")!);
  await waitFor(()=>expect(api.history).toHaveBeenCalled());
  if(mode==="settled"){
    await act(async()=>reject());
    expect(screen.getByTestId("global-error").textContent).toContain("lost history");
  }
  fireEvent.click(screen.getByText(L.moreBrowseTools));
  fireEvent.click(screen.getByText(L.restore).closest("button")!);
  await waitFor(()=>expect(api.backupSessions).toHaveBeenCalled());
  if(mode==="pending") await act(async()=>reject());
  expect(screen.getByTestId("global-error").textContent).toBe("");
});

it("keeps a late inventory failure on the inactive restore view", async () => {
  const L = t();
  const name = "deleted-session";
  let reject!: () => void;
  vi.mocked(api.backupSessions).mockResolvedValueOnce([vaultSession(name)])
    .mockImplementationOnce(() => new Promise((_,fail) => { reject=()=>fail(new Error("lost inventory")); }));
  vi.mocked(api.previewRestore).mockResolvedValue(vaultPreview(name));
  vi.mocked(api.deleteBackupSession).mockResolvedValue(undefined);
  const page=mountMore();
  fireEvent.click(screen.getByText(L.restore).closest("button")!);
  fireEvent.click(await screen.findByRole("button",{name:L.deleteSession+": "+name+" · —"}));
  await screen.findByRole("dialog",{name:L.deleteSession});
  await act(async()=>settleConfirm(true));
  await waitFor(()=>expect(api.backupSessions).toHaveBeenCalledTimes(2));
  page.rerender(<Toolbox visible={false}/>);
  await act(async()=>reject());
  expect(api.deleteBackupSession).toHaveBeenCalledOnce();
  expect(props.onError).not.toHaveBeenCalled();
  page.rerender(<Toolbox/>);
  fireEvent.click(await screen.findByRole("button", {name:L.manageReload}));
  await waitFor(() => expect(api.backupSessions).toHaveBeenCalledTimes(3));
  expect(api.deleteBackupSession).toHaveBeenCalledOnce();
});

it.each(["history", "other-page"] as const)("discards a fresh restore confirmation after leaving for %s", async (destination) => {
  const L = t();
  const name = "pending-confirmation";
  let complete!: () => void;
  vi.mocked(api.backupSessions).mockResolvedValue([vaultSession(name)]);
  vi.mocked(api.previewRestore).mockResolvedValueOnce(vaultPreview(name))
    .mockImplementationOnce(() => new Promise(resolve => { complete = () => resolve(vaultPreview(name)); }));
  const page = mountMore();
  fireEvent.click(screen.getByText(L.restore).closest("button")!);
  const restore = await screen.findByRole("button", { name: L.restoreRun });
  await waitFor(() => expect(restore).toHaveProperty("disabled", false));
  fireEvent.click(restore);
  await waitFor(() => expect(api.previewRestore).toHaveBeenCalledTimes(2));
  const operation = vi.mocked(api.previewRestore).mock.calls[1]![1];
  if (destination === "history") {
    fireEvent.click(screen.getByText(L.moreBrowseTools));
    fireEvent.click(screen.getByText(L.history).closest("button")!);
  }
  else page.rerender(<Toolbox visible={false} />);
  await waitFor(() => expect(api.cancelRestorePreview).toHaveBeenCalledWith(operation));
  await act(async () => complete());
  expect(screen.queryByRole("dialog", { name: L.restore })).toBeNull();
  expect(api.restoreSessionByName).not.toHaveBeenCalled();
});

it("removes a deleted backup immediately and offers reload when the inventory read fails", async () => {
  const L = t();
  const name = "deleted-backup";
  vi.mocked(api.backupSessions).mockResolvedValueOnce([vaultSession(name)])
    .mockRejectedValueOnce(new Error("inventory read failed"));
  vi.mocked(api.previewRestore).mockResolvedValue(vaultPreview(name));
  vi.mocked(api.deleteBackupSession).mockResolvedValue(undefined);
  mountMore();
  fireEvent.click(screen.getByText(L.restore).closest("button")!);
  fireEvent.click(await screen.findByRole("button", { name: L.deleteSession + ": " + name + " · —" }));
  await screen.findByRole("dialog", { name: L.deleteSession });
  await act(async () => settleConfirm(true));
  const reload = await screen.findByRole("button", { name: L.manageReload });
  expect(screen.queryByRole("radio", { name: new RegExp(name) })).toBeNull();
  fireEvent.click(reload);
  await waitFor(() => expect(api.backupSessions).toHaveBeenCalledTimes(3));
  await waitFor(() => expect(screen.queryByRole("button", { name: L.manageReload })).toBeNull());
});

it.each(["Escape", "Cancel"] as const)("restores focus after dismissing restore confirmation with %s", async (method) => {
  const L = t();
  const name = "backup-for-restore";
  vi.mocked(api.backupSessions).mockResolvedValue([vaultSession(name)]);
  vi.mocked(api.previewRestore).mockResolvedValue(vaultPreview(name));
  mountMore();
  fireEvent.click(screen.getByText(L.restore).closest("button")!);
  const opener = await screen.findByRole("button", { name: L.restoreRun });
  await waitFor(() => expect(opener).toHaveProperty("disabled", false));
  opener.focus();
  fireEvent.click(opener);
  const dialog = await screen.findByRole("dialog", { name: L.restore });
  if (method === "Escape") fireEvent.keyDown(dialog, { key: "Escape" });
  else fireEvent.click(within(dialog).getByRole("button", { name: L.cancel }));
  await waitFor(() => expect(document.activeElement).toBe(opener));
  expect(api.restoreSessionByName).not.toHaveBeenCalled();
});

it.each(["neighbor", "empty", "failed", "moved"] as const)("returns keyboard focus after deleting a backup (%s)", async (outcome) => {
  const L = t();
  const name = "backup-to-delete";
  const next = "backup-next";
  const sessions = [vaultSession(name), ...(outcome === "empty" ? [] : [vaultSession(next)])];
  vi.mocked(api.backupSessions).mockResolvedValueOnce(sessions).mockResolvedValue(sessions.slice(1));
  vi.mocked(api.previewRestore).mockImplementation(async (session) => vaultPreview(session));
  let finish!: () => void;
  vi.mocked(api.deleteBackupSession).mockImplementation(() => new Promise<void>((resolve, reject) => {
    finish = () => outcome === "failed" ? reject(new Error("Denied")) : resolve();
  }));
  mountMore();
  fireEvent.click(screen.getByText(L.restore).closest("button")!);
  const opener = await screen.findByRole("button", { name: L.deleteSession + ": " + name + " · —" });
  opener.focus();
  fireEvent.click(opener);
  await screen.findByRole("dialog", { name: L.deleteSession });
  await act(async () => settleConfirm(true));
  await waitFor(() => expect(api.deleteBackupSession).toHaveBeenCalledWith(name, "verified", "preview"));
  const search = screen.getByLabelText(L.moreSearchTools);
  if (outcome === "moved") search.focus();
  await act(async () => finish());
  const focusTarget = outcome === "failed" ? opener
    : outcome === "moved" ? search
    : outcome === "empty" ? screen.getByText(L.safetyVaultTitle)
    : screen.getByRole("radio", { name: new RegExp(next) });
  expect(document.activeElement).toBe(focusTarget);
});

it.each(["partial", "failure", "cancel", "cancel before writes"] as const)("keeps a %s restore result across navigation", async outcome => {
  const name = "backup-for-restore";
  const L = t();
  vi.mocked(api.backupSessions).mockResolvedValueOnce([{ name, size_kb: 2, created_at: "", sealed: true, status: "verified" }]);
  vi.mocked(api.previewRestore).mockResolvedValue({ name, review_version: "preview", files: 2, registry: 0, path_entries: 0, existing: 0, unavailable: 0, entries: [] });
  let finish!: () => void;
  vi.mocked(api.restoreSessionByName).mockImplementationOnce(() => new Promise((resolve, reject) => {
    finish = () => {
      if (outcome === "failure") reject(new Error("seal:map_mismatch"));
      else if (outcome === "cancel before writes") reject(new Error("restore cancelled before any changes"));
      else resolve(["restored first-file", outcome === "cancel" ? "restore cancelled" : "restore failed for second-file: access denied"]);
    };
  }));
  const cancel = outcome === "cancel" || outcome === "cancel before writes";
  if (cancel) vi.mocked(api.cancelRestore).mockResolvedValueOnce(true);
  const view = mountMore();
  fireEvent.click(screen.getByText(L.restore).closest("button")!);
  await waitFor(() => expect(screen.getByRole("button", { name: L.restoreRun })).toHaveProperty("disabled", false), { timeout: 3000 });
  fireEvent.click(screen.getByRole("button", { name: L.restoreRun }));
  await waitFor(() => expect(getConfirm()?.title).toBe(L.restore));
  await act(async () => settleConfirm(true));
  await waitFor(() => expect(api.restoreSessionByName).toHaveBeenCalledOnce());
  expect(screen.getByText(L.restoreRunning(name))).toBeTruthy();
  view.rerender(<Toolbox visible={false} />);
  view.rerender(<Toolbox />);
  expect(screen.getByText(L.restoreRunning(name))).toBeTruthy();
  if (cancel) {
    fireEvent.click(screen.getByRole("button", { name: L.restoreCancel }));
    const [calledName, operationId] = vi.mocked(api.restoreSessionByName).mock.calls[0]!;
    expect(calledName).toBe(name);
    expect(operationId).toMatch(/^[\da-f-]{36}$/);
    expect(api.cancelRestore).toHaveBeenCalledWith(operationId);
    expect(screen.getByText(L.restoreCancelling)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: L.restoreCancel }));
    expect(api.cancelRestore).toHaveBeenCalledOnce();
  }
  view.rerender(<Toolbox visible={false} />);
  await act(async () => finish());
  view.rerender(<Toolbox />);
  expect(screen.getByText(`${L.restoreResult}: ${name}`)).toBeTruthy();
  expect(screen.queryByRole("button", { name: L.restoreCancel })).toBeNull();
  if (outcome === "partial") expect(screen.getByText(/second-file: access denied/)).toBeTruthy();
  if (outcome === "failure") expect(screen.getByText(L.errSealInvalid)).toBeTruthy();
  if (outcome === "cancel") expect(screen.getByText(new RegExp(L.restoreFilesCancelled))).toBeTruthy();
  if (outcome === "cancel before writes") expect(screen.getByText(L.restoreCancelledBeforeChanges)).toBeTruthy();
});

it.each(["history", "other-page"] as const)("cancels a pending backup preview when switching to %s", async (destination) => {
  const name = "pending-backup";
  const L = t();
  vi.mocked(api.backupSessions).mockResolvedValue([vaultSession(name)]);
  let complete!: () => void;
  vi.mocked(api.previewRestore)
    .mockImplementationOnce(() => new Promise(resolve => { complete = () => resolve(vaultPreview(name)); }))
    .mockResolvedValue(vaultPreview(name));
  const page = mountMore();
  fireEvent.click(screen.getByText(L.restore).closest("button")!);
  await waitFor(() => expect(api.previewRestore).toHaveBeenCalledOnce());
  const operation = vi.mocked(api.previewRestore).mock.calls[0]![1];
  if (destination === "history") {
    fireEvent.click(screen.getByText(L.history).closest("button")!);
  } else {
    page.rerender(<Toolbox visible={false} />);
  }
  expect(screen.queryByRole("region", { name: L.restorePreviewTitle })).toBeNull();
  await waitFor(() => expect(api.cancelRestorePreview).toHaveBeenCalledWith(operation));
  await act(async () => complete());
  expect(api.cancelRestorePreview).toHaveBeenCalledOnce();
  expect(api.cancelRestore).not.toHaveBeenCalled();
  if (destination === "history") {
    fireEvent.click(screen.getByText(L.restore).closest("button")!);
  } else {
    page.rerender(<Toolbox />);
  }
  await waitFor(() => expect(api.previewRestore).toHaveBeenCalledTimes(2));
});


it.each(["打开方式","协议","open with","open-with","protocol","COM"])("finds the read-only association tool by %s",term=>{
  mountMore(false);
  fireEvent.change(screen.getByLabelText(t().moreSearchTools),{target:{value:term}});
  expect(screen.getByText(t().tracesTitle).closest("button")).toBeTruthy();
});

it("finds the operation reminders by their previous name", () => {
  const L = t();
  mountMore(false);
  fireEvent.change(screen.getByLabelText(L.moreSearchTools), { target: { value: L.legacyPending } });
  expect(screen.getByRole("button", { name: new RegExp(L.homePending) })).toBeTruthy();
});

function VaultRecords({visible=true}:{visible?:boolean}) {
  const restore=useMoreRestore(props.onError);
  return <><ConfirmHost/>{visible && <MorePage {...props} restore={restore} area="records"/>}</>;
}
function memberFixture(){
  const name="1900000000_Editor";
  const list=vi.mocked(api.backupSessions).mockResolvedValue([{...vaultSession(name),expires_at_unix:4102444800}]);
  vi.mocked(api.previewRestore).mockResolvedValue({...vaultPreview(name),member_version:"browse"});
  vi.mocked(api.listBackupMembers).mockResolvedValue({items:[{id:"member",relative:"settings/a.txt",bytes:1,directory:false}],next:null});
  const page=render(<VaultRecords/>);
  fireEvent.click(screen.getByRole("button",{name:t().restore}));
  return {list,page};
}
for(const lang of ["zh","en"] as const){
  it.each(["stop","stop-late","vanished","read-error","lost","left"] as const)("keeps one file receipt after %s in "+lang,async phase=>{
    setLang(lang);
    const L=t();
    const {vendorChanged}=await import("../lib/pendingSources");
    const {list,page}=memberFixture();
    let finish!:()=>void;
    const save=vi.mocked(api.retrieveBackupFile).mockImplementationOnce(()=>new Promise((resolve,reject)=>{
      finish=()=>phase==="lost"?reject(new Error("unavailable")):
        resolve({folder:"D:\\copy",items:[{name:"a.txt",state:phase==="stop-late"?"unverified":"saved"}]});
    }));
    fireEvent.click(await screen.findByText(L.memberBrowse));
    fireEvent.click(await screen.findByText(L.memberGet));
    await act(async()=>settleConfirm(true));
    expect(save).toHaveBeenCalledOnce();
    const leaving=phase.startsWith("stop")||phase==="left";
    if(leaving){
      vi.mocked(api.cancelCopy).mockResolvedValueOnce(phase!=="stop-late");
      await act(async()=>settleConfirm(false));
      expect(api.cancelCopy).toHaveBeenCalledExactlyOnceWith("member",save.mock.calls[0]![2]);
      if(phase==="left")page.rerender(<VaultRecords visible={false}/>);
      else fireEvent.click(screen.getByRole("button",{name:L.batchHistory}));
    }else{
      if(phase==="read-error")list.mockRejectedValueOnce(new Error("transport"));
      else list.mockResolvedValueOnce([]);
      await act(async()=>vendorChanged());
      await waitFor(()=>expect(list).toHaveBeenCalledTimes(2));
    }
    await act(async()=>finish());
    if(phase==="left")page.rerender(<VaultRecords/>);
    else if(leaving)fireEvent.click(screen.getByRole("button",{name:L.restore}));
    expect(await screen.findByText(["lost","stop-late"].includes(phase)?L.copyUnknown:L.copySaved)).toBeTruthy();
    expect(screen.getByText("settings/a.txt")).toBeTruthy();
    if(phase!=="lost")expect(screen.getByText(L.copyOpen)).toBeTruthy();
    expect(api.restoreSessionByName).not.toHaveBeenCalled();
    expect(save).toHaveBeenCalledOnce();
    if(!leaving)expect(api.cancelCopy).not.toHaveBeenCalled();
  });
  it.each(["read","saved"] as const)("keeps keyboard focus when refreshing after %s in "+lang,async phase=>{
    setLang(lang);
    const L=t();
    memberFixture();
    if(phase==="read")vi.mocked(api.listBackupMembers).mockRejectedValueOnce("scan:busy");
    else vi.mocked(api.retrieveBackupFile).mockResolvedValueOnce({folder:"D:\\copy",items:[{name:"a.txt",state:"saved"}]});
    fireEvent.click(await screen.findByText(L.memberBrowse));
    if(phase==="saved"){
      fireEvent.click(await screen.findByText(L.memberGet));
      await act(async()=>settleConfirm(true));
    }
    const fresh=await screen.findByText(L.memberFresh);
    fresh.focus();fireEvent.click(fresh);
    await screen.findByText(L.memberBrowse);
    expect(document.activeElement).not.toBe(document.body);
    expect(api.previewRestore).toHaveBeenCalledTimes(2);
    expect(api.retrieveBackupFile).toHaveBeenCalledTimes(phase==="saved"?1:0);
  });
}

for (const lang of ["zh","en"] as const) {
  it.each(["missing_metadata","invalid","requires_admin","unknown"] as const)("keeps detached copy receipts when a backup becomes %s in "+lang,async status=>{
    setLang(lang);
    const {vendorChanged}=await import("../lib/pendingSources");
    const {list}=memberFixture();
    const L=t();
    let finish!:()=>void;
    const copy=vi.mocked(api.retrieveBackupFile).mockImplementationOnce(()=>new Promise((resolve,reject)=>{
      finish=()=>status==="unknown"?reject(new Error("lost")):
        resolve({folder:"D:\\Result",items:[{name:"a.txt",state:status==="invalid"?"saved":"unverified"}]});
    }));
    fireEvent.click(await screen.findByText(L.memberBrowse));
    fireEvent.click(await screen.findByText(L.memberGet));
    await act(async()=>settleConfirm(true));
    list.mockResolvedValueOnce([{...vaultSession("1900000000_Editor"),status}]);
    await act(async()=>vendorChanged());
    await waitFor(()=>expect(list).toHaveBeenCalledTimes(2));
    await act(async()=>finish());
    expect(screen.getByText(status==="invalid"?L.copySaved:L.copyUnknown)).toBeTruthy();
    expect(screen.getByText("settings/a.txt")).toBeTruthy();
    expect(screen.getByText("1900000000_Editor")).toBeTruthy();
    expect(screen.queryByText(L.memberFresh)).toBeNull();
    expect(screen.queryByRole("radio")).toBeNull();
    expect(screen.queryAllByText(L.copyOpen)).toHaveLength(status==="unknown"?0:1);
    expect(copy).toHaveBeenCalledOnce();
    expect(api.restoreSessionByName).not.toHaveBeenCalled();
  });
  it.each(["recovered","failed","moved"] as const)("keeps the list retry focus in "+lang+" (%s)",async mode=>{
    setLang(lang);
    vi.mocked(api.backupSessions).mockRejectedValueOnce("scan:busy");
    const {list}=memberFixture();
    const L=t();
    const reload=await screen.findByRole("button",{name:L.manageReload});
    let finish!:()=>void;
    list.mockImplementationOnce(()=>new Promise((resolve,reject)=>{
      finish=()=>mode==="failed"?reject(new Error("scan:busy")):resolve([vaultSession("1900000000_Editor")]);
    }));
    reload.focus();fireEvent.click(reload);
    const next=screen.getByRole("button",{name:L.batchHistory});
    const focused=document.activeElement;
    if(mode==="moved")next.focus();
    await act(async()=>finish());
    expect(focused?.tagName).toBe("H2");
    expect(document.activeElement).toBe(mode==="moved"?next:focused);
    expect(list).toHaveBeenCalledTimes(2);
    expect(api.retrieveBackupFile).not.toHaveBeenCalled();
  });
}

it.each(["A","C"])("reopens migration %s from reminders after editing the source", async next=>{
  const open=(suffix:string)=>({tool:"migrate" as const,migration:{source:"C:\\Lab\\"+suffix,target:"D:\\Lab\\"+suffix}});
  function Page({request}:{request:ReturnType<typeof open>|null}){
    const restore=useMoreRestore(props.onError);
    return <MorePage {...props} area="space" restore={restore} toolRequest={request}/>;
  }
  let finishOld!: () => void;
  const reads = vi.mocked(api.migrateStatus).mockClear()
    .mockResolvedValueOnce("copied")
    .mockImplementationOnce(() => new Promise(resolve => { finishOld = () => resolve("cutover"); }))
    .mockResolvedValueOnce("copied");
  const view=render(<Page request={open("A")}/>);
  await waitFor(()=>expect(reads).toHaveBeenCalledTimes(1));
  view.rerender(<Page request={null}/>);
  fireEvent.change(screen.getByDisplayValue(open("A").migration.source),{target:{value:open("B").migration.source}});
  await waitFor(()=>expect(reads).toHaveBeenCalledTimes(2));
  view.rerender(<Page request={open(next)}/>);
  view.rerender(<Page request={null}/>);
  await waitFor(()=>expect(reads).toHaveBeenCalledTimes(3));
  const {source,target}=open(next).migration;
  await act(async () => finishOld());
  expect(reads).toHaveBeenLastCalledWith(source,target);
  expect(screen.queryByRole("button", {name:t().migrateFinish})).toBeNull();
  expect(screen.getByDisplayValue(source)).toBeTruthy();
});

it.each(["zh","en"] as const)("keeps the update search result during a check in %s", lang => {
  setLang(lang);
  const L=t();
  function Page({pending}:{pending:boolean}) {
    const restore=useMoreRestore(props.onError);
    return <MorePage {...props} restore={restore} checkingUpdate={pending}/>;
  }
  const page=render(<Page pending={false}/>);
  fireEvent.change(screen.getByLabelText(L.moreSearchTools), {target:{value:L.versionCheckHint}});
  const button=screen.getByRole("button",{name:L.versionCheck});
  button.focus();
  fireEvent.click(button);
  page.rerender(<Page pending/>);
  expect(document.activeElement).toBe(button);
  expect(button).toHaveProperty("isConnected",true);
  expect(button.textContent).toContain(L.versionChecking);
  fireEvent.click(button);
  expect(props.onCheckUpdate).toHaveBeenCalledOnce();
  page.rerender(<Page pending={false}/>);
  expect(document.activeElement).toBe(button);
});

it.each(["same","different","empty","offline"])("coordinates the real catalog and footer across a delayed %s response", async mode => {
  const version="9.0.0";
  const url="https://example.test/setup";
  const L=t();
  let finish!:()=>void;
  vi.mocked(api.checkGithubLatest).mockImplementationOnce(()=>new Promise((resolve,reject)=>{
    finish=()=>mode==="offline"?reject(new Error("offline")):resolve(mode==="empty"?null:{
      version:mode==="same"?version:"9.0.1",url,update_assets_available:true
    });
  }));
  function Page({catalog}:{catalog:boolean}){
    const restore=useMoreRestore(props.onError);
    const busy=useRef(false);
    const [info,setInfo]=useState<UpdateInfo|null>({version,url,installInApp:true});
    const {checkingUpdate,checkUpdate,updateOperationRef}=useUpdateActions(()=>checkUpdateNow(setInfo,t));
    return <>
      <ConfirmHost/>
      {catalog&&<MorePage {...props} restore={restore} checkingUpdate={checkingUpdate} onCheckUpdate={checkUpdate}/>}
      <ShellFooter updateInfo={info} busyRef={busy} checkingUpdate={checkingUpdate}
        onCheckUpdate={checkUpdate} updateOperationRef={updateOperationRef}/>
    </>;
  }
  const view=render(<Page catalog/>);
  fireEvent.click(screen.getByRole("button",{name:L.toolGroupRecords}));
  fireEvent.click(screen.getByRole("button",{name:L.versionCheck}));
  view.rerender(<Page catalog={false}/>);
  for(const label of [L.versionInstall,L.versionDownload]){
    fireEvent.click(screen.getByRole("button",{name:label+" v"+version}));
  }
  expect(api.openPath).not.toHaveBeenCalled();
  expect(api.onlineUpdateSupported).not.toHaveBeenCalled();
  expect(api.checkGithubLatest).toHaveBeenCalledOnce();
  await act(async()=>finish());
  expect(screen.queryByText(L.versionChecking)).toBeNull();
  if(mode==="empty")expect(screen.queryByText(L.versionDownload+" v"+version)).toBeNull();
  else {
    const name=L.versionInstall+" v"+(mode==="different"?"9.0.1":version);
    await act(async()=>fireEvent.click(screen.getByRole("button",{name})));
    expect(getConfirm()).toBeTruthy();
    view.rerender(<Page catalog/>);
    fireEvent.click(screen.getByRole("button",{name:L.toolGroupRecords}));
    fireEvent.click(screen.getByRole("button",{name:L.versionCheck}));
    expect(api.checkGithubLatest).toHaveBeenCalledOnce();
    expect(getConfirm()).toBeTruthy();
  }
});
