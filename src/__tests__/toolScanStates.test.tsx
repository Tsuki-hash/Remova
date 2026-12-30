// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { setLang, t } from "../i18n";
import { ToolchainPanel } from "../components/ToolchainPanel";
import { FirewallRulesPanel } from "../components/FirewallRulesPanel";
import { TracesPanel } from "../components/TracesPanel";

const core = vi.hoisted(() => ({ appIconData: vi.fn(async () => null), auditToolchains: vi.fn(), firewallOrphans: vi.fn(),
  findProjectConsumers: vi.fn(), portableCandidates: vi.fn(),
  shellAssocOrphans: vi.fn() }));
vi.mock("../lib/api", () => ({ api: core }));
const complete = { status: "complete", roots_scanned: 1, failed_roots: [] };
const noop = () => {};
beforeEach(() => {
  vi.resetAllMocks();
  localStorage.clear();
  core.portableCandidates.mockResolvedValue({ candidates: [], omitted: 0, incomplete: false });
  core.shellAssocOrphans.mockResolvedValue({ orphans: [], omitted: 0, completeness: complete });
});
afterEach(() => { cleanup(); setLang("zh"); });

it.each(["zh", "en"] as const)("failed toolchain refresh clears old results and retry publishes the new inventory in %s", async language => {
  setLang(language);
  const inventory = { vswhere_available: true, instances: [], sdks: [{ tool: "dotnet", present: true, detail: "8.0.100" }],
    package_cache_kb: 0, package_cache_capped: false, notes: [], completeness: complete };
  core.auditToolchains.mockResolvedValueOnce(inventory).mockRejectedValueOnce(new Error("fixture audit unavailable"))
    .mockResolvedValueOnce({ ...inventory, sdks: [] });
  render(<ToolchainPanel onClose={noop} />);
  const sdk = await screen.findByText("dotnet");
  expect(sdk.nextElementSibling?.textContent).toBe("8.0.100");
  fireEvent.click(screen.getByRole("button", { name: t().manageReload }));
  expect((await screen.findByRole("alert")).textContent).toContain("fixture audit unavailable");
  expect(document.body.contains(sdk)).toBe(false);
  expect(screen.queryByText("8.0.100")).toBeNull();
  expect(screen.queryByText(t().toolchainNoInstances)).toBeNull();
  expect(screen.queryByRole("note")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: t().manageReload }));
  await screen.findByText(t().toolchainNoInstances);
});

it.each(["zh", "en"] as const)("keyboard retry keeps focus inside the trace panel in %s", async language => {
  setLang(language);
  let release!: (value: unknown) => void;
  core.portableCandidates.mockRejectedValueOnce(new Error("fixture unavailable"))
    .mockImplementationOnce(() => new Promise(resolve => { release = resolve; }));
  render(<TracesPanel onClose={noop} />);
  const button = (await screen.findByRole("alert")).querySelector("button")!;
  button.focus();
  expect(document.activeElement).toBe(button);
  fireEvent.click(button);
  await screen.findByRole("status");
  expect(document.activeElement).toBe(screen.getByRole("heading", {name: t().tracesTitle}));
  const back = screen.getByRole("button", { name: t().navBack });
  back.focus();
  await act(async () => release({ candidates: [], omitted: 0, incomplete: false }));
  expect(await screen.findByText(t().tracesPortableEmpty)).toBeTruthy();
  expect(document.activeElement).toBe(back);
  expect(core.portableCandidates).toHaveBeenCalledTimes(2);
});

it.each(["zh","en"] as const)("initial toolchain scan shows a localized loading state in %s", language => {
  setLang(language);
  core.auditToolchains.mockImplementationOnce(() => new Promise(() => {}));
  render(<ToolchainPanel onClose={noop} />);
  expect(screen.getByRole("button", {name:t().loadingGeneric}).hasAttribute("disabled")).toBe(true);
  expect(screen.getByRole("status").textContent).toBe(t().loadingGeneric);
  expect(screen.queryByRole("note")).toBeNull();
});

it.each(["traces","toolchain"])("retranslates a retained %s read in place",async mode=>{
  const traces=mode==="traces";
  const load=traces?core.portableCandidates:core.auditToolchains;
  load.mockRejectedValueOnce(new Error("inventory:rules"));
  const page=()=>traces?<TracesPanel onClose={noop}/>:<ToolchainPanel onClose={noop}/>;
  const view=render(page());
  const alert=await screen.findByRole("alert");
  expect(alert.textContent).toContain(t().inventoryRules);
  const retry=alert.querySelector("button");
  retry?.focus();
  setLang("en");
  view.rerender(page());
  expect(screen.getByRole("alert")).toBe(alert);
  if (retry) expect(document.activeElement).toBe(retry);
  expect(alert.textContent).toContain(t().inventoryRules);
  expect(load).toHaveBeenCalledOnce();
});

for(const tool of ["toolchain","firewall"]){
  it.each(["ready","failed","moved"])("keeps keyboard focus during "+tool+" reload (%s)",async mode=>{
    const load=tool==="toolchain"?core.auditToolchains:core.firewallOrphans;
    const reply={completeness:complete,instances:[],rules:[],vswhere_available:true};
    let finish!:()=>void;
    load.mockResolvedValueOnce(reply).mockImplementationOnce(()=>new Promise((ok,fail)=>{
      finish=()=>mode==="failed"?fail(new Error("read")):ok(reply);
    }));
    render(<><button>Elsewhere</button>{tool==="toolchain"?<ToolchainPanel onClose={noop}/>:
      <FirewallRulesPanel onClose={noop} onError={noop}/>}</>);
    await act(async()=>{});
    const refresh=await screen.findByRole("button",{name:t().manageReload});
    refresh.focus();
    await act(async()=>fireEvent.click(refresh));
    const pending=document.activeElement;
    const other=screen.getByText("Elsewhere");
    if(mode==="moved")other.focus();
    await act(async()=>finish());
    expect(load).toHaveBeenCalledTimes(2);
    expect(pending?.tagName).toBe("H2");
    expect(document.activeElement).toBe(mode==="moved"?other:pending);
  });
}
