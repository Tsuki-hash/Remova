// @vitest-environment jsdom
import {act,cleanup,fireEvent,render,screen,waitFor} from "@testing-library/react";
import {it,expect,vi,afterEach} from "vitest";
import {RestorePanel} from "../components/RestorePanel";
import {ConfirmHost} from "../components/ui/ConfirmHost";
import {api} from "../lib/api";
import {getConfirm,settleConfirm} from "../lib/confirm";
import {t,setLang} from "../i18n";

const data={name:"1900000000_Editor",files:1,registry:1,path_entries:1,existing:1,unavailable:0,entries:[],member_version:"preview-v1"};
const session={name:data.name,created_at:"1900000000",expires_at_unix:4102444800,sealed:true,size_kb:10};
const props={sessions:[session],pick:data.name,preview:data,busy:false,msgs:[],onRun:vi.fn(),onClose:vi.fn(),onDelete:vi.fn(),setPick:vi.fn()};
afterEach(()=>{cleanup();settleConfirm(false);vi.restoreAllMocks();setLang("zh");});

it.each(["zh","en"] as const)("uses the first preview for every page and never dispatches a full restore in %s",async lang=>{
  setLang(lang);
  const L=t();
  const list=vi.spyOn(api,"listBackupMembers").mockResolvedValueOnce({items:[{id:"root",relative:"folder",directory:true,bytes:null}],next:null})
    .mockResolvedValueOnce({items:[{id:"first",relative:"folder/a.txt",directory:false,bytes:1}],next:"later"})
    .mockResolvedValueOnce({items:[{id:"last",relative:"folder/x.txt",directory:false,bytes:11}],next:null});
  const retrieve=vi.spyOn(api,"retrieveBackupFile").mockResolvedValue({folder:"D:\\Private",items:[{name:"x.txt",state:"saved"}]});
  const refresh=vi.fn();
  render(<><RestorePanel {...props} onRetryPreview={refresh}/><ConfirmHost/></>);
  expect(list).not.toHaveBeenCalled();
  fireEvent.click(screen.getByText(L.memberBrowse));
  fireEvent.click(await screen.findByText("folder"));
  fireEvent.click(await screen.findByText(L.memberNext));
  fireEvent.click(await screen.findByText(L.memberGet));
  expect(getConfirm()?.message).toContain("folder/x.txt");
  expect(retrieve).not.toHaveBeenCalled();
  await act(async()=>settleConfirm(true));
  expect(retrieve).toHaveBeenCalledExactlyOnceWith("preview-v1","last",expect.any(String));
  expect(list.mock.calls.map(args=>args.slice(0,3))).toEqual([["preview-v1",undefined,undefined],["preview-v1","root",undefined],["preview-v1","root","later"]]);
  expect(props.onRun).not.toHaveBeenCalled();
  expect(props.onDelete).not.toHaveBeenCalled();
  expect(await screen.findByText(L.copySaved)).toBeTruthy();
  expect(screen.getByText(L.restoreRun)).toBeTruthy();
});

it("shows preservation ahead of an administrator restart when retention has ended",()=>{
  render(<RestorePanel {...props} sessions={[{...session,expires_at_unix:1,status:"requires_admin"}]}/>);
  expect(screen.queryByText(t().restoreSessionRequiresAdmin)).toBeNull();
  expect(screen.getByText(t().memberExpired)).toBeTruthy();
  expect(screen.queryByText(t().memberBrowse)).toBeNull();
});

it("drops a late member page when the session version changes",async()=>{
  let resolve!:()=>void;
  const list=vi.spyOn(api,"listBackupMembers").mockImplementation(()=>new Promise(done=>{resolve=()=>done({items:[{id:"x",relative:"stale.txt",directory:false,bytes:1}],next:null});}));
  const view=render(<RestorePanel {...props}/>);
  fireEvent.click(screen.getByText(t().memberBrowse));
  await waitFor(()=>expect(list).toHaveBeenCalledOnce());
  view.rerender(<RestorePanel {...props} preview={{...data,member_version:"new"}}/>);
  await act(async()=>resolve());
  expect(screen.queryByText("stale.txt")).toBeNull();
  expect(list.mock.calls[0]![3].aborted).toBe(true);
});

it("a missing save reply requires a new preview and never dispatches a second write",async()=>{
  const L=t();
  const list=vi.spyOn(api,"listBackupMembers").mockResolvedValue({items:[
    {id:"one",relative:"one.txt",directory:false,bytes:6}
  ],next:null});
  const retrieve=vi.spyOn(api,"retrieveBackupFile").mockRejectedValue(new Error("reply lost"));
  const refresh=vi.fn();
  const restore=vi.fn();
  render(<><RestorePanel {...props} onRun={restore} onRetryPreview={refresh}/><ConfirmHost/></>);
  fireEvent.click(screen.getByText(L.memberBrowse));
  fireEvent.click(await screen.findByText(L.memberGet));
  await act(async()=>settleConfirm(true));
  expect(await screen.findByText(L.copyUnknown)).toBeTruthy();
  expect(screen.queryByText(L.memberGet)).toBeNull();
  fireEvent.click(screen.getByText(L.memberFresh));
  expect(refresh).toHaveBeenCalledOnce();
  expect(list).toHaveBeenCalledOnce();
  expect(retrieve).toHaveBeenCalledOnce();
  expect(restore).not.toHaveBeenCalled();
});
