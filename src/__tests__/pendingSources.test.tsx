// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { Profiler } from "react";
import { cleanup, fireEvent, render, screen, act, waitFor } from "@testing-library/react";
import { HomeReminders } from "../components/HomeReminders";
import { PendingTasks } from "../components/PendingTasks";
import { api } from "../lib/api";
import { setLang, t } from "../i18n";
import { watchPendingWrite } from "../lib/pendingSources";
import { notifyHistoryChanged } from "../lib/historyRevision";

vi.mock("../lib/api", () => ({api:{
  backupSessions:vi.fn(async()=>[]), pendingMigrations:vi.fn(async()=>({entries:[],incomplete:false})),
  pendingUninstallReviews:vi.fn(async()=>[]), rebootGateStatus:vi.fn(async()=>"clear"),
  checkPendingUninstallReview:vi.fn(), dismissPendingUninstallReview:vi.fn(),
  clearCorruptRebootGate:vi.fn(), dismissMigrationReminder:vi.fn(async()=>{})
}}));
afterEach(()=>{cleanup(); vi.clearAllMocks();});
const inbox = <PendingTasks inline monitoring={false} busy={false} monitorRecovery={null}
  onClose={vi.fn()} onGoOrphans={vi.fn()} onOpenTool={vi.fn()} />;
const home = <HomeReminders revision={0} open={vi.fn()} />;

it("explains a restored source consistently and removes only the selected copy reminder", async () => {
  const L = t();
  const source = "C:\\Fixture\\Source";
  const target = "D:\\Fixture\\Copy";
  const copied = { source, target, state: "copied" as const, source_restored: true, copy_reminder: "fixture-copy" };
  const recovery = { source: "C:\\Fixture\\Interrupted", target: "D:\\Fixture\\Recovery", state: "recovery_pending" as const };
  const reads = vi.mocked(api.pendingMigrations);
  reads.mockResolvedValueOnce({ entries: [copied], incomplete: false })
    .mockResolvedValueOnce({ entries: [copied, recovery], incomplete: false })
    .mockResolvedValueOnce({ entries: [recovery], incomplete: false });
  const view = render(home);
  const homeStatus = await screen.findByText(/原目录已恢复/).catch(() => null);
  expect.soft(homeStatus).toBeTruthy();
  view.rerender(inbox);
  const row = await screen.findByText(`${source} → ${target}`);
  expect.soft(row.parentElement?.textContent).toContain("原目录已恢复");
  expect.soft(screen.queryByText(L.pendingMoveCopied)).toBeNull();
  expect(screen.getByText(L.pendingMoveRecover)).toBeTruthy();
  const dismiss = screen.getByRole("button", { name: `${L.pendingReviewDismiss} ${source}` });
  expect(screen.getAllByRole("button", { name: /移除提醒/ })).toHaveLength(1);
  vi.mocked(api.dismissMigrationReminder).mockImplementationOnce(() => watchPendingWrite("dismiss_migration_reminder", Promise.resolve()));
  fireEvent.click(dismiss);
  await waitFor(() => expect(api.dismissMigrationReminder).toHaveBeenCalledExactlyOnceWith(source, target, "fixture-copy"));
  await waitFor(() => expect(screen.queryByText(`${source} → ${target}`)).toBeNull());
  expect(screen.getByText(L.pendingMoveDismissed)).toBeTruthy();
  expect(screen.getByText(L.pendingMoveRecover)).toBeTruthy();
});

it("shows a changed migration after dismissal fails and keeps the recovery action", async () => {
  const L = t();
  const move = { source: "C:\\Fixture\\First", target: "D:\\Fixture\\Second", copy_reminder: "old-receipt" };
  vi.mocked(api.pendingMigrations).mockResolvedValueOnce({ entries: [{ ...move, state: "copied" }], incomplete: false })
    .mockResolvedValueOnce({ entries: [{ ...move, state: "cutover" }], incomplete: false });
  vi.mocked(api.dismissMigrationReminder).mockImplementationOnce(() =>
    watchPendingWrite("dismiss_migration_reminder", Promise.reject(new Error("migrate:reminder_changed"))));
  render(inbox);
  fireEvent.click(await screen.findByRole("button", { name: `${L.pendingReviewDismiss} ${move.source}` }));
  expect(await screen.findByText(L.pendingMoveChanged)).toBeTruthy();
  expect(await screen.findByText(L.pendingMoveCutover)).toBeTruthy();
  expect(screen.queryByRole("button", { name: `${L.pendingReviewDismiss} ${move.source}` })).toBeNull();
  expect(screen.getByRole("button", { name: `${L.pendingOpenMove} ${move.source}` })).toBeTruthy();
  expect(screen.queryByText(L.pendingMoveDismissed)).toBeNull();
});

it("shares pending work across home, inbox and back until a revision or refresh",async()=>{
  let reject!: (e: Error) => void;
  const hanging = new Promise<never[]>((_,fail)=>{reject=fail;});
  vi.mocked(api.backupSessions).mockReturnValueOnce(hanging);
  vi.mocked(api.pendingMigrations).mockReturnValueOnce(hanging.then(()=>({entries:[],incomplete:false})));
  vi.mocked(api.pendingUninstallReviews).mockReturnValueOnce(hanging);
  const reads = [api.backupSessions,api.pendingMigrations,api.pendingUninstallReviews];
  const ui=render(home);
  ui.rerender(inbox);
  ui.rerender(home);
  ui.rerender(inbox);
  for (const read of reads) expect(read).toHaveBeenCalledTimes(1);
  act(()=>notifyHistoryChanged());
  await screen.findByText(t().pendingNoneOther);
  for (const read of reads) expect(read).toHaveBeenCalledTimes(2);
  await act(async()=>reject(new Error("obsolete")));
  expect(screen.queryByText(t().pendingSourcesIncomplete)).toBeNull();
  fireEvent.click(screen.getByText(t().pendingRefresh));
  await waitFor(()=>{for (const read of reads) expect(read).toHaveBeenCalledTimes(3);});
});

it.each(["pending","corrupt","clear"] as const)("does not revive a previous empty inbox during a new %s read",async state=>{
  let resolve!:(value:typeof state)=>void;
  vi.mocked(api.rebootGateStatus).mockResolvedValueOnce("clear").mockResolvedValueOnce(state)
    .mockImplementationOnce(()=>new Promise(done=>{resolve=done;}));
  function Page({open}:{open:boolean}){
    return <><HomeReminders revision={0} disabled={open} open={vi.fn()}/>{open&&inbox}</>;
  }
  const view=render(<Page open={false}/>);
  await screen.findByText(t().homePendingHint);
  await act(async()=>view.rerender(<Page open/>));
  await act(async()=>view.rerender(<Page open={false}/>));
  expect(api.rebootGateStatus).toHaveBeenCalledTimes(3);
  const empty = !!screen.queryByText(t().homePendingHint);
  const loading = !!screen.queryByText(t().loadingGeneric);
  await act(async()=>resolve(state));
  expect(empty).toBe(false);
  expect(loading).toBe(true);
  await screen.findByText(state==="clear"?t().homePendingHint:state==="pending"?t().rebootGatePending:t().rebootGateCorruptTitle);
});

it("does not traverse unchanged rule and backup lists on unrelated renders", async()=>{
  const ruleRead=vi.fn(()=> "sample");
  const expiry=vi.fn(()=>1);
  const rules={names:[ "sample" ],paths:[],publishers:[]};
  Object.defineProperty(rules.names,0,{get:ruleRead});
  vi.mocked(api.backupSessions).mockResolvedValueOnce([{name:"A",get expires_at_unix(){ return expiry(); },size_kb:1,sealed:true,created_at:""}]);
  const view=render(<HomeReminders revision={0} rules={rules} open={vi.fn()}/>);
  await screen.findByText(t().pendingExpiringBackup(1));
  expect(ruleRead).toHaveBeenCalled();
  expect(expiry).toHaveBeenCalled();
  ruleRead.mockClear();
  expiry.mockClear();
  for(let i=0;i<3;i++) view.rerender(<HomeReminders revision={0} rules={rules} open={vi.fn()}/>);
  expect(ruleRead).not.toHaveBeenCalled();
  expect(expiry).not.toHaveBeenCalled();
  await act(async()=>notifyHistoryChanged());
  expect(api.backupSessions).toHaveBeenCalledTimes(2);
  await screen.findByText(t().homePendingHint);
});


it("keeps the restart check independent of unavailable privacy rules",async()=>{
  vi.mocked(api.rebootGateStatus).mockResolvedValueOnce("pending");
  render(<HomeReminders revision={0} open={vi.fn()} ignoredNames={null}/>);
  expect(await screen.findByText(t().rebootGatePending)).toBeTruthy();
  expect(screen.getByText(t().pendingSourcesIncomplete)).toBeTruthy();
  expect(api.pendingUninstallReviews).not.toHaveBeenCalled();
});


it.each(["backups","moves","reviews"] as const)("shows the restart gate before a slow %s read and allows explicit refresh", async source=>{
  const read=source==="backups"?api.backupSessions:source==="moves"?api.pendingMigrations:api.pendingUninstallReviews;
  let release!:()=>void;
  vi.mocked(read).mockReturnValueOnce(new Promise<never>((_,reject)=>{release=()=>reject(Error("late"));}));
  vi.mocked(api.rebootGateStatus).mockResolvedValue("pending");
  const ui=render(home);
  await act(async()=>{});
  const wasVisible=!!screen.queryByText(t().rebootGatePending);
  ui.rerender(inbox);
  await act(async()=>{});
  const boxVisible=!!screen.queryByText(t().rebootGatePending);
  const refresh=screen.getByRole<HTMLButtonElement>("button",{name:t().pendingRefresh});
  const enabled=!refresh.disabled;
  vi.mocked(api.rebootGateStatus).mockResolvedValue("clear");
  fireEvent.click(refresh);
  await act(async()=>release());
  expect({wasVisible,boxVisible,enabled}).toEqual({wasVisible:true,boxVisible:true,enabled:true});
  expect(await screen.findByText(t().pendingNoneOther)).toBeTruthy();
  expect(screen.queryByText(t().pendingSourcesIncomplete)).toBeNull();
});

it("shares an in-flight backup inventory with restore but retries independently",async()=>{
  const {useMoreRestore}=await import("../hooks/useMoreRestore");
  let release!:()=>void;
  vi.mocked(api.backupSessions).mockReturnValueOnce(new Promise(resolve=>{release=()=>resolve([]);}));
  function Page(){
    const restore=useMoreRestore(vi.fn());
    return <button onClick={()=>void restore.loadRestore()}>restore</button>;
  }
  const ui=render(home);
  ui.rerender(<Page/>);
  fireEvent.click(screen.getByText("restore"));
  await act(async()=>release());
  expect(api.backupSessions).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByText("restore"));
  await waitFor(()=>expect(api.backupSessions).toHaveBeenCalledTimes(2));
});

it("drops a late projection after a rule change or a completed write", async()=>{
  let release!: (value:Awaited<ReturnType<typeof api.pendingUninstallReviews>>)=>void;
  const read=vi.mocked(api.pendingUninstallReviews);
  read.mockReturnValueOnce(new Promise(resolve=>{release=resolve;}));
  const page=(names:string[]) => <HomeReminders revision={0} open={vi.fn()} ignoredNames={names}
    rules={{names,publishers:[],paths:[]}}/>;
  const view=render(page([]));
  view.rerender(page(["Hidden"]));
  await screen.findByText(t().homePendingHint);
  await act(async()=>release([{name:"Hidden",id:1,version:"1"}]));
  expect(screen.queryByText("Hidden")).toBeNull();
  expect(read).toHaveBeenCalledTimes(2);
  await act(async()=>{await watchPendingWrite("migrate_cutover",Promise.resolve());});
  expect(read).toHaveBeenCalledTimes(3);
  await act(async()=>{await watchPendingWrite("load_ignore",Promise.resolve());});
  expect(read).toHaveBeenCalledTimes(3);
});

it.each(["pending","corrupt","unknown","clear"])("keeps restart state visible across surfaces (%s)",async state=>{
  const L=t();
  const view=vi.mocked(api.rebootGateStatus);
  if(state==="unknown") view.mockRejectedValueOnce(Error("unreadable")).mockRejectedValueOnce(Error("unreadable"));
  else view.mockResolvedValueOnce(state).mockResolvedValueOnce(state);
  const label=state==="pending"?L.rebootGatePending:state==="corrupt"?L.rebootGateCorruptTitle:L.rebootGateUnknown;
  const ui=render(home);
  await screen.findByText(state==="clear"?L.homePendingHint:label);
  ui.rerender(inbox);
  await screen.findByText(state==="clear"?L.pendingNoneOther:label);
  if(state!=="clear") expect(screen.queryByText(L.pendingNoneOther)).toBeNull();
  expect(screen.queryByText(L.rebootGateCorruptReset)).toBeNull();
  expect(api.clearCorruptRebootGate).not.toHaveBeenCalled();
});

it.each([true, false])("returns focus after a stale copy and retires feedback on a successful refresh (inline %s)", async inline => {
  const L = t();
  const move = { source: "C:\\Fixture\\First", target: "D:\\Fixture\\Second", copy_reminder: "old" };
  const reads = vi.mocked(api.pendingMigrations);
  reads.mockResolvedValueOnce({ entries: [{ ...move, state: "copied" }], incomplete: false })
    .mockResolvedValueOnce({ entries: [{ ...move, state: "cutover" }], incomplete: false })
    .mockRejectedValueOnce(new Error("unavailable"))
    .mockResolvedValueOnce({ entries: [], incomplete: false });
  vi.mocked(api.dismissMigrationReminder).mockImplementationOnce(() =>
    watchPendingWrite("dismiss_migration_reminder", Promise.reject(new Error("migrate:reminder_changed"))));
  const frames: string[] = [];
  render(<Profiler id="reminders" onRender={() => frames.push(document.body.textContent ?? "")}>
    <PendingTasks {...inbox.props} inline={inline} />
  </Profiler>);
  const button = await screen.findByRole("button", {name: L.pendingReviewDismiss + " " + move.source});
  button.focus();
  fireEvent.click(button);
  await screen.findByText(L.pendingMoveCutover);
  const refresh = screen.getByText(L.pendingRefresh);
  expect.soft(document.activeElement).toBe(refresh);
  fireEvent.click(refresh);
  await screen.findByText(L.pendingSourcesIncomplete);
  expect(screen.getByText(L.pendingMoveChanged)).toBeTruthy();
  fireEvent.click(refresh);
  await screen.findByText(L.pendingNoneOther);
  expect(screen.queryByText(L.pendingMoveChanged)).toBeNull();
  expect(frames.filter(text => text.includes(L.pendingNoneOther) && text.includes(L.pendingMoveChanged))).toEqual([]);
});

it.each([true, false])("retires confirmation with the latest refresh and ignores late failures (inline %s)", async inline => {
  const L = t();
  const move = { source: "C:\\Fixture\\Source", target: "D:\\Fixture\\Copy", copy_reminder: "copy" };
  let reject!: (reason: Error) => void;
  const reads = vi.mocked(api.pendingMigrations);
  reads.mockResolvedValueOnce({ entries: [{ ...move, state: "copied" }], incomplete: false })
    .mockResolvedValueOnce({ entries: [], incomplete: false })
    .mockReturnValueOnce(new Promise((_, fail) => { reject = fail; }))
    .mockResolvedValueOnce({ entries: [{ ...move, state: "cutover" }], incomplete: false });
  vi.mocked(api.dismissMigrationReminder).mockImplementationOnce(() =>
    watchPendingWrite("dismiss_migration_reminder", Promise.resolve()));
  const frames: string[] = [];
  render(<Profiler id="reminders" onRender={() => frames.push(document.body.textContent ?? "")}>
    <PendingTasks {...inbox.props} inline={inline} />
  </Profiler>);
  fireEvent.click(await screen.findByRole("button", { name: L.pendingReviewDismiss + " " + move.source }));
  await screen.findByText(L.pendingMoveDismissed);
  await screen.findByText(L.pendingNoneOther);
  const refresh = screen.getByText(L.pendingRefresh);
  fireEvent.click(refresh);
  expect(screen.getByText(L.pendingMoveDismissed)).toBeTruthy();
  fireEvent.click(refresh);
  await screen.findByText(L.pendingMoveCutover);
  await act(async () => reject(Error("obsolete")));
  expect(reads).toHaveBeenCalledTimes(4);
  expect(screen.queryByText(L.pendingSourcesIncomplete)).toBeNull();
  expect(screen.queryByText(L.pendingMoveDismissed)).toBeNull();
  expect(frames.filter(text => text.includes(L.pendingMoveCutover) && text.includes(L.pendingMoveDismissed))).toEqual([]);
});

it.each(["zh","en"] as const)("names each target for repeated migration sources in %s",async lang=>{
  setLang(lang);
  try {
    const source="C:\\Lab\\A";
    const entries=["B","C"].map(key=>({source,target:"D:\\Lab\\"+key,state:"copied" as const,copy_reminder:key}));
    vi.mocked(api.pendingMigrations).mockResolvedValueOnce({entries,incomplete:false});
    const open = vi.fn();
    render(<PendingTasks {...inbox.props} onOpenTool={open}/>);
    await screen.findByText(source+" → D:\\Lab\\C");
    for(const {target} of entries) for(const label of [t().pendingOpenMove,t().pendingReviewDismiss]){
      const control = screen.getByRole("button",{name:label+" "+source+" → "+target});
      if (label === t().pendingOpenMove) {
        fireEvent.click(control);
        expect(open).toHaveBeenLastCalledWith({tool:"migrate",migration:{source,target}});
      }
    }
  } finally {setLang("zh");}
});

it.each([false, true])("refresh retires the previous verification even for an unchanged reminder (late=%s)", async late => {
  const L = t();
  const row = {id:7,name:"Demo",version:"1",review_ref:"same",has_location:true};
  const list = vi.mocked(api.pendingUninstallReviews).mockResolvedValue([row]);
  let done!: () => void;
  const check = vi.mocked(api.checkPendingUninstallReview);
  if (late) check.mockImplementationOnce(() => new Promise(resolve => { done = () => resolve("removed"); }));
  else check.mockResolvedValueOnce("removed");
  check.mockResolvedValueOnce("installed");
  try {
    render(<PendingTasks inline monitoring={false} busy={false} monitorRecovery={null}
      onClose={vi.fn()} onGoOrphans={vi.fn()} onOpenTool={vi.fn()} reviewNavigation={{onLocate:vi.fn()}}/>);
    fireEvent.click(await screen.findByText(L.pendingReviewCheck));
    if (!late) await screen.findByText(L.pendingLocate);
    const reads = list.mock.calls.length;
    const refresh = screen.getByText(L.pendingRefresh);
    refresh.focus();
    fireEvent.click(refresh);
    if (late) await act(async () => done());
    await waitFor(() => expect(list.mock.calls.length).toBeGreaterThan(reads));
    await screen.findByText("Demo · 1");
    expect(screen.queryByText(L.pendingReviewRemoved)).toBeNull();
    expect(screen.queryByText(L.pendingLocate)).toBeNull();
    expect(document.activeElement).toBe(refresh);
    fireEvent.click(screen.getByText(L.pendingReviewCheck));
    await screen.findByText(L.pendingReviewInstalled);
    expect(screen.queryByText(L.pendingLocate)).toBeNull();
    expect(check).toHaveBeenCalledTimes(2);
  } finally {
    list.mockResolvedValue([]);
    check.mockReset();
  }
});

it.each(["failed", "success", "replaced"])("refresh preserves a pending dismissal and its outcome (%s)", async phase => {
  const L = t();
  const row = {id:19,name:"Pending demo",version:"1",review_ref:"a"};
  const list = vi.mocked(api.pendingUninstallReviews).mockResolvedValue([row]);
  const dismiss = vi.mocked(api.dismissPendingUninstallReview);
  let finish!: () => void;
  dismiss.mockImplementationOnce(() => new Promise<void>((resolve,reject) => {
    finish = () => phase === "success" ? resolve() : reject(new Error("failed"));
  }));
  try {
    render(inbox);
    fireEvent.click(await screen.findByText(L.pendingReviewDismiss));
    const refresh = screen.getByText(L.pendingRefresh);
    refresh.focus();
    await act(async () => { fireEvent.click(refresh); });
    fireEvent.click(screen.getByText(L.pendingReviewDismiss));
    expect(dismiss).toHaveBeenCalledExactlyOnceWith(19, "a");
    if (phase === "success") list.mockResolvedValue([]);
    if (phase === "replaced") list.mockResolvedValue([{...row, version:"2", review_ref:"b"}]);
    await act(async () => finish());
    if (phase === "failed") await screen.findByText(L.pendingReviewDismissFailed);
    else expect(screen.queryByText(L.pendingReviewDismissFailed)).toBeNull();
    if (phase === "success") expect(screen.queryByText(L.pendingReviewDismiss)).toBeNull();
    if (phase === "replaced") await screen.findByText("Pending demo · 2");
    expect(document.activeElement).toBe(refresh);
    expect(dismiss).toHaveBeenCalledOnce();
  } finally {
    list.mockResolvedValue([]);
    dismiss.mockReset();
  }
});
