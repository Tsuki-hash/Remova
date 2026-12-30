// @vitest-environment jsdom
import { inspectTool } from "../../scripts/acceptance/secondary-readiness.cjs";
import { DiskOverviewPanel } from "../components/DiskOverviewPanel";
import { ScopedScanPanel } from "../components/ScopedScanPanel";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { BrokenInstallsPanel } from "../components/BrokenInstallsPanel";
import { VectorsPanel } from "../components/AuditPanels";
import { setLang, t } from "../i18n";

const native = vi.hoisted(() => ({
  listLocalDrives:vi.fn(async(): Promise<{is_system:boolean;letter:string;total_gb:number;free_gb:number}[]>=>[]),
  junctionLedger:vi.fn(async()=>({entries:[],omitted:0,degraded_roots:[]})),
  spaceTriage:vi.fn(),
  regenerableLayouts:vi.fn(async()=>({items:[],omitted:0,unverified:0})),
  brokenInstalls: vi.fn(),
  installVectors: vi.fn(),
  beginAssociationScan: vi.fn(async () => 1),
  cancelAssociationScan: vi.fn(async () => false),
  associationScanProgress: vi.fn(async () => null),
}));
vi.mock("../lib/api", () => ({ api: native }));
afterEach(() => { cleanup(); vi.clearAllMocks(); setLang("zh"); });

const noop = () => {};
const cases = [
  ["broken installs", () => <BrokenInstallsPanel onClose={noop} onError={noop} />, native.brokenInstalls, () => t().brokenInstallsEmpty],
  ["install sources", () => <VectorsPanel onClose={noop} />, native.installVectors, () => t().vectorsEmpty],
] as const;

it.each(["zh","en"] as const)("separates failed visibility checks from hidden and readable installations in %s",async lang=>{
  setLang(lang);
  const L=t();
  const row={vector_id:"hidden-0-0",source:"HKCU",name:"",install_location:"",registry_key:"",version:"",per_user:true,estimated_size_kb:0};
  const snapshot={items:[{family:"",vectors:[row]}],completeness:{status:"complete",roots_scanned:4,failed_roots:[]}};
  native.installVectors.mockResolvedValueOnce({...snapshot,rules_unavailable:true})
    .mockResolvedValueOnce({...snapshot,rules_unavailable:false})
    .mockResolvedValueOnce({...snapshot,items:[{family:"visible",vectors:[{...row,name:"Visible"}]}]});
  render(<VectorsPanel onClose={noop}/>);
  expect(await screen.findByText(L.inventoryRules)).toBeTruthy();
  expect(screen.queryByText(L.backendAppIgnored)).toBeNull();
  fireEvent.click(screen.getByRole("button",{name:L.manageReload}));
  expect(await screen.findByText(L.backendAppIgnored)).toBeTruthy();
  expect(screen.queryByText(L.inventoryRules)).toBeNull();
  fireEvent.click(screen.getByRole("button",{name:L.manageReload}));
  expect(await screen.findByText("visible")).toBeTruthy();
});

it("only mounts vector rows after a family is opened", async () => {
  native.installVectors.mockResolvedValue({
    items: [
      { family: "alpha", vectors: [{ vector_id: "HKLM64|a", source: "HKLM64", name: "Alpha", version: "1", install_location: "C:\\Alpha", registry_key: "a", estimated_size_kb: 10, per_user: false }] },
      { family: "beta", vectors: [{ vector_id: "HKCU|b", source: "HKCU", name: "Beta", version: "2", install_location: "C:\\Beta", registry_key: "b", estimated_size_kb: 20, per_user: true }] },
    ],
    completeness: { status: "complete", roots_scanned: 4, failed_roots: [] },
  });
  render(<VectorsPanel onClose={noop} />);
  expect(await screen.findByText("alpha")).toBeTruthy();
  expect(screen.getByText("beta")).toBeTruthy();
  expect(screen.queryByText("C:\\Alpha")).toBeNull();
  expect(screen.queryByText("C:\\Beta")).toBeNull();
  const alpha = screen.getByText("alpha").closest("details")!;
  alpha.open = true;
  fireEvent(alpha, new Event("toggle"));
  expect(screen.getByText("C:\\Alpha")).toBeTruthy();
  expect(screen.queryByText("C:\\Beta")).toBeNull();
  alpha.open = false;
  fireEvent(alpha, new Event("toggle"));
  expect(screen.queryByText("C:\\Alpha")).toBeNull();
  expect(native.installVectors).toHaveBeenCalledTimes(1);
});


async function withBrowserLayout(run: (probe:(title:string)=>Promise<string>)=>Promise<void>){
  const observer = { waitForFunction: async (fn:(selector:string)=>unknown, selector:string) => {
    const result = fn(selector);
    if (!result) throw new Error("waiting");
    return { jsonValue:async()=>result, dispose:async()=>{} };
  }};
  // jsdom has no renderer. Supply layout and text only, never scan status.
  const rects = vi.spyOn(HTMLElement.prototype,"getClientRects").mockReturnValue([new DOMRect(0,0,50,20)] as unknown as DOMRectList);
  const oldText = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "innerText");
  Object.defineProperty(HTMLElement.prototype,"innerText",{configurable:true,get(){return this.textContent;}});
  try { await run(title=>inspectTool(observer,title)); }
  finally {
    rects.mockRestore();
    if (oldText) Object.defineProperty(HTMLElement.prototype,"innerText",oldText);
    else Reflect.deleteProperty(HTMLElement.prototype, "innerText");
  }
}

it("observes actual inventory outcomes through the browser readiness collector",async()=>{
  const L=t();
  await withBrowserLayout(async inspect=>{
    for (const status of ["complete","failed","partial","cancelled","unknown"] as const) {
      native.installVectors.mockResolvedValueOnce({items:[],omitted:0,
        completeness:{status,roots_scanned:1,failed_roots:status==="complete"?[]:["fixture"]}});
      const ui=render(<div className="shell-child-title"><div id="remova-more-tool-panel">
        <VectorsPanel onClose={noop}/><div role="note">Read only</div>
      </div></div>);
      const refresh=screen.getByRole("button",{name:L.manageReload});
      await waitFor(()=>expect(refresh.hasAttribute("disabled")).toBe(false));
      const result=inspect(L.vectorsTitle);
      if(status==="complete") await expect(result).resolves.toBe("ready");
      else await expect(result).rejects.toThrow(status);
      ui.unmount();
    }
  });
});

for (const lang of ["zh","en"] as const) {
  it.each(["none","normal","partial","failed"] as const)("waits for every disk source in "+lang+" (%s)", async mode=>{
    if (mode!=="none") native.listLocalDrives.mockResolvedValueOnce([{is_system:true,letter:"C",total_gb:512,free_gb:128}]);
    setLang(lang);
    let finish!:()=>void;
    native.spaceTriage.mockReturnValueOnce(new Promise((resolve,reject)=>{finish=()=>mode==="failed"?reject(Error("fixture")):resolve({entries:[],truncated:mode==="partial"});}));
    await withBrowserLayout(async inspect=>{
      await act(async()=>{render(<div className="shell-child-title"><div id="remova-more-tool-panel">
        <DiskOverviewPanel onClose={noop}/>
      </div></div>);});
      expect(document.querySelector("progress")?.value).toBe(3);
      await expect(inspect(t().diskOverviewTitle)).rejects.toThrow("waiting");
      await act(async()=>finish());
      if(mode==="partial"||mode==="failed"){
        await expect(inspect(t().diskOverviewTitle)).rejects.toThrow("scan "+mode);
      } else {
        await expect(inspect(t().diskOverviewTitle)).resolves.toBe("ready");
      }
      if(mode!=="none") expect(document.querySelector(".remova-volume-overview [max]")?.getAttribute("value")).toBe("384");
    });
  });
  for (const mode of ["installer","toolcache"] as const) {
    it.each(["complete","unreadable","omitted","empty shells"])("checks "+lang+" "+mode+" scan %s",async reason=>{
      setLang(lang);
      const title=mode==="installer"?t().installerTitle:t().toolcacheTitle;
      const scan=async()=>({items:[],omitted:reason==="omitted"?2:0,
        degraded:reason==="unreadable"?["unavailable"]:reason==="empty shells"?["empty_shells_skipped:3"]:[]});
      await withBrowserLayout(async inspect=>{
        await act(async()=>{render(<div className="shell-child-title"><div id="remova-more-tool-panel">
          <ScopedScanPanel title={title} hint="" scan={scan} cleanupSource={mode}
            appName="test" onClose={noop} onLastReport={noop} onError={noop}/>
        </div></div>);});
        if(reason==="complete"||reason==="empty shells") await expect(inspect(title)).resolves.toBe("ready");
        else await expect(inspect(title)).rejects.toThrow("partial");
      });
    });
  }
}

it.each(["zh", "en"] as const)("paginates large family lists without rescanning (%s)", async language => {
  setLang(language);
  const L = t();
  native.installVectors.mockResolvedValue({
    items: Array.from({ length: 500 }, (_, i) => ({ family: `Product ${i + 1}`, vectors: [] })),
    completeness: { status: "complete", roots_scanned: 4, failed_roots: [] },
  });
  const { container } = render(<VectorsPanel onClose={noop} />);
  expect(await screen.findByText(L.vectorsPage(1, 5))).toBeTruthy();
  expect(container.querySelectorAll("summary")).toHaveLength(100);
  const next = screen.getByRole("button", { name: L.vectorsNextPage });
  next.focus();
  for (let i = 0; i < 4; i++) fireEvent.click(next);
  expect(screen.getByText(L.vectorsPage(5, 5))).toBeTruthy();
  expect(screen.getByText("Product 500")).toBeTruthy();
  expect(screen.queryByText("Product 1")).toBeNull();
  expect(document.activeElement).toBe(next);
  expect(next.getAttribute("aria-disabled")).toBe("true");
  fireEvent.click(next);
  expect(screen.getByText(L.vectorsPage(5, 5))).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: L.vectorsPreviousPage }));
  expect(screen.getByText(L.vectorsPage(4, 5))).toBeTruthy();
  expect(native.installVectors).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button", { name: L.manageReload }));
  expect(await screen.findByText(L.vectorsPage(1, 5))).toBeTruthy();
  expect(native.installVectors).toHaveBeenCalledTimes(2);
});


it.each(cases)("reports failed and partial inventory before a confirmed empty result for %s", async (_name, Panel, scan, empty) => {
  const L = t();
  scan.mockResolvedValueOnce({ items: [], omitted: 0, completeness: { status: "failed", roots_scanned: 0, failed_roots: ["HKLM64"] } })
    .mockResolvedValueOnce({ items: [], omitted: 0, completeness: { status: "partial", roots_scanned: 2, failed_roots: ["HKCU"] } })
    .mockResolvedValueOnce({ items: [], omitted: 0, completeness: { status: "complete", roots_scanned: 4, failed_roots: [] } });
  render(<Panel />);
  expect(await screen.findByText(L.scanCompletenessFailed)).toBeTruthy();
  expect(screen.queryByText(empty())).toBeNull();
  expect(screen.getByText("HKLM64")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: L.manageReload }));
  expect(await screen.findByText(L.scanCompletenessPartial)).toBeTruthy();
  expect(screen.queryByText(empty())).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: L.manageReload }));
  expect(await screen.findByText(empty())).toBeTruthy();
  expect(screen.queryByRole("note")).toBeNull();
  expect(scan).toHaveBeenCalledTimes(3);
});

it.each(["zh","en"] as const)("retains keyboard focus on installation refresh in %s",async lang=>{
  setLang(lang);
  const data={items:[],omitted:0,completeness:{status:"complete",roots_scanned:3,failed_roots:[]}};
  let finish!:()=>void;
  native.installVectors.mockResolvedValueOnce(data).mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve(data);}));
  render(<><VectorsPanel onClose={noop}/><button>Elsewhere</button></>);
  const refresh=screen.getByRole<HTMLButtonElement>("button",{name:t().manageReload});
  await waitFor(()=>expect(refresh.disabled).toBe(false));
  refresh.focus();
  fireEvent.click(refresh);
  expect(document.activeElement?.textContent).toBe(t().vectorsTitle);
  const other=screen.getByText("Elsewhere");
  other.focus();
  await act(async()=>finish());
  expect(document.activeElement).toBe(other);
});
