// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, act, waitFor } from "@testing-library/react";
import { HomeReminders } from "../components/HomeReminders";
import { PendingTasks } from "../components/PendingTasks";
import { api } from "../lib/api";
import { t } from "../i18n";
import { watchPendingWrite } from "../lib/pendingSources";
import { notifyHistoryChanged } from "../lib/historyRevision";

vi.mock("../lib/api", () => ({api:{
  backupSessions:vi.fn(async()=>[]), pendingMigrations:vi.fn(async()=>({entries:[],incomplete:false})),
  pendingUninstallReviews:vi.fn(async()=>[]), rebootGateStatus:vi.fn(async()=>"clear"),
  clearCorruptRebootGate:vi.fn()
}}));
afterEach(()=>{cleanup(); vi.clearAllMocks();});
const inbox = <PendingTasks inline monitoring={false} busy={false} monitorRecovery={null}
  onClose={vi.fn()} onGoOrphans={vi.fn()} onOpenTool={vi.fn()} />;
const home = <HomeReminders revision={0} open={vi.fn()} />;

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
