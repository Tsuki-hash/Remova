// @vitest-environment jsdom
// The traces panel used to be a dead-end list: no plain-language purpose and
// no row actions. These tests pin the new-user guidance and the row actions.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { TracesPanel } from "../components/TracesPanel";
import { setLang, t } from "../i18n";
import { toast } from "../lib/toast";

const native = vi.hoisted(() => ({
  appIconData: vi.fn(async () => null),
  portableCandidates: vi.fn(),
  shellAssocOrphans: vi.fn(async () => ({ orphans: [] as {key: string; class: string; exe_path: string}[], omitted: 0, completeness: { status: "complete", roots_scanned: 3, failed_roots: [] as string[] } })),
  openPath: vi.fn(),
}));

vi.mock("../lib/api", () => ({ api: native }));

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  native.portableCandidates.mockResolvedValue({ candidates: [], omitted: 0 });
  native.shellAssocOrphans.mockResolvedValue({ orphans: [], omitted: 0, completeness: { status: "complete", roots_scanned: 3, failed_roots: [] } });
  native.openPath.mockResolvedValue(undefined);
});
afterEach(() => {
  cleanup();
  setLang("zh");
  toast.clear();
});

it.each(["zh", "en"] as const)("keeps both scan limits visible in %s", async lang => {
  setLang(lang);
  for (const incomplete of [true, false]) {
    for (const omitted of [1, 0]) {
      native.portableCandidates.mockResolvedValueOnce({
        candidates:Array.from({length:100}, (_,i) => ({rule_name:"Viewer",exe_path:"D:\\Apps\\Viewer"+i+".exe"})),
        omitted, incomplete
      });
      const view = render(<TracesPanel onClose={vi.fn()}/>);
      await screen.findByText("D:\\Apps\\Viewer0.exe");
      expect(!!screen.queryByText(t().scanIncompleteNotice)).toBe(incomplete);
      expect(!!screen.queryByText(t().scanOmitted(1))).toBe(omitted > 0);
      view.unmount();
    }
  }
});

it.each(["zh","en"] as const)("checks recovery of a partial traces view %s",async lang=>{
  setLang(lang);
  native.portableCandidates.mockResolvedValueOnce({candidates:[],omitted:0,incomplete:true});
  native.shellAssocOrphans.mockResolvedValueOnce({orphans:[{key:"test",class:"compat_store",exe_path:"missing.exe"}],omitted:1,completeness:{status:"complete",roots_scanned:3,failed_roots:[]}});
  render(<TracesPanel onClose={vi.fn()}/>);
  await screen.findByText(t().scanIncompleteNotice);
  const wrong=[t().scanEmptyNone,t().orphanOmitted(1)].filter(x=>!!screen.queryByText(x));
  expect(screen.getByText(t().shellAssocOmitted(1)).closest("details")).toBeNull();
  expect(wrong).toEqual([]);
});

describe("TracesPanel", () => {
  it.each(["zh", "en"] as const)("keeps association failures and partial results visible and clears them on refresh in %s", async language => {
    setLang(language);
    native.shellAssocOrphans.mockRejectedValueOnce(new Error("fixture failed"));
    const view = render(<TracesPanel onClose={() => {}} />);
    const warning = await screen.findByText(t().shellAssocFailed);
    expect(warning.closest("details")).toBeNull();
    native.shellAssocOrphans.mockResolvedValueOnce({ orphans: [], omitted: 0,
      completeness: { status: "partial", roots_scanned: 1, failed_roots: ["fixture missing"] } });
    fireEvent.click(screen.getByRole("button", { name: t().manageReload }));
    await waitFor(() => expect(screen.queryByText(t().shellAssocFailed)).toBeNull());
    const partial = screen.getByText(/fixture missing/);
    expect(partial.closest("details")).toBeNull();
    native.shellAssocOrphans.mockResolvedValueOnce({ orphans: [], omitted: 0,
      completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
    fireEvent.click(screen.getByRole("button", { name: t().manageReload }));
    await waitFor(() => expect(screen.queryByText(/fixture missing/)).toBeNull());
    view.unmount();
  });

  for (const language of ["zh", "en"] as const) {
    it.each(["portableCandidates", "shellAssocOrphans"] as const)(
      `keeps other sources usable and retries only %s (${language})`, async source => {
        setLang(language);
        native.portableCandidates.mockResolvedValue({ candidates: [{ exe_path: "portable.exe", rule_name: "fixture" }], omitted: 0 });
        native.shellAssocOrphans.mockResolvedValue({ orphans: [{ key: "assoc", class: "test", exe_path: "assoc.exe" }], omitted: 0,
          completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
        native[source].mockRejectedValueOnce(new Error("fixture error"));
        render(<TracesPanel onClose={() => {}} />);
        const alert = await screen.findByRole("alert");
        for (const [name, file] of [["portableCandidates", "portable.exe"], ["shellAssocOrphans", "assoc.exe"]]) {
          expect(!!screen.queryByText(file!)).toBe(name !== source);
        }
        fireEvent.click(alert.querySelector("button")!);
        await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
        for (const name of ["portableCandidates", "shellAssocOrphans"] as const) {
          expect(native[name]).toHaveBeenCalledTimes(name === source ? 2 : 1);
        }
      },
    );
  }

  it("explains the read-only checkup and shows friendly empty states", async () => {
    render(<TracesPanel onClose={() => {}} />);
    const L = t();
    expect(screen.getByText(L.tracesIntro)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", {name:L.openPrivacySettings}));
    expect(native.openPath).toHaveBeenCalledWith("ms-settings:privacy");
    expect(await screen.findByText(L.tracesPortableEmpty)).toBeTruthy();
    expect(screen.getByText(L.tracesTechSummary)).toBeTruthy();
    expect(document.querySelector("details")?.open).toBe(false);
  });

  it("offers row actions: open location for portable apps, copy path", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    native.portableCandidates.mockResolvedValue({
      candidates: [{ exe_path: "D:\\Portable\\tool.exe", rule_name: "Tool rule" }],
      omitted: 2,
    });

    render(<TracesPanel onClose={() => {}} />);
    const L = t();
    await screen.findByText(L.scanOmitted(2));
    expect(screen.getByText(`${L.tracesRulePrefix}Tool rule`)).toBeTruthy();
    expect(screen.getByText(L.scanOmitted(2))).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: `${L.openLocation}: D:\\Portable\\tool.exe` }));
    await waitFor(() => expect(native.openPath).toHaveBeenCalledWith("D:\\Portable\\tool.exe"));

    fireEvent.click(screen.getByRole("button", { name: `${L.copyPath}: D:\\Portable\\tool.exe` }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("D:\\Portable\\tool.exe"));
  });

  it("rescans on demand and closes through the header button", async () => {
    const onClose = vi.fn();
    render(<TracesPanel onClose={onClose} />);
    const L = t();
    await screen.findByText(L.tracesPortableEmpty);
    expect(native.portableCandidates).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: L.manageReload }));
    await waitFor(() => expect(native.portableCandidates).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(native.portableCandidates).toHaveBeenCalledTimes(2));

    fireEvent.click(screen.getByRole("button", { name: L.navBack }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("keeps an explicitly cataloged portable app across scans and removes only its catalog entry", async () => {
    const path = "D:\\Portable\\tool.exe";
    native.portableCandidates.mockResolvedValueOnce({ candidates: [{ exe_path: path, rule_name: "Tool rule" }], omitted: 0 });
    const L = t();
    const first = render(<TracesPanel onClose={() => {}} />);
    const add = await screen.findByRole("button", { name: `${L.tracesPortableRegister}: ${path}` });
    fireEvent.click(add);
    expect((add as HTMLButtonElement).disabled).toBe(true);
    expect(native.openPath).not.toHaveBeenCalled();
    first.unmount();

    render(<TracesPanel onClose={() => {}} />);
    await screen.findByText(L.tracesPortableEmpty);
    const summary = screen.getByText(L.tracesPortableCatalog(1));
    summary.closest("details")!.open = true;
    expect(screen.getByText(path)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: `${L.tracesPortableForget}: ${path}` }));
    expect(screen.queryByText(path)).toBeNull();
    expect(native.openPath).not.toHaveBeenCalled();
  });

  it("surfaces a failed scan as an error instead of an empty result", async () => {
    native.portableCandidates.mockRejectedValue("scan denied");
    render(<TracesPanel onClose={() => {}} />);
    expect((await screen.findByRole("alert")).textContent).toContain("scan denied");
    expect(screen.queryByText(t().tracesPortableEmpty)).toBeNull();
  });
});


it.each(["zh","en"] as const)("compares conflict and unknown targets without reporting or launching an orphan (%s)", async language=>{
  setLang(language);
  const L=t();
  for(const conflict of [true,false]){
    const observations=["HKCU","HKLM32"].map((view,index)=>({view,key:view+"\\Software\\Classes\\edit",
      target:index?"C:\\Other\\edit.exe":"C:\\Example\\edit.exe",reason:conflict?null:"denied",
      exists:conflict?Boolean(index):null,alternate:null,referenced:false}));
    const payload={orphans:[],omitted:0,completeness:{status:"complete",roots_scanned:13,failed_roots:[]},
      counts:{missing:0,unknown:Number(!conflict),conflict:Number(conflict),used:0,present:0},sources:[],
      details:[{entry:"edit",class:"url_protocol",status:conflict?"conflict":"unknown",origins:observations}]};
    native.shellAssocOrphans.mockResolvedValueOnce(payload);
    const panel=render(<TracesPanel onClose={vi.fn()}/>);
    const button=await screen.findByRole("button",{name:L.assocCompare});
    expect(screen.getByText(L.assocMissing+" 0")).toBeTruthy();
    expect(screen.getByText((conflict?L.assocConflict:L.assocUnknown)+" 1")).toBeTruthy();
    button.focus();fireEvent.click(button);
    for(const row of observations){
      expect(screen.getByText(row.target)).toBeTruthy();
      expect(screen.getByLabelText(new RegExp(row.view))).toBeTruthy();
    }
    fireEvent.keyDown(document.activeElement!,{key:"Escape"});
    expect(document.activeElement).toBe(button);
    expect(native.openPath).not.toHaveBeenCalled();
    panel.unmount();
  }
});
it("cancels just the association check and keeps late updates out of the next view",async()=>{
  let resolve!:(result:Awaited<ReturnType<typeof native.shellAssocOrphans>>)=>void;
  native.shellAssocOrphans.mockImplementationOnce(()=>new Promise(finish=>{resolve=finish;}));
  render(<TracesPanel onClose={vi.fn()}/>);
  fireEvent.click(await screen.findByRole("button",{name:t().cancelScan}));
  expect((native.shellAssocOrphans.mock.calls as unknown[][])[0]?.[0]).toMatchObject({aborted:true});
  fireEvent.click(await screen.findByRole("button",{name:t().assocRetry}));
  await waitFor(()=>expect(native.shellAssocOrphans).toHaveBeenCalledTimes(2));
  resolve({orphans:[{class:"url_protocol",key:"stale",exe_path:"stale.exe"}],omitted:0,completeness:{status:"complete",roots_scanned:1,failed_roots:[]}});
  await waitFor(()=>expect(screen.getByText(t().tracesPortableEmpty)).toBeTruthy());
  expect(native.portableCandidates).toHaveBeenCalledOnce();
  expect(screen.queryByText("stale.exe")).toBeNull();
});


it.each(["stop","vendor"] as const)("retains partial scope only for an explicit stop and rejects a late terminal result after %s",async action=>{
  const {act}=await import("@testing-library/react");
  const {vendorChanged}=await import("../lib/pendingSources");
  let finish!:(result:Awaited<ReturnType<typeof native.shellAssocOrphans>>)=>void;
  native.shellAssocOrphans.mockImplementationOnce(()=>new Promise(done=>{finish=done;}));
  const L=t();
  const view=render(<TracesPanel onClose={vi.fn()}/>);
  const stop=await screen.findByRole("button",{name:L.cancelScan});
  const [signal,progress]=native.shellAssocOrphans.mock.calls[0] as unknown as [AbortSignal,(v:unknown)=>void];
  const first={orphans:[],omitted:1,completeness:{status:"partial",roots_scanned:1,failed_roots:["late"]},
    counts:{missing:0,unknown:2,conflict:1,used:0,present:0},sources:[],
    details:[{entry:"unique-evidence",class:"open_command",status:"unknown",origins:[]}]};
  act(()=>progress(first));
  expect(screen.getByText(L.assocUnknown+" 2")).toBeTruthy();
  if(action==="stop"){
    stop.focus();fireEvent.click(stop);
    expect(screen.getByText(L.assocUnknown+" 2")).toBeTruthy();
    const retry=screen.getByRole("button",{name:L.assocRetry});
    expect(document.activeElement).toBe(retry);
    fireEvent.click(screen.getByRole("button",{name:L.assocCompare}));
    expect(view.container.textContent).toContain("unique-evidence");
    fireEvent.click(retry);
  }else{act(()=>vendorChanged());}
  expect(signal.aborted).toBe(true);
  await waitFor(()=>expect(native.shellAssocOrphans).toHaveBeenCalledTimes(2));
  await act(async()=>finish({orphans:[{class:"open_command",key:"late",exe_path:"late.exe"}],omitted:0,completeness:{status:"complete",roots_scanned:1,failed_roots:[]}}));
  expect(view.container.textContent).not.toContain("late.exe");
  expect(view.container.textContent).not.toContain("unique-evidence");
  expect(native.portableCandidates).toHaveBeenCalledOnce();
});


it.each(["scan:cancelled","scan:busy","lost"] as const)("keeps partial facts after terminal error %s and offers a single retry",async reason=>{
  const {act}=await import("@testing-library/react");
  let fail!:(v:string)=>void;
  native.shellAssocOrphans.mockImplementationOnce(()=>new Promise((_done,reject)=>{fail=reject;}));
  const L=t();
  render(<TracesPanel onClose={vi.fn()}/>);
  await screen.findByRole("button",{name:L.cancelScan});
  const [,progress]=native.shellAssocOrphans.mock.calls[0] as unknown as [AbortSignal,(v:unknown)=>void];
  act(()=>progress({orphans:[],omitted:0,completeness:{status:"partial",roots_scanned:2,failed_roots:["late"]},
    counts:{missing:0,unknown:2,conflict:1,used:0,present:0},sources:[],details:[]}));
  await act(async()=>fail(reason));
  expect(screen.getByText(L.assocUnknown+" 2")).toBeTruthy();
  expect(screen.getByText(L.assocConflict+" 1")).toBeTruthy();
  expect(screen.getByText(L.assocUnfinished)).toBeTruthy();
  const retry=screen.getByRole("button",{name:L.manageReload+" · "+L.shellAssocFailed});
  expect(screen.queryByRole("button",{name:L.assocRetry})).toBeNull();
  await act(async()=>fireEvent.click(retry));
  expect(screen.queryByText(L.assocUnknown+" 2")).toBeNull();
  expect(native.shellAssocOrphans).toHaveBeenCalledTimes(2);
  expect(native.portableCandidates).toHaveBeenCalledOnce();
});


it.each(["zh","en"] as const)("accounts for shared legacy results separately from other display limits in %s",async language=>{
  setLang(language);
  const L=t();
  const result={orphans:[],omitted:0,completeness:{status:"complete",roots_scanned:2,failed_roots:[]},
    counts:{missing:120,conflict:1,unknown:0,present:0,used:0},details:[],
    sources:[{view:"HKCU",kind:"classes",enumerated:121,enum_limit:10000,targets:121,target_limit:200,
      shown:121,merged:0,omitted:0,display_limit:120,shared_missing:120,displayed_by_status:{missing:120,conflict:1}}]};
  native.shellAssocOrphans.mockResolvedValueOnce(result);
  const view=render(<TracesPanel onClose={vi.fn()}/>);
  await screen.findByText(L.assocConflict+" 1");
  expect(view.container.textContent).toContain(L.assocConflict+" 1/120");
  expect(view.container.textContent).toContain(language==="zh"?"用户级失效项共用上限 120/120":"Shared missing entries 120/120");
});

for(const lang of ["zh","en"] as const)it.each(["partial","cancelled"])("keeps focus while retrying a %s association scan in "+lang,async mode=>{
  const {act}=await import("@testing-library/react");
  setLang(lang);
  const L=t();
  const initial={orphans:[],omitted:1,completeness:{status:"partial" as const,roots_scanned:1,failed_roots:["one"]},
    counts:{missing:0,unknown:1,conflict:0,used:0,present:0},sources:[],details:[]};
  if(mode==="partial")native.shellAssocOrphans.mockResolvedValueOnce(initial);
  else native.shellAssocOrphans.mockImplementationOnce(()=>new Promise(()=>{}));
  let finish!:()=>void;
  native.shellAssocOrphans.mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve({
    orphans:[],omitted:0,completeness:{status:"complete",roots_scanned:1,failed_roots:[]}});}));
  render(<TracesPanel onClose={vi.fn()}/>);
  if(mode==="cancelled"){
    const stop=await screen.findByRole("button",{name:L.cancelScan});
    const publish=(native.shellAssocOrphans.mock.calls[0] as unknown as [unknown,(v:unknown)=>void])[1];
    act(()=>publish(initial));stop.focus();fireEvent.click(stop);
  }
  const retry=await screen.findByRole("button",{name:L.assocRetry});
  retry.focus();fireEvent.click(retry);
  expect(document.activeElement?.tagName).toBe("H2");
  await act(async()=>finish());
  expect(document.activeElement?.tagName).toBe("H2");
  expect(native.shellAssocOrphans).toHaveBeenCalledTimes(2);
  expect(native.portableCandidates).toHaveBeenCalledOnce();
});

it.each(["refresh","complete","elsewhere"])("preserves keyboard ownership on trace reads (%s)",async mode=>{
  const {act}=await import("@testing-library/react");
  let finish!:(r:Awaited<ReturnType<typeof native.shellAssocOrphans>>)=>void;
  const hold=()=>new Promise<Awaited<ReturnType<typeof native.shellAssocOrphans>>>(done=>{finish=done;});
  if(mode!=="refresh")native.shellAssocOrphans.mockImplementationOnce(hold);
  render(<><button>Other action</button><TracesPanel onClose={vi.fn()}/></>);
  const other=screen.getByText("Other action");
  const button=await screen.findByRole("button",{name:mode==="refresh"?t().manageReload:t().cancelScan});
  button.focus();
  if(mode==="refresh"){
    native.shellAssocOrphans.mockImplementationOnce(hold);
    fireEvent.click(button);
    expect(document.activeElement?.tagName).toBe("H2");
  }
  if(mode==="elsewhere")other.focus();
  await act(async()=>finish({orphans:[],omitted:0,completeness:{status:"complete",roots_scanned:1,failed_roots:[]}}));
  if(mode==="elsewhere")expect(document.activeElement).toBe(other);
  else expect(document.activeElement?.tagName).toBe("H2");
  expect(native.openPath).not.toHaveBeenCalled();
});

it.each([true,false])("localizes clipboard completion after a language change (%s)",async saved=>{
  const {getToasts}=await import("../lib/toast");
  const previous=Object.getOwnPropertyDescriptor(navigator,"clipboard");
  let finish!:()=>void;
  const writeText=vi.fn(()=>new Promise<void>((resolve,reject)=>{finish=()=>saved?resolve():reject(new Error("clipboard"));}));
  Object.defineProperty(navigator,"clipboard",{configurable:true,value:{writeText}});
  const path="D:\\Fixture\\tool.exe";
  try {
    setLang("zh");
    native.portableCandidates.mockResolvedValue({candidates:[{exe_path:path,rule_name:"Tool"}],omitted:0});
    render(<TracesPanel onClose={vi.fn()}/>);
    fireEvent.click(await screen.findByText(t().copyPath));
    setLang("en");
    finish();
    await waitFor(()=>expect(getToasts().at(-1)?.message).toBe(saved?t().pathCopied:t().pathCopyFailed));
    expect(writeText).toHaveBeenCalledExactlyOnceWith(path);
  } finally {
    if(previous)Object.defineProperty(navigator,"clipboard",previous);
    else Reflect.deleteProperty(navigator,"clipboard");
    setLang("zh");
  }
});
