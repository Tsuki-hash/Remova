// @vitest-environment jsdom
import {afterEach,it,vi,expect} from "vitest";
import {api} from "../lib/api";
import {space,type MeterBatch} from "../lib/spaceMeter";
import {getHistoryRevision} from "../lib/historyRevision";
const call=vi.hoisted(()=>vi.fn());
vi.mock("@tauri-apps/api/core",()=>({invoke:call}));
afterEach(()=>{space.clear();vi.clearAllMocks();});
it.each([true,false])("expires disk estimates before cache dispatch even if the reply is lost (%s)",async lost=>{
  const old:MeterBatch={id:"old",volume:"C:",observed:42,bytes:"11",visited:1,roots:[],groups:[],gaps:[]};
  await space.read(async()=>old);
  let finish!:(value:MeterBatch)=>void;
  const earlier=space.read(()=>new Promise(resolve=>{finish=resolve;}));
  let reply!:()=>void;
  const revision=getHistoryRevision();
  call.mockImplementationOnce(()=>new Promise((resolve,reject)=>{reply=()=>lost?reject(new Error("lost")):resolve({rows:[]});}));
  const run=api.cleanAppCache("once",["root"],true);
  expect(space.get()).toMatchObject({last:42,writing:true,reading:false});
  expect(call).toHaveBeenCalledWith("clean_app_cache",{request:{token:"once",selected:["root"],backup:true}});
  finish(old);
  await earlier;
  expect(space.get().batch).toBeUndefined();
  reply();
  if(lost)await expect(run).rejects.toThrow("lost");else await run;
  expect(getHistoryRevision()).not.toEqual(revision);
  expect(space.get().writing).toBe(false);
  expect(space.get().batch).toBeUndefined();
  const fresh=vi.fn(async()=>({...old,id:"new"}));
  await Promise.all([space.read(fresh),space.read(fresh)]);
  expect(space.get().batch?.id).toBe("new");
  expect(fresh).toHaveBeenCalledOnce();
});

it.each([
  ["ignore",()=>api.applyIgnoreSuggestions([], {publishers:[],names:[]})],
  ["visibility",()=>api.unignorePath("C:\\Example")],
  ["installation baseline",()=>api.updateBaseline("new",false)],
  ["startup",()=>api.setStartupEnabled("example",false)],
  ["process release",()=>api.endLockingProcess(11,"example","target","verified")],
  ["history",()=>api.deleteHistory(["old"])],
  ["service",()=>api.setServiceRunning("fixture",false)],
  ["monitor",()=>api.endInstallMonitor()],
] as const)("invalidates active measurements before %s can change the visible scope",async(_,write)=>{
  const old:MeterBatch={id:"old",volume:"C:",observed:86,bytes:"2",visited:1,roots:[],groups:[],gaps:[]};
  await space.read(async()=>old);
  call.mockResolvedValueOnce(undefined);
  const pending=write();
  const atDispatch=space.get();
  await pending;
  expect(atDispatch.writing).toBe(true);
  expect(atDispatch.batch).toBeUndefined();
  expect(space.get().batch).toBeUndefined();
  expect(space.get().last).toBe(86);
});
it("read-only membership and status checks do not retire a measurement",async()=>{
  await space.read(async()=>({id:"same",volume:"C:",observed:5,bytes:"0",visited:0,roots:[],groups:[],gaps:[]}));
  await api.manageYarnClassic({kind:"status"});
  await api.loadIgnore();
  await api.history();
  expect(space.get().batch?.id).toBe("same");
});
