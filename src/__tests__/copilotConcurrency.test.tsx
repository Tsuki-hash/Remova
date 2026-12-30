// @vitest-environment jsdom
import { beforeEach, afterEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useAppFilter } from "../hooks/useAppFilter";
import { useSizeEstimate } from "../hooks/useSizeEstimate";
import { LARGE_APP_KB } from "../lib/decision";
import { CopilotPanel } from "../components/CopilotPanel";
import { api } from "../lib/api";
import { t } from "../i18n";
import type { InstalledApp, NlIntent } from "../types";
vi.mock("../lib/api", () => ({ api: { loadIgnore: vi.fn(), aiParseIntent: vi.fn(),
  beginSizeEstimate: vi.fn(), estimateDirSizeKb: vi.fn() } }));
vi.mock("../lib/toast", () => ({ toast: { info: vi.fn(), error: vi.fn() } }));
const endpoint = {provider:"ollama", base_url:"http://localhost:11434/v1", model:"demo"};
beforeEach(() => { vi.mocked(api.loadIgnore).mockResolvedValue({publishers:[],names:[]}); });
afterEach(() => { cleanup(); vi.resetAllMocks(); });
it("never sends a model request without a disclosed recipient", async () => {
  render(<CopilotPanel apps={[]} aiEnabled recipient={null} onApplyFilter={vi.fn()} onAnalyze={vi.fn()} />);
  const field=screen.getByRole("textbox");
  fireEvent.change(field,{target:{value:"Editor"}});
  await act(async()=>{fireEvent.keyDown(field,{key:"Enter"});});
  expect(api.aiParseIntent).not.toHaveBeenCalled();
});


for (const view of ["all", "recent", "name", "large", "cross"] as const) {
  it.each(["waiting", "ready", "local"])("binds "+view+" results to the visible sample while estimating (%s)", async phase => {
    const apps = ["Alpha", "Beta"].map((name, i) => ({
      name, registry_key: name, source: "HKLM", publisher: "", install_location: "C:\\Demo\\" + name,
      install_date: new Date().toLocaleDateString("sv-SE"), estimated_size_kb: i ? 0 : LARGE_APP_KB + 1,
    } as InstalledApp));
    const empty: string[] = [];
    let finish!: () => void;
    let estimate!: () => void;
    vi.mocked(api.estimateDirSizeKb).mockImplementationOnce(() => new Promise(resolve => {
      estimate = () => resolve({ kb: view === "cross" ? LARGE_APP_KB + 5 : 42, capped: false });
    }));
    vi.mocked(api.aiParseIntent).mockImplementationOnce(() => new Promise(resolve => {
      finish = () => resolve({action:"list", filter:{name_like:"alpha"}} as NlIntent);
    }));
    const apply = vi.fn();
    function Page() {
      const { sizeOf } = useSizeEstimate(apps, false);
      const { filtered, visibleApps } = useAppFilter({
        apps, copilotList: null, deferredQ: "", category: view === "cross" ? "large" : view === "name" ? "all" : view,
        sortCol: view === "name" ? "name" : null, sortDesc: false, sizeOf, ignorePub: empty, ignoreName: empty,
        setSortCol: vi.fn(), setSortDesc: vi.fn(),
      });
      return <><output aria-label="sample">{filtered.map(a => a.name).join(",")}</output>
        <CopilotPanel apps={visibleApps} inventory={apps} recipient={endpoint} sampleApps={filtered}
          aiEnabled={phase !== "local"} onApplyFilter={apply} onAnalyze={vi.fn()} /></>;
    }
    render(<Page/>);
    const input = screen.getByRole("textbox");
    fireEvent.change(input, { target: { value: "Alpha" } });
    await act(async () => { fireEvent.keyDown(input, {key:"Enter"}); });
    if (phase === "ready") await act(async () => finish());
    const sample = view === "large" || view === "cross" ? ["Alpha"] : ["Alpha", "Beta"];
    expect(screen.getByRole("status", {name:"sample"}).textContent).toBe(sample.join(","));
    if (phase !== "local") expect(api.aiParseIntent).toHaveBeenCalledWith("Alpha", sample, endpoint);
    await act(async () => estimate());
    if (phase === "waiting") await act(async () => finish());
    expect(api.aiParseIntent).toHaveBeenCalledTimes(phase === "local" ? 0 : 1);
    if (view === "cross") {
      expect(screen.getByRole("status", {name:"sample"}).textContent).toBe("Beta,Alpha");
      expect(screen.queryByRole("button", { name:t().copilotApply })).toBeNull();
    } else {
      fireEvent.click(screen.getByRole("button", { name:t().copilotApply }));
      expect(apply).toHaveBeenCalledWith([apps[0]], expect.anything());
    }
  });
}

it.each(["order","recipient","rules"])("rejects late completions after changing %s", async change => {
  const apps = ["Alpha","Beta"].map(name=>({name, publisher:""} as InstalledApp));
  let finish!: () => void;
  vi.mocked(api.aiParseIntent).mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({action:"list", filter:{}} as NlIntent);
  }));
  const panel = (changed:boolean) => <CopilotPanel inventory={apps} aiEnabled onApplyFilter={vi.fn()} onAnalyze={vi.fn()}
    apps={changed && change === "rules" ? apps.slice(0,1) : apps}
    sampleApps={changed && change === "order" ? [...apps].reverse() : apps}
    recipient={changed && change === "recipient" ? {...endpoint,model:"changed"} : endpoint}/>;
  const ui = render(panel(false));
  const field = screen.getByRole("textbox");
  fireEvent.change(field,{target:{value:"all apps"}});
  await act(async()=>{fireEvent.keyDown(field,{key:"Enter"});});
  ui.rerender(panel(true));
  await act(async()=>finish());
  expect(api.aiParseIntent).toHaveBeenCalledOnce();
  expect(screen.queryByRole("button",{name:t().copilotApply})).toBeNull();
});

it("submits only explicit Enter, never IME selection, held or consumed keys", async () => {
  const apps = [{ name: "Editor", publisher: "" }] as InstalledApp[];
  vi.mocked(api.aiParseIntent).mockResolvedValue({action:"list",filter:{}} as NlIntent);
  render(<CopilotPanel apps={apps} recipient={endpoint} aiEnabled onApplyFilter={vi.fn()} onAnalyze={vi.fn()} />);
  const input = screen.getByRole("textbox");
  fireEvent.change(input, { target: { value: "拼音" } });
  for (const init of [{isComposing:true}, {keyCode:229}, {repeat:true}, {cancelable:true}]) {
    const key = new KeyboardEvent("keydown", {key:"Enter", bubbles:true, ...init});
    if (key.cancelable) key.preventDefault();
    await act(async () => {fireEvent(input, key);});
  }
  expect(api.aiParseIntent).not.toHaveBeenCalled();
  await act(async () => {fireEvent.keyDown(input, {key:"Enter"});});
  expect(api.aiParseIntent).toHaveBeenCalledTimes(1);
});

it("sends only visible names still allowed by the current rules to the disclosed target", async () => {
  const apps = ["Visible", "Now ignored", "Outside search"].map(name => ({name, publisher:""} as InstalledApp));
  const recipient = {provider:"ollama", base_url:"http://localhost:11434/v1", model:"sample"};
  vi.mocked(api.loadIgnore).mockResolvedValue({ names:["Now ignored"], publishers:[], paths:[] });
  vi.mocked(api.aiParseIntent).mockResolvedValue({action:"list",filter:{}} as NlIntent);
  render(<CopilotPanel apps={apps} sampleApps={apps.slice(0,2)} recipient={recipient}
    aiEnabled onApplyFilter={vi.fn()} onAnalyze={vi.fn()} />);
  expect(screen.getByText(t().filterDisclosure("http://localhost:11434", 2))).toBeTruthy();
  const input = screen.getByRole("textbox");
  fireEvent.change(input, {target:{value:"Visible"}});
  await act(async () => {fireEvent.keyDown(input,{key:"Enter"});});
  expect(api.aiParseIntent).toHaveBeenCalledWith("Visible",["Visible"],recipient);
});

it.each([0,1,41])("binds explicit submissions to at most forty visible names (%i)", async count=>{
  const apps=Array.from({length:count},(_,i)=>({name:"Visible "+i,publisher:""} as InstalledApp));
  const target={provider:"ollama",base_url:"http://localhost:11434/v1",model:"fixture"};
  vi.mocked(api.aiParseIntent).mockResolvedValue({action:"list",filter:{}} as NlIntent);
  render(<CopilotPanel apps={apps} recipient={target} aiEnabled onApplyFilter={vi.fn()} onAnalyze={vi.fn()}/>);
  expect(screen.getByText(t().filterDisclosure("http://localhost:11434", Math.min(40,count)))).toBeTruthy();
  const input=screen.getByRole("textbox");
  fireEvent.change(input,{target:{value:"find"}});
  expect(api.aiParseIntent).not.toHaveBeenCalled();
  await act(async()=>{fireEvent.keyDown(input,{key:"Enter"});});
  expect(api.aiParseIntent).toHaveBeenCalledOnce();
  expect(api.aiParseIntent).toHaveBeenCalledWith("find",apps.slice(0,40).map(a=>a.name),target);
});

it("guards repeated Enter and ignores a superseded response", async () => {
  const apps = ["Alpha", "Beta"].map(name => ({ name, publisher: "" } as InstalledApp));
  const resolvers: ((value: NlIntent) => void)[] = [];
  vi.mocked(api.aiParseIntent).mockImplementation(() => new Promise(resolve => resolvers.push(resolve)));
  const apply = vi.fn();
  render(<CopilotPanel apps={apps} recipient={endpoint} aiEnabled onApplyFilter={apply} onAnalyze={vi.fn()} />);
  const input = screen.getByRole("textbox");
  fireEvent.change(input, { target: { value: "Alpha" } });
  fireEvent.keyDown(input, { key: "Enter" });
  await act(async () => {});
  fireEvent.keyDown(input, { key: "Enter" });
  await act(async () => {});
  expect(api.aiParseIntent).toHaveBeenCalledTimes(1);
  fireEvent.change(input, { target: { value: "Beta" } });
  fireEvent.keyDown(input, { key: "Enter" });
  await act(async () => {});
  const intent = (name: string): NlIntent => ({ action: "list", filter: { name_like: name,
    publisher: null, size_gt_kb: null, installed_after: null }, include_leftovers: false, note: name });
  await act(async () => resolvers[1]!(intent("Beta")));
  await act(async () => resolvers[0]!(intent("Alpha")));
  fireEvent.click(screen.getByRole("button", { name: t().copilotApply }));
  expect(apply).toHaveBeenCalledWith([apps[1]], intent("Beta"));
  fireEvent.change(input, { target: { value: "Changed" } });
  expect(screen.queryByRole("button", { name: t().copilotApply })).toBeNull();
});
it("offers only supported examples while offline", () => {
  render(<CopilotPanel apps={[]} aiEnabled={false} onApplyFilter={vi.fn()} onAnalyze={vi.fn()} />);
  expect(screen.queryByRole("button", { name: t().smartFilterExample3 })).toBeNull();
  expect(screen.queryByRole("button", { name: t().smartFilterExample4 })).toBeNull();
  expect(screen.getByRole("button", { name: t().smartFilterExample2 })).toBeTruthy();
});

it("explains unsupported local input inline without contacting a model", async () => {
  const { toast } = await import("../lib/toast");
  render(<CopilotPanel apps={[]} aiEnabled={false} onApplyFilter={vi.fn()} onAnalyze={vi.fn()} />);
  const field = screen.getByRole("textbox");
  fireEvent.change(field, {target:{value:"你是谁"}});
  fireEvent.keyDown(field, {key:"Enter"});
  expect(await screen.findByText(t().copilotOfflineUnsupported)).toBeTruthy();
  expect(toast.error).not.toHaveBeenCalled();
  expect(api.aiParseIntent).not.toHaveBeenCalled();
  fireEvent.change(field, {target:{value:"Adobe"}});
  expect(screen.queryByText(t().copilotOfflineUnsupported)).toBeNull();
});

// `applyFilter` used to compare `install_date` as a raw string, so every
// registry date that was not already `YYYY-MM-DD` silently matched nothing.
it("applies the AI date filter across every install-date shape", async () => {
  const apps = [
    { name: "Recent", install_date: "2026/01/05", publisher: "" } as InstalledApp,
    { name: "RecentCompact", install_date: "20260105", publisher: "" } as InstalledApp,
    { name: "Old", install_date: "2024-01-15", publisher: "" } as InstalledApp,
    { name: "Undated", install_date: "", publisher: "" } as InstalledApp,
  ];
  let resolveIntent!: (value: NlIntent) => void;
  vi.mocked(api.aiParseIntent).mockImplementation(() => new Promise<NlIntent>(resolve => { resolveIntent = resolve; }));
  const apply = vi.fn();
  render(<CopilotPanel apps={apps} recipient={endpoint} aiEnabled onApplyFilter={apply} onAnalyze={vi.fn()} />);
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "recently installed" } });
  fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
  await act(async () => {});
  await act(async () => resolveIntent({ action: "list", filter: { name_like: null, publisher: null,
    size_gt_kb: null, installed_after: "2025-12-11" }, include_leftovers: false, note: "recently installed" }));
  fireEvent.click(screen.getByRole("button", { name: t().copilotApply }));
  expect(apply.mock.calls[0]![0].map((a: InstalledApp) => a.name)).toEqual(["Recent", "RecentCompact"]);
});

// An unparseable cutoff must not silently match every row.
it("fails closed when the AI date filter cannot be parsed", async () => {
  const { toast } = await import("../lib/toast");
  const apps = [{ name: "Any", install_date: "2024-01-15", publisher: "" } as InstalledApp];
  let resolveIntent!: (value: NlIntent) => void;
  vi.mocked(api.aiParseIntent).mockImplementation(() => new Promise<NlIntent>(resolve => { resolveIntent = resolve; }));
  const apply = vi.fn();
  render(<CopilotPanel apps={apps} recipient={endpoint} aiEnabled onApplyFilter={apply} onAnalyze={vi.fn()} />);
  fireEvent.change(screen.getByRole("textbox"), { target: { value: "installed recently" } });
  fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
  await act(async () => {});
  await act(async () => resolveIntent({ action: "list", filter: { name_like: null, publisher: null,
    size_gt_kb: null, installed_after: "sometime last spring" }, include_leftovers: false, note: "x" }));
  // Nothing can satisfy an unparseable cutoff, so no list can be applied.
  const applyButton = screen.getByRole("button", { name: t().copilotApply });
  expect(applyButton.hasAttribute("disabled")).toBe(true);
  fireEvent.click(applyButton);
  expect(apply).not.toHaveBeenCalled();
  expect(vi.mocked(toast.info).mock.calls.some(call => call[0] === t().copilotNoMatch)).toBe(true);
});

it.each([true,false])("offers only filtering for destructive intent (online=%s)", async online => {
  const apps = [{name:"Alpha",publisher:""} as InstalledApp];
  vi.mocked(api.aiParseIntent).mockResolvedValue({action:"batch_uninstall",filter:{name_like:"Alpha"}} as unknown as NlIntent);
  const apply=vi.fn();
  const analyze=vi.fn();
  render(<CopilotPanel apps={apps} recipient={endpoint} aiEnabled={online} onApplyFilter={apply} onAnalyze={analyze} />);
  const input=screen.getByRole("textbox");
  fireEvent.change(input,{target:{value:"force Alpha"}});
  fireEvent.keyDown(input,{key:"Enter"});
  fireEvent.click(await screen.findByRole("button",{name:t().copilotApply}));
  expect(apply).toHaveBeenCalledWith(apps,expect.objectContaining({action:"list"}));
  expect(analyze).not.toHaveBeenCalled();
});

it.each([true,false])("checks fresh visibility before sampling or matching (online %s)", async online => {
  const apps = Array.from({length:45},(_,i)=>({ name:"App "+i, publisher:i===1?"Other":"P",
    install_location:i===2?"C:/Hidden/App":"C:/public" } as InstalledApp));
  apps.push({...apps[2]!,name:"app 3"});
  const apply = vi.fn();
  vi.mocked(api.loadIgnore).mockResolvedValueOnce({names:["App 0"], publishers:["other"],paths:["C:\\hidden"]});
  vi.mocked(api.aiParseIntent).mockResolvedValue({action:"list",filter:{}} as NlIntent);
  render(<CopilotPanel apps={apps} recipient={endpoint} aiEnabled={online} onApplyFilter={apply} onAnalyze={vi.fn()} />);
  const input = screen.getByRole("textbox");
  fireEvent.change(input,{target:{value:"all apps"}});
  const parse = async () => { await act(async()=>{fireEvent.keyDown(input,{key:"Enter"});}); };
  await parse();
  if (online) expect(api.aiParseIntent).toHaveBeenCalledWith("all apps",apps.slice(4,44).map(a=>a.name),endpoint);
  else expect(api.aiParseIntent).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", {name:t().copilotApply}));
  expect(apply.mock.calls[0]![0]).toEqual(apps.slice(3,45));
  vi.mocked(api.loadIgnore).mockRejectedValueOnce(new Error("denied"));
  await parse();
  expect(api.aiParseIntent).toHaveBeenCalledTimes(online ? 1 : 0);
  expect(screen.queryByRole("button",{name:t().copilotApply})).toBeNull();
  await parse();
  fireEvent.click(screen.getByRole("button", {name:t().copilotApply}));
  expect(apply.mock.calls[1]![0]).toEqual(apps);
});

it("omits a name shared with an already hidden publisher from the IPC sample", async () => {
  const visible = ["Editor", "Public"].map(name => ({ name, publisher: "Visible" } as InstalledApp));
  const inventory = [...visible, { ...visible[0]!, name: " editor ", publisher: "Hidden" }];
  vi.mocked(api.loadIgnore).mockResolvedValueOnce({ publishers: ["Hidden"], names: [] });
  vi.mocked(api.aiParseIntent).mockResolvedValue({ action: "list", filter: {} } as NlIntent);
  const apply = vi.fn();
  render(<CopilotPanel apps={visible} inventory={inventory} recipient={endpoint} aiEnabled onApplyFilter={apply} onAnalyze={vi.fn()} />);
  const input = screen.getByRole("textbox");
  fireEvent.change(input, { target: { value: "all apps" } });
  fireEvent.keyDown(input, { key: "Enter" });
  fireEvent.click(await screen.findByRole("button", { name: t().copilotApply }));
  expect(api.aiParseIntent).toHaveBeenCalledWith("all apps", ["Public"],endpoint);
  expect(apply).toHaveBeenCalledWith(visible, expect.anything());
});

it.each(["zh","en"] as const)("retains the inline rule failure when language changes to %s during lookup",async lang=>{
  const {setLang}=await import("../i18n");
  const {toast}=await import("../lib/toast");
  let finish!:()=>void;
  vi.mocked(api.loadIgnore).mockImplementationOnce(()=>new Promise(resolve=>{
    finish=()=>resolve({publishers:[],names:[]});
  }));
  try {
    setLang(lang==="zh"?"en":"zh");
    render(<CopilotPanel apps={[]} aiEnabled={false} onApplyFilter={vi.fn()} onAnalyze={vi.fn()}/>);
    const field=screen.getByRole("textbox");
    fireEvent.change(field,{target:{value:"你是谁"}});
    fireEvent.keyDown(field,{key:"Enter"});
    setLang(lang);
    await act(async()=>finish());
    expect(screen.queryByText(t().copilotOfflineUnsupported)).toBeTruthy();
    expect(toast.error).not.toHaveBeenCalled();
    expect(api.aiParseIntent).not.toHaveBeenCalled();
  } finally {setLang("zh");}
});
