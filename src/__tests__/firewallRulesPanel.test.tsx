// @vitest-environment jsdom
// M3 (SOP §8-1): orphan firewall rules are listed unselected; deleting the
// selected values goes through confirmation and a server-side re-scan.
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { FirewallRulesPanel } from "../components/FirewallRulesPanel";
import { setLang, t } from "../i18n";
import type { FirewallRule } from "../types";

const rule: FirewallRule = {
  value_name: "Vendor-Share-In",
  revision: "first-observed-revision",
  rule_name: "Vendor File Share",
  app_path: "C:\\Program Files\\Vendor\\app.exe",
  direction: "In",
  action: "Allow",
  protocol: "6",
  reason: "firewall_app_missing",
};
const selection = ({ value_name, revision }: FirewallRule) => ({ value_name, revision });

const firewallOrphans = vi.fn();
const deleteFirewallRules = vi.fn();
const isElevated = vi.fn();
const elevateRestart = vi.fn();
const requestConfirmEx = vi.hoisted(() => vi.fn(async () => ({ ok: true, checked: false })));
vi.mock("../lib/api", () => ({
  api: {
    appIconData: vi.fn(async () => null),
    firewallOrphans: (...a: unknown[]) => firewallOrphans(...a),
    deleteFirewallRules: (...a: unknown[]) => deleteFirewallRules(...a),
    isElevated: () => isElevated(),
    elevateRestart: (...a: unknown[]) => elevateRestart(...a),
  },
}));
vi.mock("../lib/confirm", () => ({ requestConfirmEx }));
vi.mock("../lib/toast", () => ({
  toast: { success: vi.fn(), error: vi.fn(), info: vi.fn() },
}));
afterEach(cleanup);
beforeEach(() => {
  vi.clearAllMocks();
  requestConfirmEx.mockReset().mockResolvedValue({ok:true, checked:false});
  isElevated.mockReset().mockResolvedValue(true);
  setLang("zh");
});

it("marks capped results without errors as partial", async()=>{
  firewallOrphans.mockResolvedValueOnce({rules:[rule], omitted:5, completeness:{status:"complete",roots_scanned:1,failed_roots:[]}});
  const view=render(<FirewallRulesPanel onClose={vi.fn()} onError={vi.fn()}/>);
  expect(await screen.findByText(t().firewallOmitted(5))).toBeTruthy();
  expect(view.container.querySelector("[data-scan-state]")?.getAttribute("data-scan-state")).toBe("partial");
  expect(screen.queryByText(t().firewallEmpty)).toBeNull();
});

it.each(["failed","partial","cancelled"] as const)("avoids claiming empty inventory for %s", async status=>{
  firewallOrphans.mockResolvedValueOnce({rules:[], omitted:0, completeness:{status,roots_scanned:0,failed_roots:["unreadable"]}});
  render(<FirewallRulesPanel onClose={vi.fn()} onError={vi.fn()}/>);
  expect(await screen.findByText("unreadable")).toBeTruthy();
  expect(screen.queryByText(t().scanEmptyNone)).toBeNull();
  expect(screen.queryByText(t().firewallEmpty)).toBeNull();
});

it("shares an outstanding initial scan and reports its error only to a live panel",async()=>{
  let reject!:(reason:string)=>void;
  const pending=new Promise((_,fail)=>{reject=fail;});
  firewallOrphans.mockReturnValue(pending);
  const closed=vi.fn(),current=vi.fn();
  for(let i=0;i<3;i++)render(<FirewallRulesPanel onClose={vi.fn()} onError={closed}/>).unmount();
  render(<FirewallRulesPanel onClose={vi.fn()} onError={current}/>);
  await act(async()=>reject("stale"));
  expect(firewallOrphans).toHaveBeenCalledOnce();
  expect(closed).not.toHaveBeenCalled();
  expect(current).toHaveBeenCalledOnce();
  firewallOrphans.mockResolvedValue({rules:[rule],omitted:0});
  fireEvent.click(screen.getAllByRole("button",{name:t().manageReload})[0]!);
  expect(await screen.findByRole("checkbox")).toHaveProperty("checked",false);
  expect(firewallOrphans).toHaveBeenCalledTimes(2);
});

it("discards a stale rejection after an intervening write",async()=>{
  const {refreshPending}=await import("../lib/pendingSources");
  let fail!:(e:string)=>void;
  firewallOrphans.mockImplementationOnce(()=>new Promise((_,reject)=>{fail=reject;}))
    .mockResolvedValue({rules:[rule],omitted:0});
  const onError=vi.fn();
  render(<FirewallRulesPanel onClose={vi.fn()} onError={onError}/>);
  await act(async()=>{refreshPending();fail("stale");});
  expect(onError).not.toHaveBeenCalled();
  expect(await screen.findByRole("checkbox")).toBeTruthy();
  expect(firewallOrphans).toHaveBeenCalledTimes(2);
});

it("limits completeness feedback to a received firewall response",async()=>{
  let fail!:(reason:Error)=>void;
  firewallOrphans.mockImplementationOnce(()=>new Promise((_,reject)=>{fail=reject;}))
    .mockResolvedValue({rules:[rule],omitted:0});
  panel();
  expect(screen.queryByText(t().scanCompletenessUnknown)).toBeNull();
  await act(async()=>fail(new Error("fixture unavailable")));
  expect(screen.queryByText(t().scanCompletenessUnknown)).toBeNull();
  fireEvent.click(screen.getAllByRole("button",{name:t().manageReload})[0]!);
  expect(await screen.findByText(t().scanCompletenessUnknown)).toBeTruthy();
  expect(screen.queryByText("legacy_payload")).toBeNull();
});

it("drops the last selection when refreshing the orphan list fails", async()=>{
  const snapshot = {rules:[rule],omitted:0,completeness:{status:"complete",roots_scanned:1,failed_roots:[]}};
  firewallOrphans.mockResolvedValueOnce(snapshot).mockRejectedValueOnce("unavailable").mockResolvedValue(snapshot);
  panel();
  fireEvent.click(await screen.findByRole("checkbox"));
  const deletion=()=>screen.getByRole("button",{name:new RegExp(t().firewallDeleteSelected)});
  expect(deletion()).toHaveProperty("disabled",false);
  fireEvent.click(screen.getByRole("button",{name:t().manageReload}));
  await waitFor(()=>expect(screen.queryByRole("checkbox")).toBeNull());
  expect(deletion()).toHaveProperty("disabled",true);
  expect(deletion().textContent).toContain("(0)");
  fireEvent.click(deletion());
  expect(deleteFirewallRules).not.toHaveBeenCalled();
  fireEvent.click(screen.getAllByRole("button",{name:t().manageReload})[0]!);
  expect(await screen.findByRole("checkbox")).toHaveProperty("checked",false);
});

const panel = () => render(<FirewallRulesPanel onClose={vi.fn()} onError={vi.fn()} />);

it("lists an orphan rule with its missing program and keeps it unselected", async () => {
  firewallOrphans.mockResolvedValue({ rules: [rule], omitted: 0, completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
  panel();
  await screen.findByText(rule.rule_name);
  const L = t();
  expect(screen.getByText(rule.app_path, { exact: false })).toBeTruthy();
  expect(screen.getByText(L.firewallDirectionIn, { exact: false })).toBeTruthy();
  expect(screen.getByRole("checkbox")).toHaveProperty("checked", false);
  expect(screen.getByRole("button", {
    name: new RegExp(L.firewallDeleteSelected), description: L.firewallHint,
  })).toHaveProperty("disabled", true);
  expect(isElevated).not.toHaveBeenCalled();
});

it("deletes only selected rules after confirmation and rescans", async () => {
  firewallOrphans.mockResolvedValueOnce({ rules: [rule], omitted: 0, completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } }).mockResolvedValueOnce({
    rules: [],
    omitted: 0,
    completeness: { status: "complete", roots_scanned: 1, failed_roots: [] },
  });
  deleteFirewallRules.mockResolvedValue({
    removed: [rule.value_name],
    failed: [],
    backup_dir: "C:\\ProgramData\\Remova\\Backup\\sess",
  });
  panel();
  await screen.findByText(rule.rule_name);
  fireEvent.click(screen.getByRole("checkbox"));
  fireEvent.click(screen.getByRole("button", { name: new RegExp(t().firewallDeleteSelected) }));
  await waitFor(() => expect(deleteFirewallRules).toHaveBeenCalledWith([selection(rule)]));
  expect(requestConfirmEx).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    message: t().firewallDeleteConfirm(1), danger: true,
  }));
  expect(elevateRestart).not.toHaveBeenCalled();
  await waitFor(() => expect(firewallOrphans).toHaveBeenCalledTimes(2));
  await screen.findByText(t().firewallEmpty);
});

it.each(["zh", "en"] as const)("shows the exact rules even when names match in %s",async lang=>{
  setLang(lang);
  const second={...rule,value_name:"Second",direction:"Out",revision:"r2"};
  firewallOrphans.mockResolvedValueOnce({rules:[rule,second],omitted:0,completeness:{status:"complete",roots_scanned:1,failed_roots:[]}});
  requestConfirmEx.mockResolvedValueOnce({ok:false,checked:false});
  panel();
  for (const box of await screen.findAllByRole("checkbox")) fireEvent.click(box);
  fireEvent.click(screen.getByRole("button",{name:new RegExp(t().firewallDeleteSelected)}));
  await waitFor(()=>expect(requestConfirmEx).toHaveBeenCalledOnce());
  expect(requestConfirmEx).toHaveBeenCalledWith(expect.objectContaining({
    targets:expect.arrayContaining([expect.stringContaining(rule.value_name),expect.stringContaining(second.value_name)]),
  }));
  expect(deleteFirewallRules).not.toHaveBeenCalled();
});

it("selects all rules at once, clears on a second click, and deletes the batch", async () => {
  const second = { ...rule, value_name: "Vendor-Share-In-2", rule_name: "Vendor File Share 2", revision: "second-observed-revision" };
  firewallOrphans.mockResolvedValueOnce({ rules: [rule, second], omitted: 0, completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
  deleteFirewallRules.mockResolvedValue({ removed: [], failed: [], backup_dir: "sess" });
  panel();
  await screen.findByText(rule.rule_name);
  fireEvent.click(screen.getByRole("button", { name: t().orphanSelectAll }));
  expect(screen.getAllByRole("checkbox")).toHaveLength(2);
  for (const box of screen.getAllByRole("checkbox")) {
    expect(box).toHaveProperty("checked", true);
  }
  fireEvent.click(screen.getByRole("button", { name: new RegExp(t().firewallDeleteSelected) }));
  await waitFor(() =>
    expect(deleteFirewallRules).toHaveBeenCalledWith(
      expect.arrayContaining([selection(rule), selection(second)]),
    ),
  );
});

it("clears the selection when the select-all toggle is clicked again", async () => {
  const second = { ...rule, value_name: "Vendor-Share-In-2", rule_name: "Vendor File Share 2" };
  firewallOrphans.mockResolvedValue({ rules: [rule, second], omitted: 0, completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
  panel();
  await screen.findByText(rule.rule_name);
  fireEvent.click(screen.getByRole("button", { name: t().orphanSelectAll }));
  fireEvent.click(screen.getByRole("button", { name: t().orphanSelectAll }));
  for (const box of screen.getAllByRole("checkbox")) {
    expect(box).toHaveProperty("checked", false);
  }
});

it.each([false, true])("offers only a restart in standard mode (accepted: %s)", async ok => {
  firewallOrphans.mockResolvedValue({ rules: [rule], omitted: 0, completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
  isElevated.mockResolvedValue(false);
  requestConfirmEx.mockResolvedValueOnce({ ok, checked: false });
  panel();
  await screen.findByText(rule.rule_name);
  fireEvent.click(screen.getByRole("checkbox"));
  const remove = screen.getByRole("button", { name: new RegExp(t().firewallDeleteSelected) });
  fireEvent.click(remove);
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    message: t().firewallNeedAdmin,
    confirmLabel: t().elevateAskOk,
  })));
  await waitFor(() => expect(remove.getAttribute("aria-disabled")).toBeNull());
  expect(remove).toHaveProperty("disabled", false);
  expect(elevateRestart).toHaveBeenCalledTimes(ok ? 1 : 0);
  expect(deleteFirewallRules).not.toHaveBeenCalled();
  expect(screen.getByRole("checkbox")).toHaveProperty("checked", true);
  expect(firewallOrphans).toHaveBeenCalledOnce();
});

it("does not remove rules when an administrator declines the destructive confirmation", async () => {
  firewallOrphans.mockResolvedValue({ rules: [rule], omitted: 0, completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
  requestConfirmEx.mockResolvedValueOnce({ ok: false, checked: false });
  panel();
  await screen.findByText(rule.rule_name);
  fireEvent.click(screen.getByRole("checkbox"));
  const remove = screen.getByRole("button", { name: new RegExp(t().firewallDeleteSelected) });
  fireEvent.click(remove);
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    message: t().firewallDeleteConfirm(1), danger: true,
  })));
  await waitFor(() => expect(remove.getAttribute("aria-disabled")).toBeNull());
  expect(deleteFirewallRules).not.toHaveBeenCalled();
  expect(elevateRestart).not.toHaveBeenCalled();
});

it("lets the backend decide when the token check fails and still handles its admin refusal", async () => {
  const { toast } = await import("../lib/toast");
  firewallOrphans.mockResolvedValue({ rules: [rule], omitted: 0, completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
  isElevated.mockRejectedValueOnce(new Error("token unavailable"));
  deleteFirewallRules.mockRejectedValue(
    "administrator privileges are required to delete firewall rules",
  );
  panel();
  await screen.findByText(rule.rule_name);
  fireEvent.click(screen.getByRole("checkbox"));
  fireEvent.click(screen.getByRole("button", { name: new RegExp(t().firewallDeleteSelected) }));
  await waitFor(() => expect(deleteFirewallRules).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(requestConfirmEx).toHaveBeenCalledTimes(2));
  expect(requestConfirmEx).toHaveBeenLastCalledWith(
    expect.objectContaining({ message: t().firewallNeedAdmin }),
  );
  await waitFor(() => expect(elevateRestart).toHaveBeenCalledTimes(1));
  expect(toast.error).not.toHaveBeenCalled();
});

it.each(["permission","approval","error"] as const)("does not reuse firewall selections while a write settles during %s",async mode=>{
  const done={removed:[rule.value_name],failed:[],backup_dir:"backup"};
  let finish!:()=>void;
  deleteFirewallRules.mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve(done);})).mockResolvedValue(done);
  const snapshot={rules:[rule],omitted:0,completeness:{status:"complete",roots_scanned:1,failed_roots:[]}};
  firewallOrphans.mockResolvedValue(snapshot);
  const button=()=>screen.getByRole("button",{name:new RegExp(t().firewallDeleteSelected)});
  const first=render(<FirewallRulesPanel onClose={vi.fn()} onError={vi.fn()}/>);
  fireEvent.click(await screen.findByRole("checkbox"));
  fireEvent.click(button());
  await waitFor(()=>expect(deleteFirewallRules).toHaveBeenCalledOnce());
  first.unmount();
  let resume:(()=>void)|undefined;
  if(mode==="permission") isElevated.mockImplementationOnce(()=>new Promise(resolve=>{resume=()=>resolve(true);}));
  else requestConfirmEx.mockImplementationOnce(()=>new Promise(resolve=>{resume=()=>resolve({ok:true,checked:false});}));
  render(<FirewallRulesPanel onClose={vi.fn()} onError={vi.fn()}/>);
  const box=await screen.findByRole("checkbox");
  expect.soft(box).toHaveProperty("disabled",true);
  fireEvent.click(box);
  fireEvent.click(button());
  await act(async()=>{});
  expect.soft(isElevated).toHaveBeenCalledOnce();
  expect.soft(requestConfirmEx).toHaveBeenCalledOnce();
  if(mode==="error") firewallOrphans.mockRejectedValue(new Error("inventory unavailable"));
  else firewallOrphans.mockResolvedValue({...snapshot,rules:[]});
  await act(async()=>finish());
  await waitFor(()=>expect(screen.queryByRole("checkbox")).toBeNull());
  await act(async()=>resume?.());
  expect(deleteFirewallRules).toHaveBeenCalledExactlyOnceWith([selection(rule)]);
  expect(elevateRestart).not.toHaveBeenCalled();
});

it.each(["permission","approval"] as const)("retires an unsent firewall check on leaving during %s", async mode=>{
  const snapshot={rules:[rule],omitted:0,completeness:{status:"complete",roots_scanned:1,failed_roots:[]}};
  firewallOrphans.mockResolvedValue(snapshot);
  let allow!:()=>void;
  if(mode==="permission") isElevated.mockImplementationOnce(()=>new Promise(resolve=>{allow=()=>resolve(true);}));
  else requestConfirmEx.mockImplementationOnce(()=>new Promise(resolve=>{allow=()=>resolve({ok:true,checked:false});}));
  const first=panel();
  fireEvent.click(await screen.findByRole("checkbox"));
  fireEvent.click(screen.getByRole("button",{name:new RegExp(t().firewallDeleteSelected)}));
  await waitFor(()=>expect(allow).toBeTypeOf("function"));
  first.unmount();
  panel();
  expect(await screen.findByRole("checkbox")).toHaveProperty("disabled",false);
  await act(async()=>allow());
  expect(deleteFirewallRules).not.toHaveBeenCalled();
  expect(elevateRestart).not.toHaveBeenCalled();
  if(mode==="permission")expect(requestConfirmEx).not.toHaveBeenCalled();
  else expect(requestConfirmEx).toHaveBeenCalledWith(expect.objectContaining({signal:expect.objectContaining({aborted:true})}));
});

it("reports the result of an approved deletion even after leaving the panel", async () => {
  const { toast } = await import("../lib/toast");
  firewallOrphans.mockResolvedValue({ rules: [rule], omitted: 0, completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
  let finish!: (result: { removed: string[]; failed: string[]; backup_dir: string }) => void;
  deleteFirewallRules.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  const view = panel();
  await screen.findByText(rule.rule_name);
  fireEvent.click(screen.getByRole("checkbox"));
  fireEvent.click(screen.getByRole("button", { name: new RegExp(t().firewallDeleteSelected) }));
  await waitFor(() => expect(deleteFirewallRules).toHaveBeenCalledOnce());
  view.unmount();
  await act(async () => finish({ removed: [rule.value_name], failed: [], backup_dir: "sess" }));
  expect(toast.success).toHaveBeenCalledWith(t().firewallDeleteOk, { detail: "sess" });
  expect(firewallOrphans).toHaveBeenCalledOnce();
});


it.each(["stay","reopen","away","read-error","success","rejected"] as const)(
  "keeps the dispatched firewall outcome and its current language (%s)", async mode=>{
    const snapshot={rules:[rule],omitted:0,completeness:{status:"complete",roots_scanned:1,failed_roots:[]}};
    const backup="C:\\Backup\\test-session";
    const raw=rule.value_name+": already absent";
    const done={removed:mode==="success"?[rule.value_name]:[],failed:mode==="success"?[]:[raw],backup_dir:backup};
    let finish!:()=>void;
    deleteFirewallRules.mockImplementationOnce(()=>new Promise((resolve,reject)=>{
      finish=()=>mode==="rejected"?reject(new Error("fixture refusal")):resolve(done);
    }));
    firewallOrphans.mockResolvedValue(snapshot);
    const open=()=> <FirewallRulesPanel onClose={vi.fn()} onError={vi.fn()}/>;
    let view=render(open());
    fireEvent.click(await screen.findByRole("checkbox"));
    fireEvent.click(screen.getByRole("button",{name:new RegExp(t().firewallDeleteSelected)}));
    await waitFor(()=>expect(deleteFirewallRules).toHaveBeenCalledOnce());
    if(mode!=="stay"){
      view.unmount();
      if(mode!=="away"){
        view=render(open());
        expect(await screen.findByRole("checkbox")).toHaveProperty("disabled",true);
        expect.soft(view.container.textContent).toContain(t().firewallDeleting(1));
      }
    }
    if(mode==="read-error") firewallOrphans.mockRejectedValueOnce("fixture scan failed");
    else firewallOrphans.mockResolvedValue({...snapshot,rules:[]});
    await act(async()=>finish());
    if(mode==="away") view=render(open());
    if(mode==="read-error") expect(await screen.findByText(/fixture scan failed/)).toBeTruthy();
    const check=()=>{
      if(mode==="rejected"){
        expect.soft(view.container.textContent).toContain("fixture refusal");
        return;
      }
      expect.soft(view.container.textContent).toContain(backup);
      expect.soft(view.container.textContent).toContain(mode==="success"?t().firewallDeleteOk:t().firewallDeletePartial(1));
      if(mode!=="success"){
        expect.soft(view.container.textContent).toContain(rule.value_name);
        expect.soft(view.container.textContent).toContain("already absent");
        expect.soft(view.container.textContent).toContain(t().firewallAlreadyAbsent);
        expect.soft(view.container.textContent).not.toContain(t().backendDetailUnavailable);
      }
    };
    expect(view.container.textContent).not.toContain(t().firewallDeleting(1));
    const old=t().firewallDeletePartial(1);
    check();
    setLang("en");
    view.rerender(open());
    check();
    expect(view.container.textContent).not.toContain(old);
    expect(deleteFirewallRules).toHaveBeenCalledExactlyOnceWith([selection(rule)]);
  },
);

it("retains ambiguous native rule names instead of attaching the reason to another selection",async()=>{
  const longer={...rule,value_name:rule.value_name+": subrule",rule_name:"Other entry"};
  const raw=longer.value_name+": already absent";
  const snap={rules:[rule,longer],omitted:0,completeness:{status:"complete",roots_scanned:1,failed_roots:[]}};
  firewallOrphans.mockResolvedValueOnce(snap).mockResolvedValue({...snap,rules:[]});
  deleteFirewallRules.mockResolvedValueOnce({removed:[],failed:[rule.value_name+": already absent",raw],backup_dir:"group backup"});
  panel();
  for(const box of await screen.findAllByRole("checkbox")) fireEvent.click(box);
  fireEvent.click(screen.getByRole("button",{name:new RegExp(t().firewallDeleteSelected)}));
  expect(await screen.findByText(t().firewallDeletePartial(2))).toBeTruthy();
  expect(screen.getByText(t().firewallAlreadyAbsent)).toBeTruthy();
  expect(screen.getByText(raw)).toBeTruthy();
  expect(deleteFirewallRules).toHaveBeenCalledExactlyOnceWith([selection(rule),selection(longer)]);
  fireEvent.click(screen.getByRole("button",{name:t().actionDismiss}));
  expect(screen.queryByText(raw)).toBeNull();
});


it.each(["decline","away","failed"] as const)("does not promise a restart after a firewall refusal (%s)", async mode=>{
  firewallOrphans.mockResolvedValue({rules:[rule], omitted:0});
  isElevated.mockRejectedValueOnce(new Error("token unavailable"));
  const refused=new Error("administrator privileges are required to delete firewall rules");
  let finish!:()=>void;
  deleteFirewallRules.mockImplementationOnce(()=>new Promise((_,reject)=>{finish=()=>reject(refused);}));
  requestConfirmEx.mockResolvedValueOnce({ok:true,checked:false});
  if(mode!=="away")requestConfirmEx.mockResolvedValueOnce({ok:mode==="failed",checked:false});
  if(mode==="failed")elevateRestart.mockRejectedValueOnce(new Error("cancelled"));
  const open=()=> <FirewallRulesPanel onClose={vi.fn()} onError={vi.fn()}/>;
  let view=render(open());
  fireEvent.click(await screen.findByRole("checkbox"));
  fireEvent.click(screen.getByRole("button",{name:new RegExp(t().firewallDeleteSelected)}));
  await waitFor(()=>expect(deleteFirewallRules).toHaveBeenCalledOnce());
  if(mode==="away"){view.unmount();view=render(open());await screen.findByRole("checkbox");}
  await act(async()=>finish());
  expect(elevateRestart).toHaveBeenCalledTimes(Number(mode==="failed"));
  expect(requestConfirmEx).toHaveBeenCalledTimes(mode==="away"?1:2);
  for(const lang of ["zh","en"] as const){
    setLang(lang);
    view.rerender(open());
    const alert=screen.getByRole("alert").textContent;
    expect.soft(alert).toMatch(lang==="zh"?/管理员权限/:/administrator/i);
    expect.soft(alert).not.toMatch(/将以管理员身份重启|will restart elevated/i);
  }
  expect(deleteFirewallRules).toHaveBeenCalledOnce();
});


it("does not request elevation from a changed firewall rule's value name",async()=>{
  const changed={...rule,value_name:"Vendor Administrator Privileges Helper"};
  firewallOrphans.mockResolvedValue({rules:[changed],omitted:0,completeness:{status:"complete",roots_scanned:1,failed_roots:[]}});
  deleteFirewallRules.mockRejectedValueOnce(new Error("firewall rule is no longer an orphan or has changed: "+changed.value_name));
  panel();
  fireEvent.click(await screen.findByRole("checkbox"));
  fireEvent.click(screen.getByRole("button",{name:new RegExp(t().firewallDeleteSelected)}));
  const result=await screen.findByRole("alert");
  expect.soft(result.textContent).toContain(t().firewallRuleStale);
  expect.soft(requestConfirmEx).toHaveBeenCalledOnce();
  expect.soft(elevateRestart).not.toHaveBeenCalled();
  expect(deleteFirewallRules).toHaveBeenCalledExactlyOnceWith([selection(changed)]);
});

it("keeps the failed rules on screen after the list refreshes", async () => {
  firewallOrphans.mockResolvedValue({ rules: [rule], omitted: 0, completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
  deleteFirewallRules.mockResolvedValue({
    removed: [],
    failed: [rule.value_name],
    backup_dir: "C:\\ProgramData\\Remova\\Backup\\sess",
  });
  panel();
  await screen.findByText(rule.rule_name);
  fireEvent.click(screen.getByRole("checkbox"));
  fireEvent.click(screen.getByRole("button", { name: new RegExp(t().firewallDeleteSelected) }));
  await waitFor(() => expect(deleteFirewallRules).toHaveBeenCalled());
  // The rescan removed the row, but the failure record must survive it: the
  // toast is only a notification, not the result.
  await waitFor(() => expect(firewallOrphans).toHaveBeenCalledTimes(2));
  expect(screen.getByText(rule.value_name)).toBeTruthy();
  expect(screen.getByText("C:\\ProgramData\\Remova\\Backup\\sess")).toBeTruthy();
});

it("shows a retryable error instead of loading forever when the scan fails", async () => {
  firewallOrphans.mockRejectedValueOnce("backend exploded");
  panel();
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toContain("backend exploded");
  expect(screen.queryByText(t().loadingGeneric)).toBeNull();
  // Retrying succeeds and replaces the error with the real list.
  firewallOrphans.mockResolvedValueOnce({ rules: [rule], omitted: 0, completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
  const retry = screen.getAllByRole("button", { name: t().manageReload })[0];
  expect(retry).toBeTruthy();
  fireEvent.click(retry!);
  await screen.findByText(rule.rule_name);
  expect(screen.queryByRole("alert")).toBeNull();
});

it("updates the rule confirmation language after preflight", async () => {
  firewallOrphans.mockResolvedValue({rules:[rule], omitted:0});
  isElevated.mockImplementationOnce(async () => { setLang("en"); return true; });
  requestConfirmEx.mockResolvedValueOnce({ok:false, checked:false});
  panel();
  await screen.findByText(rule.rule_name);
  fireEvent.click(screen.getByRole("checkbox"));
  fireEvent.click(screen.getByRole("button",{name:new RegExp(t().firewallDeleteSelected)}));
  await waitFor(()=>expect(requestConfirmEx).toHaveBeenCalledOnce());
  expect(deleteFirewallRules).not.toHaveBeenCalled();
  expect(requestConfirmEx).toHaveBeenCalledWith(expect.objectContaining({
    title:t().firewallDeleteSelected, message:t().firewallDeleteConfirm(1),
    targets:[expect.stringContaining(t().firewallDirectionIn)],
  }));
});

it("retranslates a retained firewall read without restoring a dismissed banner",async()=>{
  const {useAppCoreState}=await import("../hooks/useAppCoreState");
  firewallOrphans.mockRejectedValueOnce("inventory:rules");
  function Page(){
    const core=useAppCoreState();
    return <>
      <button data-testid="banner" onClick={()=>core.setError(null)}>{core.error}</button>
      <FirewallRulesPanel onClose={vi.fn()} onError={core.setError}/>
    </>;
  }
  const view=render(<Page/>);
  const alert=await screen.findByRole("alert");
  const banner=screen.getByTestId("banner");
  expect(banner.textContent).toBe(t().inventoryRules);
  setLang("en");
  view.rerender(<Page/>);
  expect.soft(alert.textContent).toContain(t().inventoryRules);
  expect.soft(banner.textContent).toBe(t().inventoryRules);
  fireEvent.click(banner);
  setLang("zh");
  view.rerender(<Page/>);
  expect(banner.textContent).toBe("");
  expect(alert.textContent).toContain(t().inventoryRules);
  expect(firewallOrphans).toHaveBeenCalledOnce();
  expect(deleteFirewallRules).not.toHaveBeenCalled();
});
