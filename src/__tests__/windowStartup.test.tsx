// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { WindowStartupPanel } from "../components/WindowStartupPanel";
import { api } from "../lib/api";
import { getConfirm, settleConfirm } from "../lib/confirm";
import { t } from "../i18n";
import type { WindowStartup, WindowTarget } from "../types";

vi.mock("../lib/api",()=>({api:{
  beginAssociationScan:vi.fn(async()=>1), cancelAssociationScan:vi.fn(async()=>true),
  associationScanProgress:vi.fn(async()=>null), windowStartupEntries:vi.fn(), setWindowStartupEnabled:vi.fn(),
}}));
const target:WindowTarget={
  candidate_id:"a",image_path:"C:\\Editor\\editor.exe",app_key:"editor",state:"matched",unresolved:false,hidden_conflict:false,
  coverage:{status:"complete",roots_scanned:4,failed_roots:[]}, installs:[],
};
const run=(enabled:boolean,id="one"):WindowStartup=>({
  entries:[{label:"First",enabled,id,reason:null},{label:"Second",enabled:true,id:"other",reason:null}],
  invalid:0,legacy:0,missing:0,denied:0,limited:false,
});
const lost=vi.fn();
const manage=vi.fn();
const open=()=>render(<WindowStartupPanel sessionId="session" target={target} onBack={vi.fn()} onManage={manage} onLost={lost} onBusy={vi.fn()} />);
const settle=(ok:boolean)=>act(async()=>settleConfirm(ok));
const action=(enabled:boolean)=>screen.findByRole("button",{name:(enabled?t().wsDisabled:t().manageEnable)+" · First"});
beforeEach(()=>{
  vi.clearAllMocks();
  vi.mocked(api.windowStartupEntries).mockResolvedValue(run(true));
  vi.mocked(api.setWindowStartupEnabled).mockResolvedValue("verified");
});
afterEach(()=>{cleanup();settleConfirm(false);});
it("cancels, then disables and restores only the chosen entry with independent confirmations", async()=>{
  vi.mocked(api.windowStartupEntries).mockResolvedValueOnce(run(true)).mockResolvedValueOnce(run(false,"fresh"));
  open();
  fireEvent.click(await action(true));
  expect(getConfirm()?.message).toContain(target.image_path);
  await settle(false);
  expect(api.setWindowStartupEnabled).not.toHaveBeenCalled();
  const disable=await action(true);
  fireEvent.click(disable);fireEvent.click(disable);
  await settle(true);
  await screen.findByText(t().wsDisableDone,{exact:false});
  expect(api.setWindowStartupEnabled).toHaveBeenCalledTimes(1);
  expect(api.setWindowStartupEnabled).toHaveBeenCalledWith("session","a","one",false);
  fireEvent.click(await action(false));
  expect(api.setWindowStartupEnabled).toHaveBeenCalledTimes(1);
  await settle(true);
  await screen.findByText(t().wsEnableDone,{exact:false});
  expect(api.setWindowStartupEnabled).toHaveBeenCalledWith("session","a","fresh",true);
  expect(api.setWindowStartupEnabled).toHaveBeenCalledTimes(2);
});
it.each(["unconfirmed","changed","denied","missing","unchanged","invalid"] as const)("requires read-only refresh after %s",async outcome=>{
  vi.mocked(api.setWindowStartupEnabled).mockResolvedValueOnce(outcome);
  open();fireEvent.click(await action(true));await settle(true);
  expect(screen.queryAllByText(t().wsPrevious,{exact:false})).toHaveLength(2);
  expect(screen.queryByText(t().wsDisabled)).toBeNull();
  fireEvent.click(screen.getByText(t().refreshEvidence));
  await action(true);
  expect(api.setWindowStartupEnabled).toHaveBeenCalledTimes(1);
});
it("distinguishes missing reads, legacy and unknown entries",async()=>{
  vi.mocked(api.windowStartupEntries).mockResolvedValueOnce({...run(true),legacy:1,denied:1,invalid:1,limited:true,missing:2,
    entries:[{label:"Unable",id:null,enabled:null,reason:"denied"}]});
  open();
  await screen.findByText(t().wsPartial,{exact:false});
  expect(screen.queryByText(t().wsDisabled)).toBeNull();
  fireEvent.click(screen.getByText(t().wsManaged));
  expect(manage).toHaveBeenCalledOnce();
});
it("retires the target if the current registration changed on open",async()=>{
  vi.mocked(api.windowStartupEntries).mockRejectedValueOnce("window:changed");
  open(); await waitFor(()=>expect(lost).toHaveBeenCalledWith("window:changed"));
  expect(api.setWindowStartupEnabled).not.toHaveBeenCalled();
});
