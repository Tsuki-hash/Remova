// @vitest-environment jsdom
// A cleanup that finishes while the home page is on screen has to show the new
// record. The native command appends the history entry before it answers, so
// the IPC wrapper announces the write once the command resolves — for every
// entry point, because orphan, single, batch and forced cleanups all use it.
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { setLang } from "../i18n";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

const { api } = await import("../lib/api");
const { TaskHome } = await import("../components/TaskHome");

const previous = { id: "first", app_name: "First completed cleanup", deleted: 1, failed: 0, skipped: 0,
  aborted: false, dry_run: false, backup_dir: "", created_at: "1700000000" };
const appended = { ...previous, id: "cleanup", app_name: "Orphan leftovers", created_at: "1700000100" };
const report = { app_name: "Orphan", deleted: 1, failed: 0, skipped: 0, aborted: false,
  dry_run: false, restore_point_ok: false, restore_point_msg: "", errors: [], item_details: [] };

const noop = () => {};
const home = () => render(
  <TaskHome onSoftware={noop} onSpace={noop} onRadar={noop} onOrphans={noop}
    onHistory={noop} onPending={noop} />,
);

let entries = [previous];

beforeEach(() => {
  vi.clearAllMocks();
  setLang("zh");
  entries = [previous];
  invoke.mockImplementation(async (command: string) => {
    if (command === "list_cleanup_history") return { entries, corrupt_rows: 0 };
    return undefined;
  });
});

afterEach(() => cleanup());

it.each(["zh", "en"] as const)("shows the new record when a cleanup finishes on the home page (%s)", async lang => {
  setLang(lang);
  home();
  await screen.findByText(previous.app_name);

  // The native command appends the record before it answers, so the history
  // file already holds it while the promise is still pending.
  let finish!: (value: unknown) => void;
  invoke.mockResolvedValueOnce(41).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  const cleanupPromise = api.fullCleanup(
    {} as never,
    [],
    { dry_run: false, skip_official_uninstall: true, backup_enabled: false },
  );
  await waitFor(()=>expect(finish).toBeTypeOf("function"));
  // Home stays mounted and keeps showing the previous record meanwhile.
  expect(screen.getByText(previous.app_name)).toBeTruthy();

  await act(async () => {
    entries = [appended, previous];
    finish(report);
    await cleanupPromise;
  });

  await screen.findByText(appended.app_name);
  expect(invoke.mock.calls.filter(([command]) => command === "list_cleanup_history").length).toBe(2);
});

it("does not announce a history write when the cleanup command fails", async () => {
  home();
  await screen.findByText(previous.app_name);
  const reads = invoke.mock.calls.filter(([command]) => command === "list_cleanup_history").length;

  invoke.mockResolvedValueOnce(41).mockImplementationOnce(async () => { throw new Error("cleanup refused"); })
    .mockRejectedValueOnce(new Error("batch:expired")).mockResolvedValueOnce(true);
  await expect(api.fullCleanup(
    {} as never,
    [],
    { dry_run: false, skip_official_uninstall: true, backup_enabled: false },
  )).rejects.toThrow("cleanup refused");

  // No new record was written, so the mounted page must not re-read.
  expect(invoke.mock.calls.filter(([command]) => command === "list_cleanup_history").length).toBe(reads);
});

it("still reports the native write failure through the report", async () => {
  home();
  await screen.findByText(previous.app_name);
  invoke.mockResolvedValueOnce(41).mockImplementationOnce(async () => ({ ...report, history_save_failed: true }));
  const result = await api.fullCleanup(
    {} as never,
    [],
    { dry_run: false, skip_official_uninstall: true, backup_enabled: false },
  );
  expect(result.history_save_failed).toBe(true);
});

it.each(["uninstall","force","orphan","toolcache"] as const)("refreshes history and the vault once after a lost %s acknowledgement",async source=>{
  const {useMoreRestore}=await import("../hooks/useMoreRestore");
  const {renderHook}=await import("@testing-library/react");
  const {getHistoryRevision}=await import("../lib/historyRevision");
  const {space}=await import("../lib/spaceMeter");
  const vault={name:"1800000000_session",sealed:false,status:"unsealed",created_at:"",size_kb:null};
  let written=false;
  invoke.mockImplementation(async(command:string)=>{
    if(command==="list_cleanup_history")return {entries,corrupt_rows:0};
    if(command==="list_backup_sessions")return written?[vault]:[];
    if(command==="begin_cleanup_operation")return 42;
    if(command==="cancel_cleanup")return false;
    if(command==="run_full_cleanup"){written=true;entries=[appended,previous];throw new Error("lost reply");}
    if(command==="inspect_cleanup_request")return {operation_id:42,report:{...report,uninstall_message:"done"},late:null};
    throw new Error("unexpected command "+command);
  });
  home();
  await screen.findByText(previous.app_name);
  const open=renderHook(()=>useMoreRestore(noop));
  await act(async()=>{open.result.current.setPreviewVisible(true);await open.result.current.loadRestore();});
  const rev=getHistoryRevision();
  await act(async()=>{await expect(api.fullCleanup({} as never,[],{
    dry_run:false,skip_official_uninstall:source!=="uninstall",backup_enabled:true,cleanup_source:source,
  },source==="uninstall"||source==="force"?42:undefined)).rejects.toThrow("lost reply");});
  await waitFor(()=>expect(getHistoryRevision()).toBe(rev+1));
  expect(await screen.findByText(appended.app_name)).toBeTruthy();
  await waitFor(()=>expect(open.result.current.sessions).toEqual([vault]));
  const count=(name:string)=>invoke.mock.calls.filter(([kind])=>kind===name).length;
  expect(count("list_cleanup_history")).toBe(2);
  expect(count("list_backup_sessions")).toBe(2);
  expect(count("run_full_cleanup")).toBe(1);
  expect(space.get().writing).toBe(false);
});

it.each(["done","3010"] as const)("refreshes a lost combined uninstall only at the late vendor result (%s)",async message=>{
  const {PendingUninstallReviews}=await import("../components/PendingUninstallReviews");
  const {onVendorChange}=await import("../lib/pendingSources");
  const changed=vi.fn();
  const unsubscribe=onVendorChange(changed);
  const id=message==="done"?73:74;
  try {
    const {space}=await import("../lib/spaceMeter");
    const {getHistoryRevision}=await import("../lib/historyRevision");
    const previousRevision=getHistoryRevision();
    let polls=0;
    invoke.mockImplementation(async(command:string)=>{
      if(command==="list_pending_uninstall_reviews")return polls===2?[{id:1,name:"Sample",version:"1.0"}]:[];
      if(command==="run_full_cleanup")throw new Error("transport");
      if(command==="inspect_cleanup_request")return {operation_id:id,
        report:{...report,uninstall_status:"observing",uninstall_message:"vendor:timeout"},
        late:++polls>1?{had_command:true,ok:true,message}:null};
      throw new Error("unexpected command "+command);
    });
    await expect(api.fullCleanup({} as never,[],{
      dry_run:false,skip_official_uninstall:false,backup_enabled:true,cleanup_source:"uninstall",
    },id)).rejects.toThrow("transport");
    await waitFor(()=>expect(getHistoryRevision()).toBe(previousRevision+1));
    expect(space.get().writing).toBe(true);
    render(<PendingUninstallReviews onGoOrphans={noop} busy={false} showEmpty/>);
    const reads=()=>invoke.mock.calls.filter(([cmd])=>cmd==="list_pending_uninstall_reviews").length;
    await waitFor(()=>expect(reads()).toBe(1));
    expect(changed).not.toHaveBeenCalled();
    expect(screen.queryByText(/Sample/)).toBeNull();
    await waitFor(()=>expect(space.get().writing).toBe(false),{timeout:3000});
    expect(getHistoryRevision()).toBe(previousRevision+1);
    expect(polls).toBe(2);
    expect(invoke.mock.calls.filter(([command])=>command==="run_full_cleanup")).toHaveLength(1);
    expect(changed).toHaveBeenCalledOnce();
    expect(await screen.findByText("Sample · 1.0")).toBeTruthy();
    expect(reads()).toBe(2);
  } finally {unsubscribe();}
});

it.each(["expired","residue","wrong"] as const)("does not announce vendor completion for %s",async mode=>{
  const {onVendorChange}=await import("../lib/pendingSources");
  const {space}=await import("../lib/spaceMeter");
  const changed=vi.fn();
  const unsubscribe=onVendorChange(changed);
  try{
    invoke.mockImplementation(async(command:string)=>{
      if(command==="run_full_cleanup")throw new Error("transport");
      if(command==="inspect_cleanup_request" && mode!=="expired")return {
        operation_id:mode==="wrong"?32:31,report:{...report,uninstall_message:"done"},late:null};
      throw new Error("batch:expired");
    });
    await expect(api.fullCleanup({} as never,[],{
      dry_run:false,skip_official_uninstall:mode==="residue",backup_enabled:true,cleanup_source:"uninstall",
    },31)).rejects.toThrow("transport");
    await waitFor(()=>expect(space.get().writing).toBe(false));
    expect(changed).not.toHaveBeenCalled();
  }finally{unsubscribe();}
});
