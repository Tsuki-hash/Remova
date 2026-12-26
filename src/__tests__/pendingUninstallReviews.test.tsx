// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { PendingUninstallReviews } from "../components/PendingUninstallReviews";
import { t } from "../i18n";
import { api } from "../lib/api";
import { requestConfirmEx } from "../lib/confirm";

vi.mock("../lib/confirm", () => ({ requestConfirmEx: vi.fn() }));

vi.mock("../lib/api", () => ({ api: {
  pendingUninstallReviews: vi.fn(),
  checkPendingUninstallReview: vi.fn(),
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
  const row = { id: 15, name: "Sample Editor", version: "1.0" };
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
  expect(api.dismissPendingUninstallReview).toHaveBeenCalledWith(row.id);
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
