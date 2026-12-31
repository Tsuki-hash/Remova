// @vitest-environment jsdom
// Migration panel: plan refusals render, phases gate on the derived state,
// and destructive phases confirm first.
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MigratePanel } from "../components/MigratePanel";
import { api } from "../lib/api";
import { requestConfirmEx } from "../lib/confirm";
import { toast } from "../lib/toast";
import { formatSize, setLang, t } from "../i18n";
import type { MigrationState } from "../types";
import migrationWire from "./fixtures/migration-state-wire.json";

// The Rust serde test checks these same bytes against every enum variant.
const cutoverWire = migrationWire.states[4] as MigrationState;

it("shares the canonical Rust state wire contract", () => {
  const states: MigrationState[] = ["absent", "idle", "copy_pending", "copied", "cutover", "finished", "inconsistent", "cleanup_pending", "recovery_pending"];
  expect(migrationWire.states).toEqual(states);
  expect(cutoverWire).toBe("cutover");
});

vi.mock("../lib/api", () => ({
  api: {
    migratePlan: vi.fn(),
    beginMigrateCopy: vi.fn(),
    migrateCopy: vi.fn(),
    migrateCutover: vi.fn(),
    migrateFinish: vi.fn(),
    migrateRollback: vi.fn(),
    migrateRecover: vi.fn(),
    migrateStatus: vi.fn(async () => "idle"),
    cancelMigrateCopy: vi.fn(),
  },
}));
vi.mock("../lib/confirm", () => ({
  requestConfirmEx: vi.fn(async () => ({ ok: true, checked: false })),
}));
vi.mock("../lib/toast", () => ({
  toast: { success: vi.fn(), error: vi.fn(), info: vi.fn() },
}));

beforeEach(() => {
  vi.mocked(api.beginMigrateCopy).mockResolvedValue(41);
  vi.mocked(api.cancelMigrateCopy).mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  setLang("zh");
  // mockReset (not clearAllMocks): mockResolvedValueOnce queues and mock
  // implementations survive clearAllMocks and would leak across tests — e.g.
  // a never-settling migrateCopy promise would hang a later test. mockReset
  // restores every mock to its factory default implementation.
  for (const mock of [
    api.migratePlan,
    api.beginMigrateCopy,
    api.migrateCopy,
    api.migrateCutover,
    api.migrateFinish,
    api.migrateRollback,
    api.migrateRecover,
    api.migrateStatus,
    api.cancelMigrateCopy,
  ]) {
    vi.mocked(mock).mockReset();
  }
  vi.mocked(requestConfirmEx).mockReset();
  vi.clearAllMocks();
});

function type(src = "C:\\src", dst = "D:\\dst") {
  fireEvent.change(screen.getByLabelText(t().migrateSource), { target: { value: src } });
  fireEvent.change(screen.getByLabelText(t().migrateTarget), { target: { value: dst } });
}

it.each(["finish", "retry", "pending", "different"] as const)("retires only the matching migration notice on %s", async mode => {
  const L = t();
  vi.mocked(api.migrateStatus).mockResolvedValue(cutoverWire);
  vi.mocked(api.migrateRollback)
    .mockResolvedValueOnce({ok:false,message:null,recovery:{restored:true,backup:"C:\\src.bak",target:"D:\\dst"}})
    .mockResolvedValueOnce({ok:true,message:null});
  if (mode === "pending") vi.mocked(api.migrateFinish).mockRejectedValueOnce("migrate:cleanup_pending: C:\\src.bak.removing");
  else vi.mocked(api.migrateFinish).mockResolvedValueOnce({removed_bak:true,missing_in_target:[]});
  const view=render(<MigratePanel onClose={vi.fn()}/>);
  const click=async (name:string)=>{
    await waitFor(()=>expect(screen.getByRole("button",{name})).toHaveProperty("disabled",false));
    fireEvent.click(screen.getByRole("button",{name}));
  };
  type("  C:\\src   ","D:\\\\DST\\");
  await click(L.migrateRollback);
  await waitFor(()=>expect(toast.error).toHaveBeenCalledOnce());
  const first=vi.mocked(toast.error).mock.calls[0]![1];
  expect(first?.sticky).toBe(true);
  expect(first?.channel).toBeTruthy();
  await waitFor(()=>expect(screen.getByRole("button",{name:L.migrateFinish})).toHaveProperty("disabled",false));
  view.unmount();
  render(<MigratePanel onClose={vi.fn()}/>);
  const nextSource=mode==="different" ? "C:\\src copy" : "c:/src";
  type(nextSource,"D:/dst");
  await click(mode==="retry" ? L.migrateRollback : L.migrateFinish);
  if (mode==="pending") await waitFor(()=>expect(toast.error).toHaveBeenCalledTimes(2));
  else await waitFor(()=>expect(toast.success).toHaveBeenCalledOnce());
  const last=vi.mocked(mode==="pending" ? toast.error : toast.success).mock.calls.at(-1)![1];
  expect(last?.channel).toBeTruthy();
  if(mode==="different") expect(last?.channel).not.toBe(first?.channel);
  else expect(last?.channel).toBe(first?.channel);
  if(mode!=="retry") expect(api.migrateFinish).toHaveBeenCalledWith(nextSource,"D:/dst",true);
});

it.each(["zh","en"] as const)("explains an ownership conflict before renaming in %s",async lang=>{
  setLang(lang);
  const L=t();
  vi.mocked(api.migrateStatus).mockResolvedValue("copied");
  vi.mocked(api.migrateCutover).mockResolvedValueOnce({ok:false,junction:"",backup:"",rolled_back:false,
    error:"pre-rename verification failed: target_migration_unverified"});
  render(<MigratePanel onClose={vi.fn()}/>);
  type();
  fireEvent.click(await screen.findByRole("button",{name:L.migrateCutover}));
  await waitFor(()=>expect(toast.error).toHaveBeenCalledOnce());
  const detail=vi.mocked(toast.error).mock.calls[0]?.[1]?.detail;
  expect(detail).not.toContain("target_migration_unverified");
  expect(detail).toContain(L.migrateOwnerUnknown);
  expect(api.migrateStatus).toHaveBeenCalledTimes(2);
});

it.each(["zh","en"] as const)("localizes ownership errors from switching and recovery in %s",async lang=>{
  setLang(lang);
  const L=t();
  vi.mocked(api.migrateStatus).mockResolvedValue("copied");
  vi.mocked(api.migrateCutover).mockResolvedValueOnce({ok:false,junction:"",backup:"",rolled_back:false,
    error:"migrate:transition_receipt_failed: target_migration_unverified"});
  const view=render(<MigratePanel onClose={vi.fn()}/>);
  type();
  fireEvent.click(await screen.findByRole("button",{name:L.migrateCutover}));
  await waitFor(()=>expect(toast.error).toHaveBeenCalledOnce());
  expect.soft(toast.error).toHaveBeenCalledWith(L.migrateCutoverFailed, {detail:L.migrateTransitionReceiptFailed(L.migrateOwnerUnknown)});
  expect(api.migrateStatus).toHaveBeenCalledTimes(2);
  view.unmount();
  vi.mocked(api.migrateStatus).mockResolvedValue("cutover");
  vi.mocked(api.migrateRollback).mockResolvedValueOnce({ok:false,message:"migrate:transition_receipt_failed: target_migration_conflict"});
  render(<MigratePanel onClose={vi.fn()}/>);
  type();
  fireEvent.click(await screen.findByRole("button",{name:L.migrateRollback}));
  await waitFor(()=>expect(toast.error).toHaveBeenCalledTimes(2));
  expect.soft(vi.mocked(toast.error).mock.calls.at(-1)?.[1]?.detail).toContain(L.migrateTransitionReceiptFailed(L.migrateOwnerConflict));
  expect(api.migrateRollback).toHaveBeenCalledOnce();
  expect(api.migrateStatus).toHaveBeenCalledTimes(4);
  vi.mocked(api.migrateFinish).mockRejectedValueOnce("finish refused: target_migration_unverified");
  fireEvent.click(await screen.findByRole("button",{name:L.migrateFinish}));
  await waitFor(()=>expect(toast.error).toHaveBeenCalledTimes(3));
  expect(vi.mocked(toast.error).mock.calls.at(-1)?.[0]).toBe(L.migrateTransitionReceiptFailed(L.migrateOwnerUnknown));
  expect(api.migrateStatus).toHaveBeenCalledTimes(5);
});

it.each(["zh","en"] as const)("formats a pending migration switch result in the current language from %s",async lang=>{
  setLang(lang);
  vi.mocked(api.migrateStatus).mockResolvedValue("copied");
  let finish!:()=>void;
  vi.mocked(api.migrateCutover).mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve({ok:false,junction:"",backup:"",rolled_back:false,error:"migrate:transition_receipt_failed: fixture"});
  }));
  const view=render(<MigratePanel onClose={vi.fn()}/>);
  type();
  await waitFor(()=>expect(screen.getByRole("button",{name:t().migrateCutover})).toHaveProperty("disabled",false));
  fireEvent.click(screen.getByRole("button",{name:t().migrateCutover}));
  await waitFor(()=>expect(api.migrateCutover).toHaveBeenCalledOnce());
  setLang(lang==="zh"?"en":"zh");
  view.rerender(<MigratePanel onClose={vi.fn()}/>);
  await act(async()=>finish());
  expect(toast.error).toHaveBeenCalledWith(t().migrateCutoverFailed, {detail:t().migrateTransitionReceiptFailed("fixture")});
  expect(api.migrateCutover).toHaveBeenCalledOnce();
});

it.each(["zh", "en"] as const)("keeps recovery paths through a refused or cancelled finish and retires them on retry in %s", async lang => {
  const {toast: live, getToasts} = await vi.importActual<typeof import("../lib/toast")>("../lib/toast");
  setLang(lang);
  const L=t();
  const status=vi.mocked(api.migrateStatus);
  status.mockResolvedValue(cutoverWire);
  const backup="C:\\Old  App.bak";
  const pending="C:\\Old  App.pending";
  vi.mocked(api.migrateRollback).mockResolvedValueOnce({ok:false,message:null,
    recovery:{restored:true,backup,target:"D:\\Data"}});
  vi.mocked(api.migrateFinish)
    .mockResolvedValueOnce({removed_bak:false,missing_in_target:["kept.txt"]})
    .mockRejectedValueOnce("migrate:cleanup_pending: " + pending)
    .mockResolvedValueOnce({removed_bak:true,missing_in_target:[]});
  vi.useFakeTimers();
  vi.mocked(toast.error).mockImplementation(live.error);
  vi.mocked(toast.success).mockImplementation(live.success);
  const step=async (name:string)=>{
    const button=screen.getByRole("button",{name});
    expect(button).toHaveProperty("disabled",false);
    await act(async()=>{ fireEvent.click(button); });
    await act(async()=>{ await vi.advanceTimersByTimeAsync(8500); });
  };
  try {
    live.clear();
    const keep=live.error("Other pair",{sticky:true,channel:"another"});
    render(<MigratePanel onClose={vi.fn()}/>);
    type("C:\\Old  App","D:/Data/");
    await act(async()=>{await vi.advanceTimersByTimeAsync(350);});
    await step(L.migrateRollback);
    const original=getToasts().find(item=>item.detail?.includes(backup));
    expect(original?.sticky).toBe(true);
    vi.mocked(requestConfirmEx).mockResolvedValueOnce({ok:false,checked:false});
    await step(L.migrateFinish);
    expect(api.migrateFinish).not.toHaveBeenCalled();
    expect(getToasts()).toContain(original);
    await step(L.migrateFinish);
    expect(getToasts()).toContain(original);
    status.mockResolvedValue("cleanup_pending");
    await step(L.migrateFinish);
    expect(getToasts()).not.toContain(original);
    expect(getToasts().find(item=>item.channel===original?.channel)?.detail).toBe(pending);
    status.mockResolvedValue("finished");
    await step(L.migrateRetryCleanup);
    expect(api.migrateFinish).toHaveBeenCalledTimes(3);
    expect(getToasts().map(item=>item.id)).toEqual([keep]);
  } finally {
    vi.mocked(toast.error).mockReset();
    vi.mocked(toast.success).mockReset();
    live.clear();
    vi.useRealTimers();
  }
});

it.each(["completed", "cancelled"] as const)("uses the current language when a copy settles after leaving the panel (%s)", async outcome => {
  setLang("zh");
  const settle = await runCopy(outcome);
  setLang("en");
  await settle();
  if (outcome === "cancelled") expect(toast.info).toHaveBeenCalledWith(t().migrateCancelled);
  else expect(vi.mocked(toast.success).mock.calls[0]?.[0]).toBe(t().migrateCopyDone(1,formatSize(1)));
  expect(api.migrateCopy).toHaveBeenCalledOnce();
});

it.each(["success","refused","pending"] as const)("uses the current language for a delayed finish (%s)",async outcome=>{
  setLang("en");
  vi.mocked(api.migrateStatus).mockResolvedValue(cutoverWire);
  let finish!:()=>void;
  vi.mocked(api.migrateFinish).mockImplementationOnce(()=>new Promise((resolve,reject)=>{
    finish=()=>{
      if(outcome==="pending")reject(new Error("migrate:cleanup_pending: saved"));
      else resolve({removed_bak:outcome==="success",missing_in_target:outcome==="refused"?["kept"]:[]});
    };
  }));
  render(<MigratePanel onClose={vi.fn()}/>);
  type();
  fireEvent.click(await screen.findByRole("button",{name:t().migrateFinish}));
  await waitFor(()=>expect(api.migrateFinish).toHaveBeenCalledOnce());
  setLang("zh");
  await act(async()=>finish());
  if(outcome==="success") expect(vi.mocked(toast.success).mock.calls[0]?.[0]).toBe(t().migrateFinishDone);
  else expect(vi.mocked(toast.error).mock.calls[0]?.[0]).toBe(outcome==="pending"?t().migrateCleanupPending:t().migrateFinishRefused);
  expect(api.migrateFinish).toHaveBeenCalledOnce();
});

it.each([["zh","legacy"],["en","legacy"],["zh","fields"],["en","fields"]] as const)("displays native cleanup locations on separate lines in %s for %s",async (lang,format)=>{
  setLang(lang);
  const L = t();
  const target="D:\\Current,  data. The live target remains at (new)";
  const pending="C:\\App,  old.bak.cleanup";
  const raw="migrate:cleanup_pending: "+(format==="fields"
    ? JSON.stringify({pending,target,reason:"retained (os error 5)"})
    : pending+": retained (os error 5). The live target remains at "+target+".");
  vi.mocked(api.migrateStatus).mockResolvedValueOnce("cutover").mockResolvedValue("cleanup_pending");
  vi.mocked(api.migrateFinish).mockRejectedValueOnce(raw);
  render(<MigratePanel onClose={vi.fn()}/>);
  type("C:\\App,  old",target);
  fireEvent.click(await screen.findByRole("button",{name:L.migrateFinish}));
  await waitFor(()=>expect(toast.error).toHaveBeenCalledOnce());
  const detail=vi.mocked(toast.error).mock.calls[0]![1]?.detail;
  expect(detail?.split("\n")).toEqual(expect.arrayContaining([pending,target]));
  expect(detail).toContain("retained (os error 5)");
  expect(detail).not.toContain(". The live target remains at "+target+".");
  expect(api.migrateFinish).toHaveBeenCalledOnce();
});

it.each(["cancelled","completed"] as const)("does not read status for a closed copy panel after %s",async mode=>{
  const settle=await runCopy(mode);
  const before=vi.mocked(api.migrateStatus).mock.calls.length;
  await settle();
  expect(api.migrateStatus).toHaveBeenCalledTimes(before);
  expect(api.migrateCopy).toHaveBeenCalledOnce();
});

it("a reopened copy panel is the sole reader of the completed pair", async()=>{
  const settle=await runCopy("completed");
  const before=vi.mocked(api.migrateStatus).mock.calls.length;
  render(<MigratePanel onClose={vi.fn()}/>);
  await settle();
  await waitFor(()=>expect(screen.getByRole("button",{name:t().migrateStart})).toHaveProperty("disabled",false));
  await act(async()=>{await new Promise(resolve=>setTimeout(resolve,350));});
  expect(api.migrateStatus).toHaveBeenCalledTimes(before+1);
});

it("releases the finished operation even when the old panel's status request is still running", async()=>{
  const L=t();
  const status=vi.mocked(api.migrateStatus);
  let resolveOld!: (state: MigrationState) => void;
  status.mockResolvedValueOnce(cutoverWire)
    .mockImplementationOnce(()=>new Promise(resolve=>{resolveOld=resolve;}))
    .mockResolvedValue("finished");
  vi.mocked(api.migrateFinish).mockResolvedValueOnce({removed_bak:true,missing_in_target:[]});
  const first=render(<MigratePanel onClose={vi.fn()} initialSource={picked.source} initialTarget={picked.target}/>);
  try {
    fireEvent.click(await screen.findByRole("button",{name:L.migrateFinish}));
    await waitFor(()=>expect(status).toHaveBeenCalledTimes(2));
    first.unmount();
    render(<MigratePanel onClose={vi.fn()} initialSource={picked.source} initialTarget={picked.target}/>);
    await waitFor(()=>expect(status).toHaveBeenCalledTimes(3));
    expect(screen.getByLabelText(L.migrateSource)).toHaveProperty("disabled",false);
    await act(async()=>{resolveOld("cutover");});
    expect(screen.queryByRole("button",{name:L.migrateFinish})).toBeNull();
    expect(api.migrateFinish).toHaveBeenCalledOnce();
  } finally {
    await act(async()=>{resolveOld?.("finished");});
  }
});

it("cancels the delayed probe when a waiting pair is refreshed immediately",async()=>{
  vi.useFakeTimers();
  let finish!:()=>void;
  const status=vi.mocked(api.migrateStatus);
  status.mockResolvedValue(cutoverWire);
  vi.mocked(api.migrateFinish).mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve({removed_bak:true,missing_in_target:[]});
  }));
  try {
    const first=render(<MigratePanel onClose={vi.fn()} initialSource={running.source} initialTarget={running.target} />);
    await act(async()=>{await vi.advanceTimersByTimeAsync(310);});
    await act(async()=>{fireEvent.click(screen.getByRole("button",{name:t().migrateFinish}));});
    expect(api.migrateFinish).toHaveBeenCalledOnce();
    first.unmount();
    render(<MigratePanel onClose={vi.fn()} initialSource={picked.source} initialTarget={picked.target} explicit/>);
    await act(async()=>{finish();});
    await act(async()=>{await vi.advanceTimersByTimeAsync(400);});
    expect(status.mock.calls.filter(([source])=>source===picked.source)).toHaveLength(1);
    expect(status.mock.calls.filter(([source])=>source===running.source)).toHaveLength(1);
  } finally {
    await act(async()=>{finish?.();});
    vi.useRealTimers();
  }
});

it.each([["finish","zh"],["retry","zh"],["pending","zh"],["finish","en"],["retry","en"],["pending","en"]] as const)(
  "correlates a verified native target alias during %s in %s without changing dispatch",async (mode,lang)=>{
  setLang(lang);
  const L=t();
  const source="C:\\From";
  const target="D:\\Original Destination";
  const alias="D:\\ORIGIN~1";
  const paths:[string,string]=[source,target];
  const status=vi.mocked(api.migrateStatus);
  status.mockResolvedValue(cutoverWire);
  vi.mocked(api.migrateRollback)
    .mockResolvedValueOnce({ok:false,message:"refused",recovery:{restored:true,backup:source+".bak",target}})
    .mockResolvedValueOnce({ok:true,message:null,notice_paths:paths});
  if(mode==="pending")vi.mocked(api.migrateFinish).mockRejectedValueOnce("migrate:cleanup_pending: "+JSON.stringify({
    target:alias,pending:source+".bak.cleanup",reason:"busy",notice_paths:paths
  }));
  else vi.mocked(api.migrateFinish).mockResolvedValueOnce({removed_bak:true,missing_in_target:[],notice_paths:paths});
  const view=render(<MigratePanel onClose={vi.fn()}/>);
  type(source,target);
  fireEvent.click(await screen.findByRole("button",{name:L.migrateRollback}));
  await waitFor(()=>expect(toast.error).toHaveBeenCalledOnce());
  const channel=vi.mocked(toast.error).mock.calls[0]![1]?.channel;
  expect(channel).toBeTruthy();
  view.unmount();
  render(<MigratePanel onClose={vi.fn()}/>);
  type(source,alias);
  fireEvent.click(await screen.findByRole("button",{name:mode==="retry"?L.migrateRollback:L.migrateFinish}));
  if(mode==="retry") await waitFor(()=>expect(api.migrateRollback).toHaveBeenCalledWith(source,alias));
  else await waitFor(()=>expect(api.migrateFinish).toHaveBeenCalledWith(source,alias,true));
  const pending = mode === "pending";
  await waitFor(() => expect(pending ? toast.error : toast.success).toHaveBeenCalledTimes(pending ? 2 : 1));
  expect(api.migrateRollback).toHaveBeenCalledTimes(mode === "retry" ? 2 : 1);
  expect(api.migrateFinish).toHaveBeenCalledTimes(mode === "retry" ? 0 : 1);
  expect(toast.error).toHaveBeenCalledTimes(pending ? 2 : 1);
  expect(toast.success).toHaveBeenCalledTimes(pending ? 0 : 1);
  if (pending) {
    const pendingCall = vi.mocked(toast.error).mock.calls[1];
    if (!pendingCall) throw new Error("Missing pending cleanup notification");
    const [title, options] = pendingCall;
    expect(title).toBe(L.migrateCleanupPending);
    expect(options).toMatchObject({ channel, sticky: true });
    expect(options?.detail?.split("\n")).toEqual([
      L.migratePendingFolder, source + ".bak.cleanup", L.migrateTarget, alias, "busy",
    ]);
  } else {
    expect(toast.success).toHaveBeenCalledWith(mode === "retry" ? L.migrateRollbackDone : L.migrateFinishDone, { channel });
  }
});

it("keeps migration notices separate across retries and clears the recovered pair", async () => {
  const L=t();
  vi.mocked(api.migrateStatus).mockResolvedValue(cutoverWire);
  vi.mocked(api.migrateRollback)
    .mockResolvedValueOnce({ok:false,message:null,recovery:{restored:false,backup:"saved",target:"target"}})
    .mockResolvedValueOnce({ok:true,message:null});
  render(<MigratePanel onClose={vi.fn()}/>);
  type();
  const retry = async () => {
    await waitFor(()=>expect(screen.getByRole("button",{name:L.migrateRollback})).toHaveProperty("disabled",false));
    fireEvent.click(screen.getByRole("button",{name:L.migrateRollback}));
  };
  await retry();
  await waitFor(()=>expect(toast.error).toHaveBeenCalledOnce());
  const channel=vi.mocked(toast.error).mock.calls[0]![1]?.channel;
  expect(channel).toBeTruthy();
  await retry();
  await waitFor(()=>expect(toast.success).toHaveBeenCalledWith(L.migrateRollbackDone,{channel}));
});

it.each(["zh","en"] as const)("preserves path punctuation in rollback notices in %s",async lang=>{
  setLang(lang);
  const L=t();
  const backup="D:\\Apps, Old.bak";
  const exact="D:\\Files,  archive; and the target remains at here.bak";
  const target="E:\\Tools, Active";
  vi.mocked(api.migrateStatus).mockResolvedValue(cutoverWire);
  for (const suffix of [
    "the junction was restored and the backup remains at "+backup,
    "the junction could not be verified after restoration. The backup remains at "+backup+" and the target remains at "+target,
  ]) vi.mocked(api.migrateRollback).mockResolvedValueOnce({ok:false,message:"admission refused: migration_library_changed; "+suffix});
  vi.mocked(api.migrateRollback).mockResolvedValueOnce({ok:false,message:"admission refused: migration_library_changed", recovery:{restored:false,backup:exact,target}});
  render(<MigratePanel onClose={vi.fn()}/>);
  type();
  for (let i=0; i<3; ++i) {
    await waitFor(()=>expect(screen.getByRole("button",{name:L.migrateRollback})).toHaveProperty("disabled",false));
    fireEvent.click(screen.getByRole("button",{name:L.migrateRollback}));
    await waitFor(()=>expect(toast.error).toHaveBeenCalledTimes(i+1));
  }
  const details=vi.mocked(toast.error).mock.calls.map(([,opts])=>opts?.detail);
  for (const detail of details) {
    expect(detail).toContain(L.migrateRejLibraryChanged);
    expect(detail).not.toMatch(/admission refused|migration_library_changed/);
  }
  expect(details[0]).toContain(backup);
  expect(details[0]).toContain(L.migrateLinkRestored);
  expect(details[1]).toContain(backup);
  expect(details[1]).toContain(target);
  expect(details[1]).toContain(L.migrateLinkUncertain);
  expect(vi.mocked(toast.error).mock.calls.map(([,opts])=>opts?.sticky)).toEqual([true,true,true]);
  expect(details[2]).toContain(exact);
  expect(details[2]).toContain(target);
});

it.each(["zh","en"] as const)("explains unsupported path characters without exposing raw codes in %s", async language=>{
  setLang(language);
  const rejections=["source_cmd_metachar","target_cmd_metachar","backup_cmd_metachar","backup_not_local_fixed","backup_ancestor_reparse","backup_is_reparse","backup_missing","backup_not_directory","target_missing","target_not_directory"];
  vi.mocked(api.migrateStatus).mockResolvedValue("idle");
  vi.mocked(api.migratePlan).mockResolvedValue({
    source:"C:\\R&D",target:"D:\\Photos 100%",ok:false,rejections,
    source_kb:0,source_kb_capped:false,file_count:0,target_free_kb:0,free_space_known:false
  });
  render(<MigratePanel onClose={vi.fn()}/>);
  type("C:\\R&D","D:\\Photos 100%");
  fireEvent.click(await screen.findByRole("button",{name:t().migrateStart}));
  await waitFor(()=>expect(api.migratePlan).toHaveBeenCalled());
  expect(api.migrateCopy).not.toHaveBeenCalled();
  expect(rejections.filter(code=>screen.queryByText(code)!==null)).toEqual([]);
  expect(screen.getByText(t().migrateRejSourceCharacters)).toBeTruthy();
  expect(screen.getByText(t().migrateRejTargetCharacters)).toBeTruthy();
});

it("renders plan rejections in the user's language", async () => {
  // Mount consumes the first (idle); the post-copy refreshState consumes
  // the standing "copied" answer, mirroring the real backend.
  vi.mocked(api.migrateStatus).mockResolvedValueOnce("idle").mockResolvedValue("copied");
  vi.mocked(api.migratePlan).mockResolvedValue({
    source: "C:\\src",
    target: "D:\\dst",
    ok: false,
    rejections: ["source_squirrel_updater", "source_tree_too_deep", "target_directory_permissions_differ", "made_up_code"],
    source_kb: 0,
    source_kb_capped: false,
    file_count: 0,
    target_free_kb: 0,
    free_space_known: true,
  });
  render(<MigratePanel onClose={vi.fn()} />);
  type();
  fireEvent.click(await screen.findByRole("button", { name: t().migrateStart }));
  await waitFor(() => expect(api.migratePlan).toHaveBeenCalled());
  const L = t();
  await waitFor(() =>
    expect(screen.getByText(L.migrateRejSquirrel)).toBeTruthy(),
  );
  expect(screen.getByText(L.migrateRejTreeTooDeep)).toBeTruthy();
  expect(screen.getByText(L.migrateRejDirectoryPermissionsDiffer)).toBeTruthy();
  expect(api.migrateCopy).not.toHaveBeenCalled();
  // Unknown codes fall back to the raw code instead of disappearing.
  expect(screen.getByText("made_up_code")).toBeTruthy();
});

it.each(["zh", "en"] as const)("waits for the current path and retries status in %s", async language => {
  setLang(language);
  const L = t();
  let finishOld!: (state: Awaited<ReturnType<typeof api.migrateStatus>>) => void;
  vi.mocked(api.migrateStatus)
    .mockImplementationOnce(() => new Promise(resolve => { finishOld = resolve; }))
    .mockRejectedValueOnce(new Error("status could not be read"))
    .mockResolvedValueOnce("recovery_pending");
  render(<MigratePanel initialSource={"C:\\old"} initialTarget={"D:\\target"} onClose={vi.fn()} />);
  expect(screen.getByRole("status").textContent).toBe(L.migrateStatusChecking);
  expect(screen.queryByRole("button", { name: L.migrateStart })).toBeNull();
  await waitFor(() => expect(api.migrateStatus).toHaveBeenCalledOnce());
  fireEvent.change(screen.getByLabelText(L.migrateSource), { target: { value: "C:\\current" } });
  expect((await screen.findByRole("alert")).textContent).toContain(L.migrateStatusUnavailable);
  await act(async () => finishOld("cutover"));
  expect(screen.queryByRole("button", { name: L.migrateFinish })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: L.retry }));
  expect(await screen.findByRole("button", { name: L.migrateRecover })).toBeTruthy();
  expect(api.migrateStatus).toHaveBeenLastCalledWith("C:\\current", "D:\\target");
  expect(api.beginMigrateCopy).not.toHaveBeenCalled();
  expect(api.migratePlan).not.toHaveBeenCalled();
});

it.each(["zh", "en"] as const)("localizes cutover refusals in %s", async language => {
  setLang(language);
  const L = t();
  vi.mocked(api.migrateStatus).mockResolvedValue("copied");
  const refusal = { ok: false, junction: "C:\\src", backup: "", rolled_back: false };
  vi.mocked(api.migrateCutover)
    .mockResolvedValueOnce({ ...refusal, error: "target_efs_unsupported" })
    .mockResolvedValueOnce({ ...refusal, error: "source_directory_streams_unsupported" })
    .mockResolvedValueOnce({ ...refusal, error: "migration_compressed_unsupported" })
    .mockResolvedValueOnce({ ...refusal, error: "migration_case_sensitive_unsupported" })
    .mockResolvedValueOnce({ ...refusal, error: "admission refused: migration_volume_unsupported" });
  render(<MigratePanel onClose={vi.fn()} initialSource="C:\\src" initialTarget="D:\\dst" />);

  for (const detail of [L.migrateRejTargetEfs, L.migrateRejDirectoryStreams, L.migrateRejCompression, L.migrateRejCaseSensitive, L.migrateRejVolumeType]) {
    fireEvent.click(await screen.findByRole("button", { name: L.migrateCutover }));
    await waitFor(() => expect(toast.error).toHaveBeenLastCalledWith(L.migrateCutoverFailed, { detail }));
    await waitFor(() => expect(screen.getByRole<HTMLButtonElement>("button", { name: L.migrateCutover }).disabled).toBe(false));
  }
});

it("shows pending permissions and a capped size estimate in the plan", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValue("idle");
  vi.mocked(api.migratePlan).mockResolvedValue({
    source: "C:\\src", target: "D:\\dst", ok: true, rejections: [],
    source_kb: 10, source_kb_capped: true, file_count: 2,
    target_free_kb: 10_000_000, free_space_known: true, root_permissions_pending: true,
  });
  vi.mocked(api.migrateCopy).mockResolvedValue({
    files: 2, source_kb: 10, files_capped: false, reparse_skipped: [],
  });
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type();
  fireEvent.click(await screen.findByRole("button", { name: L.migrateStart }));
  await waitFor(() => expect(api.migratePlan).toHaveBeenCalled());
  expect(await screen.findByText(L.migratePlanEstimate)).toBeTruthy();
  expect(screen.getByRole("status").textContent).toContain(L.migratePlanEstimate);
  expect(screen.getByRole("status").textContent).toContain(L.migrateRootPermissionsPending);
  await waitFor(() => expect(screen.getByLabelText(L.migrateSource)).toHaveProperty("disabled", false));
});

it("reports a cutover IPC rejection and refreshes the state afterwards", async () => {
  vi.mocked(api.migrateStatus)
    .mockResolvedValueOnce("copied")
    .mockResolvedValue(cutoverWire);
  vi.mocked(api.migrateCutover).mockRejectedValue(new Error("worker died"));
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type();
  await waitFor(() => {
    const step = screen.getByRole("list", { name: L.introSteps }).querySelector('[aria-current="step"]');
    if (!step || !step.textContent?.includes(L.stepCutover)) {
      throw new Error("cutover step must become current");
    }
  }, { timeout: 3000 });
  fireEvent.click(screen.getByRole("button", { name: L.migrateCutover }));
  await waitFor(() => expect(api.migrateCutover).toHaveBeenCalled());
  // The rejection reaches the user as an error toast instead of an
  // unhandled promise, and the status probe runs afterwards so the panel
  // is not stuck on a stale step.
  await waitFor(() => expect(toast.error).toHaveBeenCalled());
  expect(vi.mocked(toast.error).mock.calls[0]?.[0]).toBeTruthy();
  await waitFor(() => expect(api.migrateStatus).toHaveBeenCalledTimes(2));
});

it("gates destructive phases on the derived state and confirms cutover", async () => {
  // Mount sees "copied"; the post-cutover refreshState sees "cutover".
  vi.mocked(api.migrateStatus)
    .mockResolvedValueOnce("copied")
    .mockResolvedValue(cutoverWire);
  vi.mocked(api.migrateCutover).mockResolvedValue({
    ok: true,
    junction: "C:\\src",
    backup: "C:\\src.bak",
    rolled_back: false,
    error: null,
  });
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type();
  // The status probe is debounced (300 ms) — poll for the stepper's current
  // step (copy done -> cutover is next) instead of a sync query.
  await waitFor(() => {
    const step = screen.getByRole("list", { name: L.introSteps }).querySelector('[aria-current="step"]');
    if (!step || !step.textContent?.includes(L.stepCutover)) {
      throw new Error("cutover step must become current after the copy");
    }
  }, { timeout: 3000 });
  const cutover = screen.getByRole("button", { name: L.migrateCutover });
  expect(cutover).toHaveProperty("disabled", false);
  // In the copied state the finish is not offered at all (single CTA).
  expect(screen.queryByRole("button", { name: L.migrateFinish })).toBeNull();
  fireEvent.click(cutover);
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalled());
  await waitFor(() => expect(api.migrateCutover).toHaveBeenCalled());
  await waitFor(() => expect(toast.success).toHaveBeenCalled());
  // After the cutover the single CTA becomes the finish; rollback appears.
  await waitFor(() => {
    const finish = screen.getByRole("button", { name: L.migrateFinish });
    if (finish.hasAttribute("disabled")) throw new Error("finish must unlock after the cutover");
  });
  expect(screen.getByRole("button", { name: L.migrateRollback })).toBeTruthy();
});

it("the primary path starts from idle: plan ok enables the copy button", async () => {
  // Regression: the copy gate once required state === "copied", which locked
  // a first-run user out of the very first copy.
  // Mount consumes the first (idle); the post-copy refreshState consumes
  // the standing "copied" answer, mirroring the real backend.
  vi.mocked(api.migrateStatus).mockResolvedValueOnce("idle").mockResolvedValue("copied");
  vi.mocked(api.migratePlan).mockResolvedValue({
    source: "C:\\src", target: "D:\\dst", ok: true,
    rejections: [], source_kb: 10, source_kb_capped: false, file_count: 2, target_free_kb: 10_000_000, free_space_known: true,
  });
  vi.mocked(api.migrateCopy).mockResolvedValue({
    files: 2, source_kb: 10, files_capped: false, reparse_skipped: [],
  });
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type();
  fireEvent.click(await screen.findByRole("button", { name: L.migrateStart }));
  // The wizard flows straight into the copy; wait for it to complete.
  await waitFor(() => expect(api.migrateCopy).toHaveBeenCalled());
  expect(api.beginMigrateCopy).toHaveBeenCalledWith("C:\\src", "D:\\dst");
  expect(api.migrateCopy).toHaveBeenCalledWith(41);
  await waitFor(() => expect(toast.success).toHaveBeenCalled());
  // After the copy lands the derived state is "copied": cutover unlocks.
  await waitFor(() => {
    const cutover = screen.getByRole("button", { name: L.migrateCutover });
    if (cutover.hasAttribute("disabled")) throw new Error("cutover must unlock");
  });
});

it("reports an automatic rollback as an error with the server reason", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValue("copied");
  vi.mocked(api.migrateCutover).mockResolvedValue({
    ok: false,
    junction: "C:\\src",
    backup: "C:\\src.bak",
    rolled_back: true,
    error: "junction creation failed: boom",
  });
  render(<MigratePanel onClose={vi.fn()} />);
  type();
  await waitFor(() => {
    const cutover = screen.getByRole("button", { name: t().migrateCutover });
    if (cutover.hasAttribute("disabled")) throw new Error("not ready");
  });
  fireEvent.click(screen.getByRole("button", { name: t().migrateCutover }));
  await waitFor(() => expect(toast.error).toHaveBeenCalled());
  expect(vi.mocked(toast.error).mock.calls[0]![0]).toBe(t().migrateRolledBack);
});

it("prefills the source handed over by the disk overview triage", () => {
  vi.mocked(api.migrateStatus).mockResolvedValue("idle");
  render(
    <MigratePanel onClose={vi.fn()} initialSource={"C:\\Program Files\\Lenovo"} />,
  );
  expect(screen.getByLabelText(t().migrateSource)).toHaveProperty(
    "value",
    "C:\\Program Files\\Lenovo",
  );
});

it.each(["zh","en"] as const)("explains protected locations throughout migration in %s", async lang => {
  setLang(lang);
  const L=t();
  const reason="admission refused: source_protected_tree,backup_protected_tree";
  vi.mocked(api.migrateStatus).mockResolvedValue(cutoverWire);
  vi.mocked(api.migrateFinish).mockRejectedValueOnce(new Error(reason))
    .mockRejectedValueOnce("refusing to finish: target_protected_tree");
  vi.mocked(api.migrateRollback).mockResolvedValueOnce({ok:false, message:"refusing to roll back: backup_protected_tree"})
    .mockResolvedValueOnce({ok:false, message:"admission refused: migration_library_changed"});
  render(<MigratePanel onClose={vi.fn()}/>);
  type();
  for (const [i, name] of [L.migrateFinish, L.migrateFinish, L.migrateRollback, L.migrateRollback].entries()){
    await waitFor(()=>expect(screen.getByRole("button",{name})).toHaveProperty("disabled",false));
    fireEvent.click(screen.getByRole("button",{name}));
    await waitFor(()=>expect(toast.error).toHaveBeenCalledTimes(i+1));
  }
  const messages = [L.migrateRejProtected, L.migrateRejTargetProtected, L.migrateRejProtected, L.migrateRejLibraryChanged];
  for (const [i, call] of vi.mocked(toast.error).mock.calls.entries()) {
    const text = JSON.stringify(call);
    expect(text).not.toMatch(/admission refused|protected_tree|migration_library_changed/);
    expect(text).toContain(messages[i]);
  }
});

it("finish confirms, verifies and reports the removed backup", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValue(cutoverWire);
  vi.mocked(api.migrateFinish).mockResolvedValue({ removed_bak: true, missing_in_target: [] });
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type();
  await waitFor(() => {
    const finish = screen.getByRole("button", { name: L.migrateFinish });
    if (finish.hasAttribute("disabled")) throw new Error("finish must unlock in the cutover state");
  });
  fireEvent.click(screen.getByRole("button", { name: L.migrateFinish }));
  await waitFor(() => expect(api.migrateFinish).toHaveBeenCalledWith("C:\\src", "D:\\dst", true));
  await waitFor(() => expect(toast.success).toHaveBeenCalledWith(L.migrateFinishDone, { channel:JSON.stringify(["migration","c:\\src","d:\\dst"]) }));
});

it("finish reports the verification refusal with the missing files", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValue(cutoverWire);
  vi.mocked(api.migrateFinish).mockResolvedValue({
    removed_bak: false,
    missing_in_target: ["db.sqlite"],
  });
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type();
  await waitFor(() => {
    const finish = screen.getByRole("button", { name: L.migrateFinish });
    if (finish.hasAttribute("disabled")) throw new Error("finish must unlock in the cutover state");
  });
  fireEvent.click(screen.getByRole("button", { name: L.migrateFinish }));
  await waitFor(() => expect(toast.error).toHaveBeenCalled());
  expect(vi.mocked(toast.error).mock.calls[0]![0]).toBe(L.migrateFinishRefused);
});

it("a refused confirm leaves the disk untouched", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValue("copied");
  vi.mocked(requestConfirmEx).mockResolvedValue({ ok: false, checked: false });
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type();
  await waitFor(() => {
    const cutover = screen.getByRole("button", { name: L.migrateCutover });
    if (cutover.hasAttribute("disabled")) throw new Error("not ready");
  });
  fireEvent.click(screen.getByRole("button", { name: L.migrateCutover }));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalled());
  expect(api.migrateCutover).not.toHaveBeenCalled();
});

it("rollback reports a restored source", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValue(cutoverWire);
  vi.mocked(api.migrateRollback).mockResolvedValue({ ok: true, message: null });
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type();
  await waitFor(() => {
    const rb = screen.getByRole("button", { name: L.migrateRollback });
    if (rb.hasAttribute("disabled")) throw new Error("rollback must be clickable");
  });
  fireEvent.click(screen.getByRole("button", { name: L.migrateRollback }));
  await waitFor(() => expect(api.migrateRollback).toHaveBeenCalledWith("C:\\src", "D:\\dst"));
  await waitFor(() => expect(toast.success).toHaveBeenCalledWith(L.migrateRollbackDone,
    { channel:JSON.stringify(["migration","c:\\src","d:\\dst"]) }));
});

it("restores an interrupted migration only through the recovery action", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValueOnce("recovery_pending").mockResolvedValue("copied");
  vi.mocked(api.migrateRecover).mockResolvedValue({ ok: true, message: null });
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type();
  const restore = await screen.findByRole("button", { name: L.migrateRecover });
  expect(screen.getByRole("alert").textContent).toContain(L.migrateRecoveryPending);
  expect(screen.queryByRole("button", { name: L.migrateRollback })).toBeNull();
  fireEvent.click(restore);
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledWith(expect.objectContaining({
    message: expect.stringContaining(L.migrateRecoverConfirm),
  })));
  await waitFor(() => expect(api.migrateRecover).toHaveBeenCalledWith("C:\\src", "D:\\dst"));
  expect(api.migrateRollback).not.toHaveBeenCalled();
  await screen.findByRole("button", { name: L.migrateCutover });
});

it("offers manual guidance when migration paths conflict", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValue("inconsistent");
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type();
  await screen.findByText(L.migrateStateInconsistent);
  expect(screen.queryByRole("button", { name: L.migrateRecover })).toBeNull();
  expect(screen.getByRole("button", { name: L.migrateStart })).toHaveProperty("disabled", true);
});

it.each(["zh","en"] as const)("blocks a second claim on a migration destination in %s", async lang => {
  setLang(lang);
  const src="C:\\Other";
  const dst="D:\\Used";
  vi.mocked(api.migrateStatus).mockResolvedValue("idle");
  const blocked={source:src,target:dst,ok:false,source_kb:0,source_kb_capped:false,file_count:0,
    target_free_kb:0,free_space_known:false};
  const cases = [
    ["target_migration_conflict",lang==="zh"?"源目录或目标目录与其他迁移重叠":"The source or destination overlaps another move"],
    ["target_migration_unverified",lang==="zh"?"无法核实迁移记录":"Could not verify the move history"],
    ["target_migration_capacity",lang==="zh"?"迁移记录已满":"Move history is full"],
    ["migration_record_store",lang==="zh"?"迁移记录目录":"move history folder"],
  ] as const;
  render(<MigratePanel onClose={vi.fn()}/>);
  type(src,dst);
  for (const [code, message] of cases) {
    vi.mocked(api.migratePlan).mockResolvedValueOnce({...blocked,rejections:[code]});
    const button=await screen.findByRole("button",{name:t().migrateStart});
    await waitFor(()=>expect(button).toHaveProperty("disabled",false));
    fireEvent.click(button);
    await waitFor(()=>expect(screen.getByRole("alert").textContent).toContain(message));
    expect(screen.getByLabelText(t().migrateTarget)).toHaveProperty("disabled",false);
    expect(api.migrateCopy).not.toHaveBeenCalled();
    expect(api.migrateCutover).not.toHaveBeenCalled();
    expect(api.migrateFinish).not.toHaveBeenCalled();
  }
  expect(api.cancelMigrateCopy).toHaveBeenCalledTimes(cases.length);
  fireEvent.change(screen.getByLabelText(t().migrateTarget),{target:{value:"D:\\Independent"}});
  expect(screen.queryByRole("alert")).toBeNull();
  expect(await screen.findByRole("button",{name:t().migrateStart})).toBeTruthy();
});


it.each(["zh","en"] as const)("shows the move history refusal before offering a switch in %s",async lang=>{
  setLang(lang);
  const refusal={reason:"migration_record_store"} as const;
  vi.mocked(api.migrateStatus).mockResolvedValue(refusal);
  render(<MigratePanel onClose={vi.fn()}/>);
  type();
  expect(await screen.findByText(t().migrateRecordStore)).toBeTruthy();
  expect(screen.queryByRole("button",{name:t().migrateCutover})).toBeNull();
  expect(screen.getByRole("button",{name:t().migrateStart})).toHaveProperty("disabled",true);
  expect(api.migrateCopy).not.toHaveBeenCalled();
  expect(api.migrateCutover).not.toHaveBeenCalled();
});

it("cancels a pending plan before dispatching a copy", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValue("idle");
  let rejectPlan!: (error: Error) => void;
  vi.mocked(api.migratePlan).mockImplementationOnce(() => new Promise((_resolve, reject) => { rejectPlan = reject; }));
  render(<MigratePanel onClose={vi.fn()} />);
  type();
  fireEvent.click(await screen.findByRole("button", { name: t().migrateStart }));
  const cancel = await screen.findByRole("button", { name: t().migrateCancelCopy });
  expect(api.migratePlan).toHaveBeenCalledExactlyOnceWith("C:\\src", "D:\\dst", 41);
  expect(screen.getByRole("listitem", { current: "step" }).textContent).toContain(t().stepPlan);
  expect(screen.getByText(t().migrateCheckingPlan)).toBeTruthy();
  fireEvent.click(cancel);
  expect(api.cancelMigrateCopy).toHaveBeenCalledExactlyOnceWith(41);
  rejectPlan(new Error("migrate:cancelled"));
  await waitFor(() => expect(toast.info).toHaveBeenCalledWith(t().migrateCancelled));
  expect(api.migrateCopy).not.toHaveBeenCalled();
  expect(api.migrateStatus).toHaveBeenCalledOnce();
});

it("releases an unstarted copy when the plan wins the race with a failed cancel request", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValue("idle");
  let complete!: (value: Awaited<ReturnType<typeof api.migratePlan>>) => void;
  let rejectCancel!: (reason: Error) => void;
  vi.mocked(api.migratePlan).mockImplementationOnce(() => new Promise(resolve => { complete = resolve; }));
  vi.mocked(api.cancelMigrateCopy).mockImplementationOnce(() => new Promise((_resolve, reject) => { rejectCancel = reject; }));
  render(<MigratePanel onClose={vi.fn()} />);
  type();
  const L = t();
  fireEvent.click(await screen.findByRole("button", { name: L.migrateStart }));
  fireEvent.click(await screen.findByRole("button", { name: L.migrateCancelCopy }));
  await act(async () => {
    complete({ source: "C:\\src", target: "D:\\dst", ok: true, rejections: [], source_kb: 1,
      source_kb_capped: false, file_count: 1, target_free_kb: 1000, free_space_known: true });
    rejectCancel(new Error("cancel call did not reach the worker"));
  });
  await waitFor(() => expect(api.cancelMigrateCopy).toHaveBeenCalledTimes(2));
  expect(api.migrateCopy).not.toHaveBeenCalled();
  expect(toast.info).toHaveBeenCalledWith(L.migrateCancelled);
});

it("reopens the same copy with its own cancel action until it settles", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValue("idle");
  vi.mocked(api.migratePlan).mockResolvedValue({
    source: "C:\\src", target: "D:\\dst", ok: true,
    rejections: [], source_kb: 10, source_kb_capped: false, file_count: 2, target_free_kb: 10_000_000, free_space_known: true,
  });
  let release!: () => void;
  vi.mocked(api.migrateCopy).mockImplementation(
    () =>
      new Promise((_resolve, reject) => {
        release = () => reject(new Error("migrate:cancelled"));
      }),
  );
  vi.mocked(api.cancelMigrateCopy).mockResolvedValue(undefined);
  const onClose = vi.fn();
  const original = render(<MigratePanel onClose={onClose} />);
  type();
  fireEvent.click(await screen.findByRole("button", { name: t().migrateStart }));
  await screen.findByRole("button", { name: t().migrateCancelCopy });
  expect(screen.getByRole("listitem", { current: "step" }).textContent).toContain(t().stepCopy);
  fireEvent.click(screen.getByRole("button", { name: t().navBack }));
  expect(onClose).toHaveBeenCalledOnce();
  original.unmount();

  render(<MigratePanel onClose={vi.fn()} initialSource={"C:\\different-source"} initialTarget={"D:\\different-target"} />);
  const source = screen.getByLabelText(t().migrateSource);
  const target = screen.getByLabelText(t().migrateTarget);
  expect(source).toHaveProperty("value", "C:\\src");
  expect(target).toHaveProperty("value", "D:\\dst");
  expect(source).toHaveProperty("disabled", true);
  expect(target).toHaveProperty("disabled", true);
  expect(screen.getByRole("button", { name: t().migrateWorking })).toHaveProperty("disabled", true);
  expect(api.beginMigrateCopy).toHaveBeenCalledOnce();
  const cancel = screen.getByRole("button", { name: t().migrateCancelCopy });
  cancel.focus();
  fireEvent.click(cancel);
  expect(api.cancelMigrateCopy).toHaveBeenCalledExactlyOnceWith(41);
  expect(cancel).toHaveProperty("disabled", true);
  release();
  await waitFor(() => expect(toast.info).toHaveBeenCalledWith(t().migrateCancelled));
  await waitFor(() => expect(source).toHaveProperty("disabled", false));
  expect(source).toHaveProperty("value", "C:\\different-source");
  expect(target).toHaveProperty("value", "D:\\different-target");
  expect(api.beginMigrateCopy).toHaveBeenCalledOnce();
  vi.mocked(api.beginMigrateCopy).mockResolvedValueOnce(42);
  vi.mocked(api.migrateCopy).mockResolvedValueOnce({
    files: 1, source_kb: 1, files_capped: false, reparse_skipped: [],
  });
  const start = await screen.findByRole("button", { name: t().migrateStart });
  await waitFor(() => expect(document.activeElement).toBe(start));
  fireEvent.click(start);
  await waitFor(() => expect(api.migrateCopy).toHaveBeenLastCalledWith(42));
  expect(api.beginMigrateCopy).toHaveBeenLastCalledWith("C:\\different-source", "D:\\different-target");
  await waitFor(() => expect(source).toHaveProperty("disabled", false));
  expect(api.cancelMigrateCopy).toHaveBeenCalledExactlyOnceWith(41);
});

it("warns instead of pretending to be fresh when the state is inconsistent", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValue("inconsistent");
  render(<MigratePanel onClose={vi.fn()} />);
  type();
  expect(await screen.findByRole("alert")).toBeTruthy();
  expect(screen.getByRole("alert").textContent).toBe(t().migrateStateInconsistent);
});

it("drops a stale status answer that arrives after a newer one", async () => {
  // The status probe runs on the blocking pool shared with every scan, so a
  // slow answer for an old path pair can land after a newer one and must not
  // drive the wizard.
  let releaseStale!: (v: MigrationState) => void;
  let firstProbe = true;
  vi.mocked(api.migrateStatus).mockImplementation(() => {
    if (firstProbe) {
      firstProbe = false;
      return new Promise<MigrationState>((resolve) => {
        releaseStale = resolve;
      });
    }
    return Promise.resolve("cutover");
  });
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type("C:\\src", "D:\\dst");
  await waitFor(() => expect(api.migrateStatus).toHaveBeenCalledTimes(1), { timeout: 3000 });
  type("C:\\src", "E:\\dst2");
  await waitFor(() => expect(api.migrateStatus).toHaveBeenCalledTimes(2), { timeout: 3000 });
  await waitFor(() => {
    const step = screen
      .getByRole("list", { name: L.introSteps })
      .querySelector('[aria-current="step"]');
    // In the cutover state the next action — the finish — is the current step.
    if (!step || !step.textContent?.includes(L.stepFinish)) {
      throw new Error("the newest answer (cutover) must drive the stepper");
    }
  }, { timeout: 3000 });
  // The stale answer for the old path pair arrives now: it must be dropped.
  releaseStale("copied");
  await waitFor(() => {
    const step = screen
      .getByRole("list", { name: L.introSteps })
      .querySelector('[aria-current="step"]');
    if (!step || !step.textContent?.includes(L.stepFinish)) {
      throw new Error("a stale answer must not overwrite the newest state");
    }
  }, { timeout: 1000 });
});

it("invalidates migration actions as soon as either path changes", async () => {
  let release!: (state: MigrationState) => void;
  vi.mocked(api.migrateStatus).mockResolvedValueOnce("cutover")
    .mockImplementationOnce(() => new Promise(resolve => { release = resolve; }));
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type();
  await screen.findByRole("button", { name: L.migrateFinish });
  fireEvent.change(screen.getByLabelText(L.migrateTarget), { target: { value: "E:\\elsewhere" } });
  expect(screen.queryByRole("button", { name: L.migrateFinish })).toBeNull();
  expect(screen.queryByRole("button", { name: L.migrateRollback })).toBeNull();
  await waitFor(() => expect(api.migrateStatus).toHaveBeenCalledWith("C:\\src", "E:\\elsewhere"));
  fireEvent.change(screen.getByLabelText(L.migrateSource), { target: { value: "" } });
  await act(async () => release("cutover"));
  expect(screen.queryByRole("button", { name: L.migrateFinish })).toBeNull();
  expect(screen.getByRole("button", { name: L.migrateStart })).toHaveProperty("disabled", true);
  expect(api.migrateFinish).not.toHaveBeenCalled();
  expect(api.migrateRollback).not.toHaveBeenCalled();
});

it("keeps the confirmed migration path pair locked until the action ends", async () => {
  let accept!: (result: { ok: boolean; checked: boolean }) => void;
  vi.mocked(api.migrateStatus).mockResolvedValue("cutover");
  vi.mocked(api.migrateFinish).mockResolvedValue({ removed_bak: true, missing_in_target: [] });
  vi.mocked(requestConfirmEx).mockImplementationOnce(() => new Promise(resolve => { accept = resolve; }));
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type();
  fireEvent.click(await screen.findByRole("button", { name: L.migrateFinish }));
  expect(requestConfirmEx).toHaveBeenCalledWith(expect.objectContaining({
    message: `${L.migrateFinishConfirm}\n${L.migrateSource}: C:\\src\n${L.migrateTarget}: D:\\dst`,
  }));
  expect(screen.getByLabelText(L.migrateSource)).toHaveProperty("disabled", true);
  const target = screen.getByLabelText(L.migrateTarget);
  expect(target).toHaveProperty("disabled", true);
  fireEvent.change(target, { target: { value: "E:\\elsewhere" } });
  await act(async () => accept({ ok: true, checked: false }));
  expect(api.migrateFinish).toHaveBeenCalledWith("C:\\src", "D:\\dst", true);
  expect(target).toHaveProperty("value", "D:\\dst");
  expect(target).toHaveProperty("disabled", false);
});

it("shows remaining old files after an interrupted finish and retries without offering rollback", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValueOnce("cutover")
    .mockRejectedValueOnce(new Error("status unavailable"))
    .mockResolvedValue("finished");
  vi.mocked(api.migrateFinish).mockRejectedValueOnce("migrate:cleanup_pending: old copy is locked")
    .mockResolvedValueOnce({ removed_bak: true, missing_in_target: [] });
  render(<MigratePanel onClose={vi.fn()} />);
  const L = t();
  type();
  fireEvent.click(await screen.findByRole("button", { name: L.migrateFinish }));
  expect(await screen.findByRole("alert")).toHaveProperty("textContent", L.migrateCleanupPending);
  expect(screen.queryByRole("button", { name: L.migrateRollback })).toBeNull();
  expect(toast.success).not.toHaveBeenCalled();
  const retry = screen.getByRole("button", { name: L.migrateRetryCleanup });
  await waitFor(() => expect(retry).toHaveProperty("disabled", false));
  fireEvent.click(retry);
  await waitFor(() => expect(api.migrateFinish).toHaveBeenCalledTimes(2));
  expect(requestConfirmEx).toHaveBeenLastCalledWith(expect.objectContaining({ confirmLabel: L.migrateRetryCleanup }));
  expect(toast.success).toHaveBeenCalledWith(L.migrateFinishDone, { channel:JSON.stringify(["migration","c:\\src","d:\\dst"]) });
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
});

const running = { source: "C:\\running", target: "D:\\running" };
const picked = { source: "C:\\picked", target: "D:\\picked" };

/**
 * Starts a copy on the running pair and leaves it in flight. The panel-level
 * operation outlives the component, so every caller must settle it again.
 */
async function startRunningCopy() {
  vi.mocked(api.migrateStatus).mockImplementation(async (source: string) => source === running.source ? "idle" : "cutover");
  vi.mocked(api.migratePlan).mockResolvedValue({
    source: running.source, target: running.target, ok: true, rejections: [],
    source_kb: 1, source_kb_capped: false, file_count: 1, target_free_kb: 1000, free_space_known: true,
  });
  let release!: () => void;
  vi.mocked(api.migrateCopy).mockImplementation(
    () => new Promise((_resolve, reject) => { release = () => reject(new Error("migrate:cancelled")); }),
  );
  const panel = render(<MigratePanel onClose={vi.fn()} initialSource={running.source} initialTarget={running.target} />);
  fireEvent.click(await screen.findByRole("button", { name: t().migrateStart }));
  await screen.findByRole("button", { name: t().migrateCancelCopy });
  panel.unmount();
  return async () => {
    await act(async () => { release(); });
    // Let the finished operation clear before the next test mounts a panel.
    await waitFor(() => expect(screen.queryByRole("button", { name: t().migrateCancelCopy })).toBeNull());
  };
}

it.each(["zh", "en"] as const)(
  "an explicitly picked migration keeps its own paths and never shows the running task's controls (%s)",
  async language => {
    setLang(language);
    const L = t();
    const settle = await startRunningCopy();
    try {
      // The user picks another pending migration while the first one is copying.
      const second = render(
        <MigratePanel onClose={vi.fn()} initialSource={picked.source} initialTarget={picked.target} explicit />,
      );
      expect(screen.getByLabelText(L.migrateSource)).toHaveProperty("value", picked.source);
      expect(screen.getByLabelText(L.migrateTarget)).toHaveProperty("value", picked.target);
      // Nothing of the running task leaks into this view: no cancel control, no
      // copy status, and every action stays disabled until that task ends.
      expect(screen.queryByRole("button", { name: L.migrateCancelCopy })).toBeNull();
      expect(screen.queryByText(L.migrateCopying)).toBeNull();
      expect(screen.queryByRole("button", { name: L.migrateWorking })).toBeNull();
      const status = screen.getAllByRole("status").map(node => node.textContent).join("\n");
      expect(status).toContain(L.migrateAnotherRunning(running.source, running.target));
      // The picked pair is probed, not the running one.
      await waitFor(() => expect(api.migrateStatus).toHaveBeenLastCalledWith(picked.source, picked.target));
      await waitFor(() => expect(screen.getByRole("button", { name: L.migrateFinish })).toHaveProperty("disabled", true));
      expect(api.beginMigrateCopy).toHaveBeenCalledExactlyOnceWith(running.source, running.target);
      expect(api.cancelMigrateCopy).not.toHaveBeenCalled();

      // The waiting result was read while another task could change this pair.
      // Do not reuse it even briefly, or schedule a second deferred probe.
      let resolveStatus!: (state: MigrationState) => void;
      const refreshed = new Promise<MigrationState>(resolve => { resolveStatus = resolve; });
      const statusMock = vi.mocked(api.migrateStatus);
      const reads = () => statusMock.mock.calls.filter(([source]) => source === picked.source).length;
      const previousReads = reads();
      statusMock.mockImplementation((source) => source === picked.source ? refreshed : Promise.resolve("idle"));
      await settle();
      expect(screen.getByText(L.migrateStatusChecking)).toBeTruthy();
      expect(screen.queryByRole("button", { name: L.migrateFinish })).toBeNull();
      expect(screen.queryByRole("button", { name: L.migrateRollback })).toBeNull();
      await act(async () => { await new Promise(resolve => setTimeout(resolve, 350)); });
      expect(reads()).toBe(previousReads + 1);
      await act(async () => { resolveStatus("copied"); });
      expect(screen.getByRole("button", { name: L.migrateCutover })).toHaveProperty("disabled", false);
      expect(screen.getByLabelText(L.migrateSource)).toHaveProperty("value", picked.source);
      expect(screen.getByLabelText(L.migrateTarget)).toHaveProperty("value", picked.target);
      expect(screen.queryByRole("button", { name: L.migrateCancelCopy })).toBeNull();
      expect(screen.queryByText(L.migrateAnotherRunning(running.source, running.target))).toBeNull();
      second.unmount();
    } finally {
      await settle();
    }
  },
);

it.each(["zh", "en"] as const)(
  "the waiting notice can switch the panel to the running migration (%s)",
  async language => {
    setLang(language);
    const L = t();
    const settle = await startRunningCopy();
    try {
      const second = render(
        <MigratePanel onClose={vi.fn()} initialSource={picked.source} initialTarget={picked.target} explicit />,
      );
      fireEvent.click(screen.getByRole("button", { name: L.migrateShowRunning }));
      expect(screen.getByLabelText(L.migrateSource)).toHaveProperty("value", running.source);
      expect(screen.getByLabelText(L.migrateTarget)).toHaveProperty("value", running.target);
      expect(screen.getByRole("button", { name: L.migrateCancelCopy })).toBeTruthy();
      expect(screen.queryByText(L.migrateAnotherRunning(running.source, running.target))).toBeNull();
      await settle();
      // The panel stays on the pair the user switched to after it settles.
      await waitFor(() => expect(screen.getByLabelText(L.migrateSource)).toHaveProperty("value", running.source));
      expect(screen.getByLabelText(L.migrateTarget)).toHaveProperty("value", running.target);
      second.unmount();
    } finally {
      await settle();
    }
  },
);

/** Like `startRunningCopy`, with the copy ending the given way. */
async function runCopy(outcome: "cancelled" | "completed") {
  vi.mocked(api.migrateStatus).mockImplementation(async (source: string) => source === running.source ? "idle" : "cutover");
  vi.mocked(api.migratePlan).mockResolvedValue({
    source: running.source, target: running.target, ok: true, rejections: [],
    source_kb: 1, source_kb_capped: false, file_count: 1, target_free_kb: 1000, free_space_known: true,
  });
  let release!: () => void;
  vi.mocked(api.migrateCopy).mockImplementation(() => new Promise((resolve, reject) => {
    release = () => {
      if (outcome === "cancelled") reject(new Error("migrate:cancelled"));
      else resolve({ files: 1, source_kb: 1, files_capped: false, reparse_skipped: [] });
    };
  }));
  const panel = render(<MigratePanel onClose={vi.fn()} initialSource={running.source} initialTarget={running.target} />);
  fireEvent.click(await screen.findByRole("button", { name: t().migrateStart }));
  await screen.findByRole("button", { name: t().migrateCancelCopy });
  panel.unmount();
  return async () => {
    await act(async () => { release(); });
    await waitFor(() => expect(screen.queryByRole("button", { name: t().migrateCancelCopy })).toBeNull());
  };
}

// A panel switched onto the running migration used to stay on its last
// reading after that migration ended: no action, no way on.
it.each([
  ["zh", "cancelled"], ["zh", "completed"], ["en", "cancelled"], ["en", "completed"],
] as const)("switching to the running migration shows its end state once it settles (%s, %s)", async (language, outcome) => {
  setLang(language);
  const L = t();
  const settle = await runCopy(outcome);
  try {
    const status = vi.mocked(api.migrateStatus);
    // The picked pair's probe is still in flight when the user switches.
    let answerPicked!: (state: MigrationState) => void;
    // The panel that started the copy reads the same pair once as its copy
    // settles, while the cancel control is still up. A read issued after that
    // control is gone belongs to the panel under test.
    const calls: [source: string, copyStillRunning: boolean][] = [];
    status.mockImplementation(source => {
      calls.push([source, screen.queryByRole("button", { name: L.migrateCancelCopy }) !== null]);
      return source === picked.source
        ? new Promise(resolve => { answerPicked = resolve; })
        : Promise.resolve("idle");
    });
    const second = render(
      <MigratePanel onClose={vi.fn()} initialSource={picked.source} initialTarget={picked.target} explicit />,
    );
    await waitFor(() => expect(status.mock.calls.some(([source]) => source === picked.source)).toBe(true));
    fireEvent.click(screen.getByRole("button", { name: L.migrateShowRunning }));
    const ownReads = () => calls.filter(([source, copyStillRunning]) => source === running.source && !copyStillRunning).length;
    expect(ownReads()).toBe(0);
    await settle();
    // One read of the pair on screen, then the action it allows.
    await waitFor(() => expect(screen.getByRole("button", { name: L.migrateStart })).toHaveProperty("disabled", false));
    expect(ownReads()).toBe(1);
    expect(screen.queryByText(L.migrateStatusChecking)).toBeNull();
    await act(async () => { await new Promise(resolve => setTimeout(resolve, 350)); });
    expect(ownReads()).toBe(1);
    // The picked pair's late answer belongs to a view the user left.
    await act(async () => { answerPicked("cutover"); });
    expect(screen.queryByRole("button", { name: L.migrateFinish })).toBeNull();
    expect(screen.getByLabelText(L.migrateSource)).toHaveProperty("value", running.source);
    expect(api.migrateFinish).not.toHaveBeenCalled();
    second.unmount();
  } finally {
    await settle();
  }
});

it("a failed read after switching to the running migration offers a retry and keeps the pair", async () => {
  const L = t();
  const settle = await runCopy("cancelled");
  try {
    const status = vi.mocked(api.migrateStatus);
    status.mockImplementation(source => source === running.source
      ? Promise.reject(new Error("status unavailable"))
      : Promise.resolve("idle"));
    render(<MigratePanel onClose={vi.fn()} initialSource={picked.source} initialTarget={picked.target} explicit />);
    fireEvent.click(screen.getByRole("button", { name: L.migrateShowRunning }));
    await settle();
    expect(await screen.findByRole("button", { name: L.retry })).toBeTruthy();
    expect(screen.getByLabelText(L.migrateSource)).toHaveProperty("value", running.source);
    expect(screen.getByLabelText(L.migrateTarget)).toHaveProperty("value", running.target);
    status.mockResolvedValue("idle");
    fireEvent.click(screen.getByRole("button", { name: L.retry }));
    await waitFor(() => expect(screen.getByRole("button", { name: L.migrateStart })).toHaveProperty("disabled", false));
  } finally {
    await settle();
  }
});

// A panel that ran its own action re-probed the same pair once more after the
// action's read, and a failure of that second read replaced the confirmed
// result with "unavailable".
it.each([
  ["zh", "explicit", false], ["zh", "explicit", true], ["zh", "plain", false], ["zh", "plain", true],
  ["en", "explicit", false], ["en", "explicit", true], ["en", "plain", false], ["en", "plain", true],
] as const)("finishing a migration reads the status once and keeps the confirmed end state (%s, %s, interrupted=%s)", async (language, entry, interrupted) => {
  setLang(language);
  const L = t();
  const status = vi.mocked(api.migrateStatus);
  status.mockResolvedValueOnce("cutover").mockRejectedValue(new Error("status unavailable"));
  const report: Awaited<ReturnType<typeof api.migrateFinish>> = { removed_bak: true, missing_in_target: [] };
  vi.mocked(api.migrateFinish).mockImplementationOnce(async () => {
    if (interrupted) throw new Error("migrate:cleanup_pending: old copy is locked");
    return report;
  });
  render(
    <MigratePanel onClose={vi.fn()} initialSource={picked.source} initialTarget={picked.target} explicit={entry === "explicit"} />,
  );
  fireEvent.click(await screen.findByRole("button", { name: L.migrateFinish }));
  if (interrupted) expect((await screen.findByRole("alert")).textContent).toBe(L.migrateCleanupPending);
  else await waitFor(() => expect(toast.success).toHaveBeenCalledWith(L.migrateFinishDone, { channel:JSON.stringify(["migration","c:\\picked","d:\\picked"]) }));
  await act(async () => { await new Promise(resolve => setTimeout(resolve, 400)); });
  expect(status.mock.calls.filter(([source]) => source === picked.source)).toHaveLength(2);
  expect(screen.queryByText(L.migrateStatusUnavailable)).toBeNull();
  expect(screen.queryByRole("button", { name: L.retry })).toBeNull();
  expect(api.migrateFinish).toHaveBeenCalledTimes(1);
  if (interrupted) {
    await waitFor(() => expect(screen.getByRole("button", { name: L.migrateRetryCleanup })).toHaveProperty("disabled", false));
  }
});

it("reopening the tool without an explicit pick still follows the running migration", async () => {
  const L = t();
  const settle = await startRunningCopy();
  try {
    const second = render(<MigratePanel onClose={vi.fn()} />);
    expect(screen.getByLabelText(L.migrateSource)).toHaveProperty("value", running.source);
    expect(screen.getByRole("button", { name: L.migrateCancelCopy })).toBeTruthy();
    expect(screen.queryByText(L.migrateAnotherRunning(running.source, running.target))).toBeNull();
    await settle();
    second.unmount();
  } finally {
    await settle();
  }
});

it.each(["zh", "en"] as const)("retrying the status keeps keyboard focus in the flow (%s)", async language => {
  setLang(language);
  const L = t();
  let finish!: (state: MigrationState) => void;
  vi.mocked(api.migrateStatus)
    .mockRejectedValueOnce(new Error("status could not be read"))
    .mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  render(<MigratePanel onClose={vi.fn()} initialSource={"C:\\src"} initialTarget={"D:\\dst"} />);
  const retry = await screen.findByRole("button", { name: L.retry });
  retry.focus();
  // A keyboard activation (detail 0) hands focus on; a pointer click does not.
  fireEvent.click(retry, { detail: 0 });
  const checking = screen.getByRole("status");
  expect(checking.textContent).toBe(L.migrateStatusChecking);
  expect(document.activeElement).toBe(checking);
  await act(async () => { finish("cutover"); });
  const next = await screen.findByRole("button", { name: L.migrateFinish });
  expect(document.activeElement).toBe(next);
});

it("a failed retry returns focus to the retry control", async () => {
  const L = t();
  vi.mocked(api.migrateStatus)
    .mockRejectedValueOnce(new Error("status could not be read"))
    .mockRejectedValueOnce(new Error("still unavailable"));
  render(<MigratePanel onClose={vi.fn()} initialSource={"C:\\src"} initialTarget={"D:\\dst"} />);
  const retry = await screen.findByRole("button", { name: L.retry });
  retry.focus();
  fireEvent.click(retry, { detail: 0 });
  expect(await screen.findByRole("button", { name: L.retry })).toBe(document.activeElement);
});

it("a pointer retry leaves focus where the pointer put it", async () => {
  const L = t();
  vi.mocked(api.migrateStatus)
    .mockRejectedValueOnce(new Error("status could not be read"))
    .mockResolvedValueOnce("cutover");
  render(<MigratePanel onClose={vi.fn()} initialSource={"C:\\src"} initialTarget={"D:\\dst"} />);
  const retry = await screen.findByRole("button", { name: L.retry });
  const source = screen.getByLabelText(L.migrateSource);
  source.focus();
  fireEvent.click(retry, { detail: 1 });
  await screen.findByRole("button", { name: L.migrateFinish });
  expect(document.activeElement).toBe(source);
});

it("a retry answer that lands after the user moved on does not take focus back", async () => {
  const L = t();
  let finish!: (state: MigrationState) => void;
  vi.mocked(api.migrateStatus)
    .mockRejectedValueOnce(new Error("status could not be read"))
    .mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  render(<MigratePanel onClose={vi.fn()} initialSource={"C:\\src"} initialTarget={"D:\\dst"} />);
  const retry = await screen.findByRole("button", { name: L.retry });
  retry.focus();
  fireEvent.click(retry, { detail: 0 });
  const source = screen.getByLabelText(L.migrateSource);
  source.focus();
  await act(async () => { finish("cutover"); });
  expect(await screen.findByRole("button", { name: L.migrateFinish })).toBeTruthy();
  expect(document.activeElement).toBe(source);
});

it.each(["zh","en"] as const)("reviews the source name before showing a pending cleanup in %s", async lang => {
  setLang(lang);
  const original = "C:\\Original  folder";
  const target = "D:\\moved";
  vi.mocked(api.migrateStatus).mockResolvedValueOnce(migrationWire.short_source).mockResolvedValue("cleanup_pending");
  render(<MigratePanel onClose={vi.fn()} initialSource="C:\ORIGIN~1" initialTarget={target}/>);
  const useName = await screen.findByRole("button", {name:t().migrateUseSourceName});
  expect(screen.queryByText(t().introMoveFinished)).toBeNull();
  expect(screen.queryByRole("button", {name:t().migrateFinish})).toBeNull();
  expect(screen.queryByRole("button", {name:t().migrateRollback})).toBeNull();
  const other = screen.getByLabelText(t().migrateTarget);
  other.focus();
  fireEvent.click(useName, {detail:1});
  expect(await screen.findByRole("button", {name:t().migrateRetryCleanup})).toBeTruthy();
  expect(document.activeElement).toBe(other);
  expect(api.migrateStatus).toHaveBeenLastCalledWith(original,target);
  expect(api.migratePlan).not.toHaveBeenCalled();
  expect(api.migrateCopy).not.toHaveBeenCalled();
  expect(api.migrateFinish).not.toHaveBeenCalled();
  expect(api.migrateRollback).not.toHaveBeenCalled();
});

it("discards a former source spelling after the paths change", async () => {
  let answer!: (value:{original_source:string}) => void;
  vi.mocked(api.migrateStatus).mockImplementationOnce(() => new Promise(resolve=>{answer=resolve;}))
    .mockResolvedValue("copied");
  render(<MigratePanel onClose={vi.fn()} initialSource="C:\OLDNA~1" initialTarget="D:\moved"/>);
  await waitFor(()=>expect(answer).toBeTypeOf("function"));
  const source = screen.getByLabelText(t().migrateSource);
  fireEvent.change(source,{target:{value:"C:\\Updated"}});
  await act(async()=>answer({original_source:"C:\\Old name"}));
  expect(await screen.findByRole("button",{name:t().migrateCutover})).toBeTruthy();
  expect(screen.queryByRole("button",{name:t().migrateUseSourceName})).toBeNull();
  expect(source).toHaveProperty("value","C:\\Updated");
  expect(api.beginMigrateCopy).not.toHaveBeenCalled();
});

it.each(["zh","en"] as const)("requires a fresh review of the real source name in %s", async lang=>{
  setLang(lang);
  const src="C:\\EXAMPL~1";
  const original="C:\\Example  Application";
  const target="D:\\moved";
  const initial={source:original,target,ok:false,rejections:["source_short_name"],source_kb:0,
    source_kb_capped:false,file_count:0,target_free_kb:0,free_space_known:false};
  vi.mocked(api.migrateStatus).mockResolvedValue("idle");
  vi.mocked(api.migratePlan).mockResolvedValueOnce(initial).mockResolvedValueOnce({...initial,rejections:["target_not_empty"]});
  render(<MigratePanel onClose={vi.fn()}/>);
  type(src,target);
  fireEvent.click(await screen.findByRole("button",{name:t().migrateStart}));
  const replacement=await screen.findByRole("button",{name:lang==="zh"?"使用完整目录名":"Use full folder name"});
  await waitFor(()=>expect(replacement).toHaveProperty("disabled",false));
  expect(api.cancelMigrateCopy).toHaveBeenCalledWith(41);
  expect(screen.getByRole("alert").textContent).toContain(original);
  expect(screen.getByLabelText(t().migrateSource)).toHaveProperty("value",src);
  replacement.focus();
  fireEvent.click(replacement,{detail:0});
  const field=screen.getByLabelText(t().migrateSource);
  expect(field).toHaveProperty("value",original);
  expect.soft(document.activeElement === field).toBe(true);
  await screen.findByRole("button",{name:t().migrateStart});
  expect.soft(document.activeElement === field).toBe(true);
  expect(api.migratePlan).toHaveBeenCalledTimes(1);
  expect(api.migrateCopy).not.toHaveBeenCalled();
  fireEvent.click(await screen.findByRole("button",{name:t().migrateStart}));
  await waitFor(()=>expect(api.migratePlan).toHaveBeenLastCalledWith(original,target,41));
  expect(api.migratePlan).toHaveBeenCalledTimes(2);
  expect(api.migrateCopy).not.toHaveBeenCalled();
});

it.each(["zh", "en"] as const)("keeps restored copies distinct after rollback and reopening (%s)", async lang => {
  setLang(lang);
  const L = t();
  const read = vi.mocked(api.migrateStatus);
  read.mockResolvedValue("cutover");
  vi.mocked(api.migrateRollback).mockImplementationOnce(async () => {
    read.mockResolvedValue({ source_restored: true });
    return { ok: true, message: null };
  });
  const view = render(<MigratePanel onClose={vi.fn()} />);
  type();
  fireEvent.click(await screen.findByRole("button", { name: L.migrateRollback }));
  await screen.findByText(L.pendingMoveRestored);
  expect(screen.queryByText(L.introMoveVerified)).toBeNull();
  expect(api.migrateCutover).not.toHaveBeenCalled();
  view.unmount();
  render(<MigratePanel onClose={vi.fn()} />);
  type();
  await screen.findByText(L.pendingMoveRestored);
  expect(screen.queryByText(L.migrateCutover)).toBeNull();
  vi.mocked(requestConfirmEx).mockResolvedValueOnce({ok:false,checked:false});
  fireEvent.click(screen.getByRole("button", { name: L.migrateSwitchAgain }));
  expect(requestConfirmEx).toHaveBeenCalledTimes(2);
  expect(api.migrateCutover).not.toHaveBeenCalled();
});

it("leaves a retained copy neutral if the rollback reminder cannot be read", async () => {
  vi.mocked(api.migrateStatus).mockResolvedValue({ source_restored: false });
  render(<MigratePanel onClose={vi.fn()} />);
  type();
  await screen.findByText(t().introMoveVerified);
  expect(screen.queryByText(t().pendingMoveRestored)).toBeNull();
  expect(screen.queryByRole("list", { name: t().introSteps })).toBeNull();
  expect(screen.getByRole("button", { name: t().migrateCutover })).toBeTruthy();
  expect(api.migrateCutover).not.toHaveBeenCalled();
});
