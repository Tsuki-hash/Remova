// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { PendingUninstallReviews } from "../components/PendingUninstallReviews";
import { setLang, t } from "../i18n";
import { toast } from "../lib/toast";
import { api } from "../lib/api";
import { requestConfirmEx } from "../lib/confirm";

vi.mock("../lib/confirm", () => ({ requestConfirmEx: vi.fn() }));

vi.mock("../lib/api", () => ({ api: {
  pendingUninstallReviews: vi.fn(),
  checkPendingUninstallReview: vi.fn(),
  matchPendingInstall: vi.fn(), closeLeftoverLocator: vi.fn(async () => {}),
  beginAssociationScan: vi.fn(async () => 77), cancelAssociationScan: vi.fn(async () => true),
  associationScanProgress: vi.fn(async () => null),
  dismissPendingUninstallReview: vi.fn(),
  resetCorruptUninstallReviews: vi.fn(),
} }));

afterEach(() => { cleanup(); vi.resetAllMocks(); });

it("only offers recovery for a damaged store and requires confirmation", async () => {
  const L = t();
  vi.mocked(api.pendingUninstallReviews).mockRejectedValue("pending_review:corrupt");
  vi.mocked(requestConfirmEx)
    .mockResolvedValueOnce({ ok: false, checked: false })
    .mockResolvedValueOnce({ ok: true, checked: false });
  vi.mocked(api.resetCorruptUninstallReviews).mockImplementation(async () => {
    vi.mocked(api.pendingUninstallReviews).mockResolvedValue([]);
    return true;
  });
  render(<PendingUninstallReviews busy={false} onGoOrphans={vi.fn()} showEmpty />);
  fireEvent.click(await screen.findByRole("button", { name: L.pendingReviewReset }));
  await waitFor(() => expect(screen.getByRole<HTMLButtonElement>("button", { name: L.pendingReviewReset }).disabled).toBe(false));
  expect(api.resetCorruptUninstallReviews).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: L.pendingReviewReset }));
  expect(await screen.findByText(L.pendingNoUninstallReview)).toBeTruthy();
  expect(api.resetCorruptUninstallReviews).toHaveBeenCalledWith(true);
});

it("reuses the rule projection without re-reading every rule for every pending row",async()=>{
  const readName=vi.fn(()=>"Hidden");
  const rows=Array.from({length:12},(_,id)=>({id,name:"App"+id,version:"1"}));
  vi.mocked(api.pendingUninstallReviews).mockResolvedValue(rows);
  const names=Array.from({length:40},(_,i)=>"ignore"+i);
  Object.defineProperty(names,0,{get:readName});
  const rules={names,paths:[],publishers:[]};
  const draw=()=> <PendingUninstallReviews busy={false} rules={rules} onGoOrphans={vi.fn()} showEmpty/>;
  const view=render(draw());
  await screen.findByText("App1 · 1");
  expect(readName.mock.calls.length).toBeLessThan(10);
  readName.mockClear();
  view.rerender(draw());
  expect(readName).not.toHaveBeenCalled();
  view.rerender(<PendingUninstallReviews busy={false} rules={{...rules,names:[" App1 "]}} onGoOrphans={vi.fn()} showEmpty/>);
  expect(screen.queryByText("App1 · 1")).toBeNull();
  await screen.findByText("App2 · 1");
  expect(screen.queryByText("App1 · 1")).toBeNull();
});

it("rechecks a saved reminder and removes it only when the user dismisses it", async () => {
  const L = t();
  const orphans = vi.fn();
  const row = { review_ref: "a", id: 15, name: "Sample Editor", version: "1.0" };
  vi.mocked(api.pendingUninstallReviews).mockResolvedValue([row]);
  vi.mocked(api.checkPendingUninstallReview)
    .mockResolvedValueOnce("awaiting_restart")
    .mockResolvedValueOnce("unverified")
    .mockResolvedValueOnce("installed")
    .mockResolvedValueOnce("removed");
  vi.mocked(api.dismissPendingUninstallReview).mockImplementation(async () => {
    vi.mocked(api.pendingUninstallReviews).mockResolvedValue([]);
  });
  render(<PendingUninstallReviews busy={false} onGoOrphans={orphans} />);
  await screen.findByText("Sample Editor · 1.0");
  for (const label of [L.pendingReviewAwaitRestart, L.pendingReviewUnverified, L.pendingReviewInstalled, L.pendingReviewRemoved]) {
    fireEvent.click(screen.getByRole("button", { name: L.pendingReviewCheck }));
    await screen.findByText(label);
  }
  expect(api.checkPendingUninstallReview).toHaveBeenCalledTimes(4);
  fireEvent.click(screen.getByRole("button", { name: L.navOrphans }));
  expect(orphans).toHaveBeenCalledOnce();
  expect(api.dismissPendingUninstallReview).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: L.pendingReviewDismiss }));
  await waitFor(() => expect(screen.queryByText("Sample Editor · 1.0")).toBeNull());
  expect(api.dismissPendingUninstallReview).toHaveBeenCalledWith(row.id, row.review_ref);
});

it("drops previous identities immediately while rules change and restores them after undo",async()=>{
  const item={id:80,name:"Private Editor",version:"8"};
  const hidden={id:item.id,name:"",version:"",hidden:true};
  vi.mocked(api.pendingUninstallReviews).mockResolvedValueOnce([item]).mockResolvedValueOnce([hidden]).mockResolvedValueOnce([item]);
  const show=(names:string[])=> <PendingUninstallReviews onGoOrphans={vi.fn()} busy={false} rules={{names,publishers:[]}} />;
  const view=render(show([]));
  expect(await screen.findByText(/Private Editor/)).toBeTruthy();
  view.rerender(show([item.name]));
  expect(view.container.textContent).not.toContain(item.name);
  expect(await screen.findByText(t().backendAppIgnored)).toBeTruthy();
  expect(view.container.textContent).not.toContain(item.version);
  view.rerender(show([]));
  expect(await screen.findByText(/Private Editor/)).toBeTruthy();
});

it.each([false, true])("preserves a verified status after a failed dismissal and moves focus only when needed (compact=%s)", async compact => {
  const L = t();
  let rows = [{ id: 31, name: "One", version: "1" }, { id: 32, name: "Two", version: "1" }];
  vi.mocked(api.pendingUninstallReviews).mockImplementation(async () => rows);
  vi.mocked(api.checkPendingUninstallReview).mockResolvedValue("removed");
  vi.mocked(api.dismissPendingUninstallReview).mockRejectedValueOnce(new Error("write failed")).mockImplementation(async id => {
    rows = rows.filter(row => row.id !== id);
  });
  render(<><button>Outside</button><PendingUninstallReviews compact={compact} busy={false} onGoOrphans={vi.fn()} /></>);
  await screen.findByText("One · 1");
  if (compact) {
    const summary = document.querySelector("summary")!;
    expect(summary.tabIndex).toBe(0);
    fireEvent.click(summary);
  }
  fireEvent.click(screen.getAllByText(L.pendingReviewCheck)[0]!);
  await screen.findByText(L.pendingReviewRemoved);
  const first = screen.getAllByText(L.pendingReviewDismiss)[0]!;
  first.focus();
  fireEvent.click(first);
  await waitFor(() => expect(api.dismissPendingUninstallReview).toHaveBeenCalledOnce());
  await screen.findByRole("alert");
  expect(screen.getByText(L.pendingReviewRemoved)).toBeTruthy();
  expect(screen.getByText(L.navOrphans)).toBeTruthy();
  expect(document.activeElement).toBe(first);
  fireEvent.click(first);
  await waitFor(() => expect(screen.queryByText("One · 1")).toBeNull());
  expect(screen.queryByRole("alert")).toBeNull();
  expect(document.activeElement).toBe(screen.getByText(L.pendingReviewDismiss));
  fireEvent.click(screen.getByText(L.pendingReviewDismiss));
  screen.getByText("Outside").focus();
  await waitFor(() => expect(screen.queryByText("Two · 1")).toBeNull());
  expect(document.activeElement).toBe(screen.getByText("Outside"));
});

it("checks exact reminder versions and hands off only verified locations without dismissing", async () => {
  const row = { id: 7, name: "Preview", version: "1", review_ref: "original", has_location: true };
  vi.mocked(api.pendingUninstallReviews).mockResolvedValue([row]);
  vi.mocked(api.checkPendingUninstallReview).mockResolvedValue("removed");
  vi.mocked(api.matchPendingInstall).mockResolvedValue({ match: { candidate_id: "hint" } });
  const locate = vi.fn();
  const props = { busy: false, onGoOrphans: vi.fn(), onLocate: locate };
  const page = render(<PendingUninstallReviews {...props} />);
  fireEvent.click(await screen.findByText(t().pendingReviewCheck));
  fireEvent.click(await screen.findByText(t().pendingLocate));
  await waitFor(() => expect(locate).toHaveBeenCalledWith("hint", "original"));
  expect(api.checkPendingUninstallReview).toHaveBeenCalledWith(7, "original");
  expect(api.matchPendingInstall).toHaveBeenCalledWith(7, "original", 77);
  expect(api.dismissPendingUninstallReview).not.toHaveBeenCalled();
  vi.mocked(api.pendingUninstallReviews).mockResolvedValue([{ ...row, review_ref: "new", version: "2" }]);
  page.rerender(<PendingUninstallReviews {...props} busy />);
  page.rerender(<PendingUninstallReviews {...props} />);
  await screen.findByText("Preview · 2");
  expect(screen.queryByText(t().pendingLocate)).toBeNull();
  fireEvent.click(screen.getByText(t().pendingReviewDismiss));
  expect(api.dismissPendingUninstallReview).toHaveBeenCalledWith(7, "new");
});

it("keeps the verified reminder on a busy scan and reports an unsuccessful stop", async () => {
  const L = t();
  const row = { id: 7, name: "Example", version: "1", review_ref: "same", has_location: true };
  vi.mocked(api.pendingUninstallReviews).mockResolvedValue([row]);
  vi.mocked(api.checkPendingUninstallReview).mockResolvedValue("removed");
  let resolve!: () => void;
  vi.mocked(api.matchPendingInstall).mockRejectedValueOnce("scan:busy")
    .mockImplementationOnce(() => new Promise(done => { resolve = () => done("no_match"); }));
  const failed = vi.spyOn(toast, "error").mockImplementation(() => 0);
  try {
    const locate = vi.fn();
    render(<PendingUninstallReviews busy={false} onGoOrphans={vi.fn()} onLocate={locate} />);
    fireEvent.click(await screen.findByText(L.pendingReviewCheck));
    fireEvent.click(await screen.findByText(L.pendingLocate));
    await waitFor(() => expect(screen.queryByText(L.inventoryScanning)).toBeNull());
    expect.soft(screen.queryByText(L.taskBusy)).toBeTruthy();
    expect.soft(screen.queryByText(L.locatorStale)).toBeNull();
    fireEvent.click(screen.getByText(L.pendingLocate));
    await waitFor(() => expect(api.matchPendingInstall).toHaveBeenCalledTimes(2));
    vi.mocked(api.cancelAssociationScan).mockRejectedValueOnce("scan:busy").mockResolvedValueOnce(false);
    fireEvent.click(screen.getByText(L.cancel));
    await waitFor(() => expect(failed).toHaveBeenCalledOnce());
    fireEvent.click(screen.getByText(L.cancel));
    resolve();
    await screen.findByText(L.inventoryNoMatch);
    expect(locate).not.toHaveBeenCalled();
    expect(api.dismissPendingUninstallReview).not.toHaveBeenCalled();
  } finally { failed.mockRestore(); }
});

it("returns to a persistent control when the last reminder disappeared", async () => {
  vi.mocked(api.pendingUninstallReviews).mockResolvedValue([]);
  const returned = vi.fn();
  render(<><button>Outside</button><PendingUninstallReviews busy={false} compact
    onGoOrphans={vi.fn()} onReturned={returned} returnRef="removed"
    onEmptyFocus={() => screen.getByText("Outside").focus()} /></>);
  await waitFor(() => expect(returned).toHaveBeenCalledOnce());
  expect(document.activeElement).toBe(screen.getByText("Outside"));
});

it.each(["replaced", "removed", "unreadable"])("retires dismissal errors when a reminder is %s", async change => {
  const L = t();
  const original = { id: 7, name: "First", version: "1", review_ref: "ref-a" };
  const read = vi.mocked(api.pendingUninstallReviews).mockResolvedValue([original]);
  const dismiss = vi.mocked(api.dismissPendingUninstallReview).mockRejectedValue(new Error("write failed"));
  const view = (busy: boolean) => <PendingUninstallReviews busy={busy} onGoOrphans={vi.fn()} showEmpty />;
  const page = render(view(false));
  const refresh = () => { page.rerender(view(true)); page.rerender(view(false)); };
  fireEvent.click(await screen.findByText(L.pendingReviewDismiss));
  await screen.findByText(L.pendingReviewDismissFailed);
  expect(dismiss).toHaveBeenCalledExactlyOnceWith(7, "ref-a");
  await waitFor(() => expect(read.mock.calls.length).toBeGreaterThan(1));
  expect(screen.getByText(L.pendingReviewDismissFailed)).toBeTruthy();
  if (change === "unreadable") read.mockRejectedValueOnce(new Error("unavailable"));
  else read.mockResolvedValueOnce(change === "removed" ? [] : [{ ...original, name: "Second", review_ref: "ref-b" }]);
  refresh();
  await waitFor(() => expect(screen.queryByText("First · 1")).toBeNull());
  if (change === "replaced") expect(screen.getByText("Second · 1")).toBeTruthy();
  expect(screen.queryByText(L.pendingReviewDismissFailed)).toBeNull();
  refresh();
  await screen.findByText("First · 1");
  expect(screen.queryByText(L.pendingReviewDismissFailed)).toBeNull();
  expect(dismiss).toHaveBeenCalledOnce();
});

it.each(["zh","en"] as const)("distinguishes identical reminders and restores focus after references rotate in %s",async lang => {
  setLang(lang);
  try {
    const L = t();
    const rows = [7,8].map(id=>({id,name:"Same",version:"2",review_ref:"ref-"+id,has_location:true}));
    const hidden = {id:9,name:"Private",version:"hidden version",hidden:true,review_ref:"hidden"};
    const list = vi.mocked(api.pendingUninstallReviews).mockResolvedValue([...rows,hidden]);
    vi.mocked(api.checkPendingUninstallReview).mockResolvedValue("removed");
    const dismiss = vi.mocked(api.dismissPendingUninstallReview).mockImplementationOnce(async () => {
      list.mockResolvedValue([{...rows[1]!,review_ref:"rotated"},hidden]);
    });
    render(<PendingUninstallReviews busy={false} onGoOrphans={vi.fn()} onLocate={vi.fn()} />);
    await screen.findAllByText(L.pendingReviewCheck);
    const first = "Same · 2 · #7";
    const second = "Same · 2 · #8";
    expect.soft(screen.queryByText(first)).not.toBeNull();
    expect.soft(screen.queryByText(second)).not.toBeNull();
    fireEvent.click(screen.getAllByText(L.pendingReviewCheck)[0]!);
    const locate = await screen.findByText(L.pendingLocate);
    for (const button of [locate,screen.getAllByText(L.pendingReviewCheck)[0]!,screen.getAllByText(L.pendingReviewDismiss)[0]!]) {
      expect.soft(button.getAttribute("aria-label")).toContain(first);
    }
    const firstDismiss = screen.getAllByText(L.pendingReviewDismiss)[0]!;
    firstDismiss.focus();
    fireEvent.click(firstDismiss);
    await waitFor(() => expect(screen.getAllByText(L.pendingReviewDismiss)).toHaveLength(2));
    await waitFor(() => expect(screen.queryByText(L.pendingReviewRemoved)).toBeNull());
    expect(dismiss).toHaveBeenCalledExactlyOnceWith(7,"ref-7");
    expect(document.activeElement).toBe(screen.getAllByText(L.pendingReviewDismiss)[0]);
    expect(document.body.innerHTML).not.toContain("Private");
    expect(document.body.innerHTML).not.toContain("hidden version");
    expect(screen.queryByText(L.pendingLocate)).toBeNull();
  } finally { setLang("zh"); }
});

it.each([false,true])("keeps keyboard focus during a delayed reminder reload (move away=%s)", async moveAway => {
  const L = t();
  const rows = [1,2].map(id => ({id, name:"App " + id, version:"1", review_ref:"old-" + id}));
  const list = vi.mocked(api.pendingUninstallReviews).mockResolvedValue(rows);
  let finish!: () => void;
  vi.mocked(api.dismissPendingUninstallReview).mockImplementationOnce(async () => {
    list.mockImplementationOnce(() => new Promise(resolve => {
      finish = () => resolve([{ ...rows[1]!, review_ref:"next", version:"2" }]);
    }));
  });
  render(<><button>Outside</button><PendingUninstallReviews busy={false} onGoOrphans={vi.fn()} /></>);
  const first = (await screen.findAllByText(L.pendingReviewDismiss))[0]!;
  first.focus();
  fireEvent.click(first);
  await waitFor(() => expect(finish).toBeTypeOf("function"));
  expect.soft(document.activeElement).toBe(screen.getByText(L.pendingReviewDismiss));
  if (moveAway) screen.getByText("Outside").focus();
  finish();
  await screen.findByText("App 2 · 2");
  expect(document.activeElement).toBe(screen.getByText(moveAway ? "Outside" : L.pendingReviewDismiss));
});
