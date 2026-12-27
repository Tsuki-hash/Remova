// @vitest-environment jsdom
// The backend runs SDK probes; without a consumer the result never reached the
// user and structural typing hid the missing field.
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { ToolchainPanel } from "../components/ToolchainPanel";
import { setLang, t } from "../i18n";

const auditToolchains = vi.fn();
const findProjectConsumers = vi.fn();
vi.mock("../lib/api", () => ({
  api: {
    appIconData: vi.fn(async () => null),
    auditToolchains: (...a: unknown[]) => auditToolchains(...a),
    findProjectConsumers: (...args: unknown[]) => findProjectConsumers(...args),
  },
}));
afterEach(cleanup);
beforeEach(() => {
  vi.clearAllMocks();
  setLang("zh");
});

it.each(["zh","en"] as const)("distinguishes unreadable SDK paths from missing SDKs in %s",async lang=>{
  setLang(lang);
  auditToolchains.mockResolvedValueOnce({vswhere_available:true,instances:[],sdks:[
    {tool:"dotnet",present:false,detail:"",incomplete:true},
    {tool:"java",present:false,detail:""}
  ],notes:[],completeness:{status:"partial",roots_scanned:1,failed_roots:["sdk:dotnet"]}});
  render(<ToolchainPanel onClose={vi.fn()}/>);
  await screen.findByText(t().toolchainSdks);
  expect(screen.getByText("java").nextElementSibling?.textContent).toBe(t().toolchainSdkAbsent);
  expect(screen.getByText("dotnet").nextElementSibling?.textContent).toBe(t().toolchainSdkUnknown);
});

it("stops outstanding tool reads when the panel closes", async () => {
  auditToolchains.mockImplementationOnce(() => new Promise(() => {}));
  const view = render(<ToolchainPanel onClose={vi.fn()} />);
  const signal = auditToolchains.mock.calls[0]?.[0];
  view.unmount();
  expect(signal?.aborted).toBe(true);
});

it.each(["vswhere_timeout","vswhere_failed","vswhere_exit:2","vswhere_parse:invalid","vswhere_missing"])("checks recovery of a failed toolchain probe %s",async code=>{
  auditToolchains.mockResolvedValueOnce({vswhere_available:false,instances:[],sdks:[],package_cache_kb:0,package_cache_capped:false,notes:[code],completeness:{status:"partial",roots_scanned:0,failed_roots:["vswhere"]}});
  render(<ToolchainPanel onClose={vi.fn()}/>);
  await screen.findByText(t().scanCompletenessPartial);
  if(code!=="vswhere_missing"){
    expect(screen.getByText(code==="vswhere_timeout"?t().toolchainTimedOut:t().toolchainReadFailed)).toBeTruthy();
  }
  expect(!!screen.queryByText(t().toolchainVswhereMissing)).toBe(code==="vswhere_missing");
});

it("shows SDK probe results returned by the backend", async () => {
  auditToolchains.mockResolvedValue({
    vswhere_available: true,
    instances: [],
    sdks: [
      { tool: "dotnet", present: true, detail: "8.0.100" },
      { tool: "java", present: false, detail: "" },
    ],
    package_cache_kb: 0,
    package_cache_capped: false,
    notes: [],
    completeness: { status: "complete", roots_scanned: 1, failed_roots: [] },
  });
  render(<ToolchainPanel onClose={vi.fn()} />);
  await screen.findByText(t().toolchainSdks);
  expect(screen.getByText("dotnet").nextElementSibling?.textContent).toBe("8.0.100");
  expect(screen.getByText("java").nextElementSibling?.textContent).toBe(t().toolchainSdkAbsent);
});

it("an older payload without sdks renders no SDK block", async () => {
  auditToolchains.mockResolvedValue({
    vswhere_available: true,
    instances: [],
    package_cache_kb: 0,
    package_cache_capped: false,
    notes: [],
    completeness: { status: "complete", roots_scanned: 1, failed_roots: [] },
  });
  render(<ToolchainPanel onClose={vi.fn()} />);
  await screen.findByText(t().toolchainNoInstances);
  expect(screen.queryByText(t().toolchainSdks)).toBeNull();
});

it.each(["zh", "en"] as const)("discards late search results when the project roots change in %s", async lang => {
  setLang(lang);
  const l = t();
  auditToolchains.mockResolvedValue({ instances: [], vswhere_available: true });
  let finish!: (value: unknown) => void;
  findProjectConsumers.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }))
    .mockRejectedValueOnce(new Error("unavailable")).mockResolvedValueOnce({ hits: [], omitted: 0 });
  render(<ToolchainPanel onClose={vi.fn()} />);
  await screen.findByText(l.toolchainNoInstances);
  screen.getByText(l.toolchainConsumers).closest("details")!.open = true;
  const input = screen.getByRole("textbox", { name: l.toolchainConsumersRoots });
  const search = () => fireEvent.click(screen.getByRole("button", { name: l.toolchainSearchConsumers }));
  fireEvent.change(input, { target: { value: "D:/A" } }); search();
  fireEvent.change(input, { target: { value: "D:/B" } });
  expect(findProjectConsumers.mock.calls[0]?.[1]?.aborted).toBe(true);
  await act(async () => finish({ hits: [{ path: "D:/A/demo.sln" }], omitted: 0 }));
  expect(screen.queryByText("D:/A/demo.sln")).toBeNull();
  search();
  await waitFor(() => expect(findProjectConsumers).toHaveBeenCalledWith(["D:/B"], expect.any(AbortSignal)));
  await screen.findByRole("button", { name: l.toolchainSearchConsumers });
  expect(screen.queryByText("D:/A/demo.sln")).toBeNull();
  search();
  expect(await screen.findByText(l.toolchainConsumerFound(0))).toBeTruthy();
});
