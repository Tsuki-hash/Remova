// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { AiSettingsPanel } from "../components/AiSettingsPanel";
import { WhitelistPanel } from "../components/WhitelistPanel";
import { api } from "../lib/api";
import { t } from "../i18n";
import type { AiConfigView } from "../types";

vi.mock("../lib/api", () => ({ api: { getAiConfig: vi.fn(), saveAiConfig: vi.fn(),
  loadIgnore: vi.fn(), unignorePublisher: vi.fn(), unignoreAppName: vi.fn(), unignorePath: vi.fn() } }));
vi.mock("../lib/toast", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));
const config: AiConfigView = { enabled: false, provider: "ollama", base_url: "http://localhost/v1",
  model: "saved-model", allow_cloud_paths: false, has_api_key: false };
it("explicitly clears a saved key and discards unsaved keys on provider switch", async () => {
  const cloud = { ...config, provider: "openai", base_url: "https://api.example.test/v1", has_api_key: true };
  vi.mocked(api.getAiConfig).mockResolvedValue(cloud);
  vi.mocked(api.saveAiConfig).mockResolvedValue({ ...cloud, has_api_key: false });
  render(<AiSettingsPanel onClose={() => {}} />);
  const clear = await screen.findByRole("checkbox", { name: t().aiApiKeyClear });
  fireEvent.click(clear);
  fireEvent.click(screen.getByRole("button", { name: t().aiSave }));
  await waitFor(() => expect(api.saveAiConfig).toHaveBeenCalledWith(expect.objectContaining({ apiKey: "" })));
  await waitFor(() => expect(screen.getByRole<HTMLButtonElement>("button", { name: t().aiSave }).disabled).toBe(false));
  const input = screen.getByLabelText<HTMLInputElement>(t().aiApiKey, { exact: true });
  fireEvent.change(input, { target: { value: "fixture-unsaved-cloud-key" } });
  fireEvent.click(screen.getByRole("button", { name: t().aiProviderOllama }));
  expect(input.value).toBe("");
  fireEvent.click(screen.getByRole("button", { name: t().aiSave }));
  await waitFor(() => expect(api.saveAiConfig).toHaveBeenLastCalledWith(expect.objectContaining({ provider: "ollama", apiKey: null })));
});

beforeEach(() => vi.resetAllMocks());
afterEach(cleanup);

it("publishes the complete ignore lists after a successful removal", async () => {
  vi.mocked(api.loadIgnore).mockResolvedValue({ publishers: ["Vendor"], names: ["Hidden"] });
  vi.mocked(api.unignorePublisher).mockResolvedValue({ publishers: [], names: ["Hidden"] });
  const onListsChange = vi.fn();
  render(<WhitelistPanel onClose={() => {}} onError={vi.fn()} onListsChange={onListsChange} />);
  await screen.findByText("Vendor");
  fireEvent.click(screen.getAllByRole("button", { name: t().whitelistRemove })[0]!);
  await waitFor(() => expect(onListsChange).toHaveBeenCalledWith({ publishers: [], names: ["Hidden"] }));
});

it("blocks edits and saves until the real configuration arrives", async () => {
  let resolve!: (value: AiConfigView) => void;
  vi.mocked(api.getAiConfig).mockReturnValue(new Promise(r => { resolve = r; }));
  const view = render(<AiSettingsPanel onClose={() => {}} />);
  expect(view.container.querySelector("fieldset")?.disabled).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: t().aiSave }));
  expect(api.saveAiConfig).not.toHaveBeenCalled();
  await act(async () => resolve(config));
  expect(view.container.querySelector("fieldset")?.disabled).toBe(false);
  expect(screen.getByLabelText<HTMLInputElement>(t().aiModel).value).toBe("saved-model");
});

it("shows read failures, retries, and publishes enabled state only after successful save", async () => {
  vi.mocked(api.getAiConfig).mockRejectedValueOnce(new Error("read-denied")).mockResolvedValue(config);
  const onEnabledChange = vi.fn();
  render(<AiSettingsPanel onClose={() => {}} onEnabledChange={onEnabledChange} />);
  expect(await screen.findByRole("alert")).toBeTruthy();
  expect(screen.getByRole<HTMLButtonElement>("button", { name: t().aiSave }).disabled).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: t().aiConfigRetry }));
  await waitFor(() => expect(screen.getByRole<HTMLButtonElement>("button", { name: t().aiSave }).disabled).toBe(false));
  fireEvent.click(screen.getByLabelText(t().aiEnable));
  vi.mocked(api.saveAiConfig).mockRejectedValueOnce(new Error("save-denied"));
  fireEvent.click(screen.getByRole("button", { name: t().aiSave }));
  await waitFor(() => expect(api.saveAiConfig).toHaveBeenCalledTimes(1));
  expect(onEnabledChange).not.toHaveBeenCalled();
  await waitFor(() => expect(screen.getByRole<HTMLButtonElement>("button", { name: t().aiSave }).disabled).toBe(false));
  vi.mocked(api.saveAiConfig).mockResolvedValue({ ...config, enabled: true });
  fireEvent.click(screen.getByRole("button", { name: t().aiSave }));
  await waitFor(() => expect(onEnabledChange).toHaveBeenCalledWith(true, { ...config, enabled:true }));
});

it("distinguishes ignored paths before removing exactly the selected rule", async () => {
  const keep = "C:\\Sample\\App Data";
  const remove = "C:\\Sample\\App  Data";
  vi.mocked(api.loadIgnore).mockResolvedValue({ publishers: [], names: [], paths: [keep, remove] });
  vi.mocked(api.unignorePath).mockResolvedValue({ publishers: [], names: [], paths: [keep] });
  render(<WhitelistPanel onClose={() => {}} onError={vi.fn()} />);
  const target = await screen.findByTitle(remove, { normalizer: value => value });
  expect(target.textContent).toBe(remove);
  expect(getComputedStyle(target).whiteSpace).toBe("pre-wrap");
  fireEvent.click(target.parentElement!.querySelector("button")!);
  await waitFor(() => expect(target.isConnected).toBe(false));
  expect(api.unignorePath).toHaveBeenCalledTimes(1);
  expect(api.unignorePath).toHaveBeenCalledWith(remove);
  expect(screen.getByText(keep)).toBeTruthy();
});

it("shows and removes an existing path-only ignore rule", async () => {
  const path = "C:\\ProgramData\\Shared";
  vi.mocked(api.loadIgnore).mockResolvedValue({ publishers: [], names: [], paths: [path] });
  vi.mocked(api.unignorePath).mockResolvedValue({ publishers: [], names: [], paths: [] });
  render(<WhitelistPanel onClose={() => {}} onError={vi.fn()} />);
  await screen.findByText(path);
  fireEvent.click(screen.getByRole("button", { name: t().whitelistRemove }));
  expect(api.unignorePath).toHaveBeenCalledWith(path);
  await screen.findByText(t().whitelistEmpty);
});

it("binds saved and newly entered credentials to the draft provider and origin", async () => {
  const L = t();
  const saved = { ...config, provider: "openai", base_url: "https://api.openai.com/v1", has_api_key: true };
  vi.mocked(api.getAiConfig).mockResolvedValue(saved);
  render(<AiSettingsPanel onClose={() => {}} />);
  await screen.findByText(L.aiApiKeySet);
  const url = screen.getByLabelText(L.aiBaseUrl);
  const key = screen.getByLabelText<HTMLInputElement>(L.aiApiKey);
  fireEvent.change(url, {target: { value: "https://api.openai.com:443/v2" }});
  expect(screen.getByText(L.aiApiKeySet)).toBeTruthy();
  fireEvent.change(key, {target: { value: "example-only" }});
  fireEvent.change(url, {target: { value: "https://elsewhere.example/v1" }});
  expect(key.value).toBe("");
  expect(screen.queryByLabelText(L.aiApiKeyClear)).toBeNull();
  expect(screen.getByText(L.aiApiKeyMissing)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", {name: L.aiProviderOpenAI}));
  expect(screen.getByText(L.aiApiKeySet)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", {name: L.aiProviderAnthropic}));
  expect(screen.queryByText(L.aiApiKeySet)).toBeNull();
  fireEvent.change(url, {target: { value: "https://api.openai.com/v1" }});
  expect(screen.queryByLabelText(L.aiApiKeyClear)).toBeNull();
});

it.each(["ai","ignore"])("retranslates a retained %s read without refetching or saving",async mode=>{
  const {setLang}=await import("../i18n");
  const ai=mode==="ai";
  const load=ai?vi.mocked(api.getAiConfig):vi.mocked(api.loadIgnore);
  load.mockRejectedValueOnce(new Error(ai?"ai:config_read_failed":"inventory:rules"));
  const message=()=>ai?t().aiErrConfigStorage:t().inventoryRules;
  const page=()=>ai?<AiSettingsPanel onClose={vi.fn()}/>:<WhitelistPanel onClose={vi.fn()} onError={vi.fn()}/>;
  setLang("zh");
  const view=render(page());
  try{
    await waitFor(()=>expect(view.container.textContent).toContain(message()));
    const previous=message();
    setLang("en");
    view.rerender(page());
    expect.soft(view.container.textContent).toContain(message());
    expect.soft(view.container.textContent).not.toContain(previous);
    expect(load).toHaveBeenCalledOnce();
    expect(api.saveAiConfig).not.toHaveBeenCalled();
  }finally{setLang("zh");}
});
