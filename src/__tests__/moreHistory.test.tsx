// @vitest-environment jsdom
import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { renderHook, act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useMoreHistory } from "../hooks/useMoreHistory";
import { HistoryPanel } from "../components/HistoryPanel";
import { TaskHome } from "../components/TaskHome";
import { notifyHistoryChanged } from "../lib/historyRevision";
import { historyRecordDetail, historyWhen } from "../lib/historyRecord";
import { setLang, t } from "../i18n";

vi.mock("../lib/api", () => ({
  api: {
    history: vi.fn(),
    deleteHistory: vi.fn(),
    clearHistory: vi.fn(),
    exportHistoryCsv: vi.fn(),
  },
}));
vi.mock("../lib/confirm", () => ({
  requestConfirm: vi.fn(),
}));
vi.mock("../lib/toast", () => ({
  toast: { success: vi.fn(), error: vi.fn(), info: vi.fn() },
}));

const { api } = await import("../lib/api");
const { requestConfirm } = await import("../lib/confirm");
const { toast } = await import("../lib/toast");
afterEach(() => { cleanup(); setLang("zh"); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

const demoEntry = { id: "first", app_name: "First completed cleanup", deleted: 1, failed: 0, skipped: 0,
  aborted: false, dry_run: false, backup_dir: "", created_at: "1700000000" };

it.each([0,1,2,"clear"] as const)("reports a completed history write after a view switch (%s)", async removed=>{
  vi.clearAllMocks();
  const rows = [demoEntry, {...demoEntry,id:"other",app_name:"Other"}];
  vi.mocked(api.history).mockResolvedValue(rows);
  vi.mocked(requestConfirm).mockResolvedValue(true);
  let finish!: () => void;
  if (removed==="clear") vi.mocked(api.clearHistory).mockImplementationOnce(()=>new Promise<void>(resolve=>{finish=resolve;}));
  else vi.mocked(api.deleteHistory).mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve(removed);}));
  const {result}=renderHook(()=>useMoreHistory(vi.fn()));
  await act(async()=>{await result.current.loadHistory();});
  let work!:Promise<void>;
  await act(async()=>{
    work=removed==="clear" ? result.current.clearHistory() : result.current.deleteHistory(rows.map(row=>row.id));
    await Promise.resolve();
  });
  expect(removed==="clear"?api.clearHistory:api.deleteHistory).toHaveBeenCalledOnce();
  act(()=>result.current.closeHistory());
  setLang("en");
  await act(async()=>{finish();await work;});
  expect(result.current.openHistory).toBe(false);
  expect(api.history).toHaveBeenCalledOnce();
  const L=t();
  if(removed===0||removed===1)expect(toast.info).toHaveBeenCalledExactlyOnceWith(removed===0?L.historyDeleteNoMatch:L.historyPartialRemoval(1,2));
  else expect(toast.success).toHaveBeenCalledExactlyOnceWith(removed==="clear"?L.historyCleared:L.historyDeleted);
});

it.each(["delete", "clear", "failed-clear", "late-read"] as const)("refreshes the mounted home across a history write (%s)", async action => {
  const noop = () => {};
  const { result, unmount } = renderHook(() => useMoreHistory(noop));
  let entries = [demoEntry];
  vi.mocked(requestConfirm).mockResolvedValue(true);
  vi.mocked(api.history).mockImplementation(async () => ({ entries, corrupt_rows: 0 }));
  let finish!: () => void;
  vi.mocked(api.deleteHistory).mockImplementationOnce(() => new Promise(resolve => {
    finish = () => { entries = []; resolve(1); };
  }));
  vi.mocked(api.clearHistory).mockImplementationOnce(() => new Promise<void>((resolve, reject) => {
    finish = () => {
      if (action === "failed-clear") reject(new Error("write failed"));
      else { entries = []; resolve(); }
    };
  }));
  const deleteRow = action === "delete" || action === "late-read";
  let write!: Promise<void>;
  await act(async () => {
    write = deleteRow ? result.current.deleteHistory(demoEntry.id) : result.current.clearHistory();
  });
  unmount();
  let lateRead!: (result: Awaited<ReturnType<typeof api.history>>) => void;
  if (action === "late-read") {
    vi.mocked(api.history).mockImplementationOnce(() => new Promise(resolve => { lateRead = resolve; }));
  }
  render(<TaskHome onSoftware={noop} onSpace={noop} onRadar={noop} onOrphans={noop} onHistory={noop} onPending={noop} />);
  if (action === "late-read") await waitFor(() => expect(lateRead).toBeTypeOf("function"));
  else await screen.findByText(demoEntry.app_name);
  await act(async () => { finish(); await write; });
  if (action === "failed-clear") {
    expect(screen.getByText(demoEntry.app_name)).toBeTruthy();
  } else {
    await screen.findByText(t().homeNoCleanup);
    if (action === "late-read") await act(async () => lateRead({ entries: [demoEntry], corrupt_rows: 0 }));
    expect(screen.queryByText(demoEntry.app_name)).toBeNull();
  }
  vi.mocked(api.deleteHistory).mockReset();
  vi.mocked(api.clearHistory).mockReset();
});

it("coalesces repeated CSV export until the download completes, including on remount", async()=>{
  vi.stubGlobal("URL", class extends URL {static createObjectURL=()=>"blob:test";static revokeObjectURL=vi.fn();});
  const click=vi.spyOn(HTMLAnchorElement.prototype,"click").mockImplementation(()=>{});
  let complete!:(value:string)=>void;
  const pending=new Promise<string>(resolve=>{complete=resolve;});
  const call=vi.mocked(api.exportHistoryCsv).mockReset().mockReturnValue(pending);
  const first=renderHook(()=>useMoreHistory(vi.fn()));
  let job!: Promise<void>;
  act(()=>{job=first.result.current.exportCsv();void first.result.current.exportCsv();});
  first.unmount();
  const second=renderHook(()=>useMoreHistory(vi.fn()));
  act(()=>{void second.result.current.exportCsv();});
  await act(async()=>{complete("columns");await job;});
  expect(call).toHaveBeenCalledOnce();
  expect(click).toHaveBeenCalledOnce();
  await act(async()=>second.result.current.exportCsv());
  expect(click).toHaveBeenCalledTimes(2);
});

it("does not regroup all history dates when selection alone changes",async()=>{
  const data=Array.from({length:1000},(_,i)=>({...demoEntry,id:String(i),created_at:String(1700000000+i)}));
  const format=await import("../lib/format");
  const dates=vi.spyOn(format,"historyDate");
  render(<HistoryPanel history={data} histQ="" setHistQ={vi.fn()} onDelete={vi.fn()} onClearAll={vi.fn()} onClose={vi.fn()}/>);
  expect(dates).toHaveBeenCalledTimes(data.length);
  const box=screen.getAllByRole("checkbox")[0]!;
  dates.mockClear();
  fireEvent.click(box);
  expect(dates).not.toHaveBeenCalled();
});

it("keeps summary and detail in the app language even on another system locale",async()=>{
  setLang("en");
  vi.mocked(api.history).mockResolvedValue([demoEntry]);
  const time=vi.spyOn(Date.prototype,"toLocaleString").mockImplementation(locales=>String(locales || "system"));
  const noop=vi.fn();
  render(<TaskHome onSoftware={noop} onSpace={noop} onRadar={noop} onOrphans={noop} onHistory={noop} onPending={noop}/>);
  await screen.findByText(demoEntry.app_name);
  expect([...document.querySelectorAll("time")].map(el=>el.textContent)).toEqual(["en","en"]);
  time.mockRestore();
});

it("refreshes normally and submits only reviewed IDs across days, names and filters",async()=>{
  const L=t();
  const entry={...demoEntry,id:"second",created_at:"1701000000"};
  const extra={...demoEntry,id:"third",app_name:"Outside filter"};
  const all=[demoEntry,entry,extra];
  vi.mocked(api.history).mockResolvedValue(all);
  vi.mocked(api.deleteHistory).mockClear().mockResolvedValue(2);
  vi.mocked(requestConfirm).mockClear().mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  function Page() {
    const h=useMoreHistory(vi.fn());
    return <HistoryPanel history={h.history} histQ={h.histQ} setHistQ={h.setHistQ}
      onReload={()=>void h.loadHistory()} onDelete={ids=>void h.deleteHistory(ids)}
      onClearAll={vi.fn()} onClose={vi.fn()}/>;
  }
  render(<Page/>);
  const refresh=screen.getByRole("button",{name:L.manageReload});
  refresh.focus();
  fireEvent.click(refresh);
  expect(document.activeElement).toBe(screen.getByLabelText(L.historySearch));
  const picks=await screen.findAllByRole("checkbox");
  fireEvent.click(picks[2]!);
  fireEvent.change(screen.getByLabelText(L.historySearch),{target:{value:"First"}});
  expect(screen.queryByRole("checkbox",{checked:true})).toBeNull();
  for (const box of screen.getAllByRole("checkbox")) fireEvent.click(box);
  const remove=screen.getByRole("button",{name:L.historyRemoveSelected(2)});
  fireEvent.click(remove);
  await waitFor(()=>expect(requestConfirm).toHaveBeenCalledOnce());
  const opts = vi.mocked(requestConfirm).mock.calls[0]![0];
  expect(opts.targetsLabel).toBe(L.historyRemoveSelected(2));
  const shown=opts.targets!;
  expect(shown).toHaveLength(2);
  expect(shown[0]).not.toBe(shown[1]);
  expect(shown.every(line=>line.includes(demoEntry.app_name))).toBe(true);
  expect(api.deleteHistory).not.toHaveBeenCalled();
  vi.mocked(api.history).mockResolvedValue([extra]);
  remove.focus();
  fireEvent.click(remove);
  await waitFor(()=>expect(api.deleteHistory).toHaveBeenCalledWith(["first","second"]));
  expect(api.deleteHistory).toHaveBeenCalledOnce();
  expect(screen.queryByRole("checkbox")).toBeNull();
  expect(document.activeElement).toBe(screen.getByLabelText(L.historySearch));
});

it.each([
  ["zh", 2, 0], ["zh", 2, 1], ["zh", 1, 0], ["en", 2, 0], ["en", 2, 1], ["en", 1, 0],
] as const)("keeps keyboard focus after deleting a history row (%s/%s/%s)", (lang, count, index) => {
  setLang(lang);
  const rows = [demoEntry, { ...demoEntry, id: "second", app_name: "Second completed cleanup" }].slice(0, count);
  const target = rows[index]!;
  const after = rows.filter(row => row !== target);
  const props = { histQ: "", setHistQ: vi.fn(), onDelete: vi.fn(), onClearAll: vi.fn(), onClose: vi.fn() };
  const view = render(<HistoryPanel {...props} history={rows} />);
  const deleteButton = (app: string) => within(screen.getByText(app).closest('[role="listitem"]') as HTMLElement)
    .getByRole("button", { name: name => name.startsWith(t().deleteHistoryFor(app, "")) });
  const opener = deleteButton(target.app_name);
  opener.focus();
  fireEvent.click(opener);
  expect(props.onDelete).toHaveBeenCalledWith(target.id);
  view.rerender(<HistoryPanel {...props} history={after} mutating />);
  view.rerender(<HistoryPanel {...props} history={after} />);
  const next = after[0] ? deleteButton(after[0].app_name) : screen.getByRole("textbox", { name: t().historySearch });
  expect(document.activeElement).toBe(next);
});

describe("useMoreHistory", () => {
  it("serializes confirmed history writes and releases the controls after refreshing", async () => {
    const { result } = renderHook(() => useMoreHistory(vi.fn()));
    vi.mocked(requestConfirm).mockResolvedValue(true);
    const remove = vi.mocked(api.deleteHistory).mockClear();
    vi.mocked(api.history).mockResolvedValue([]);
    let finish!: (count: number) => void;
    remove.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    let first!: Promise<void>;
    await act(async () => { first = result.current.deleteHistory("A"); });
    expect(result.current.historyMutating).toBe(true);
    await act(async () => {
      await result.current.deleteHistory("B");
      await result.current.clearHistory();
      await result.current.exportCsv();
    });
    expect(remove.mock.calls).toEqual([[["A"]]]);
    expect(result.current.historyMutating).toBe(true);
    await act(async () => { finish(1); await first; });
    expect(result.current.historyMutating).toBe(false);
    remove.mockResolvedValueOnce(1);
    await act(async () => { await result.current.deleteHistory("B"); });
    expect(remove).toHaveBeenLastCalledWith(["B"]);
  });

  it.each(["zh", "en"] as const)("retains readable history and makes partial or all-corrupt results explicit in %s", async language => {
    setLang(language);
    const row = { id: "fixture", app_name: "Readable", deleted: 1, failed: 0, skipped: 0,
      aborted: false, dry_run: false, backup_dir: "", created_at: "1700000000" };
    vi.mocked(api.history).mockResolvedValueOnce({ entries: [row], corrupt_rows: 2 });
    const { result } = renderHook(() => useMoreHistory(vi.fn()));
    await act(async () => { await result.current.loadHistory(); });
    expect(result.current.history).toEqual([row]);
    expect(result.current.historyCorruptRows).toBe(2);
    expect(result.current.historyLoadError).toBeNull();
    const props = { histQ: "", setHistQ: vi.fn(), onDelete: vi.fn(), onClearAll: vi.fn(), onClose: vi.fn() };
    const view = render(<HistoryPanel {...props} history={result.current.history} corruptRows={2} />);
    expect(screen.getByRole("alert").textContent).toBe(t().historyPartial(2));
    expect(screen.getByText("Readable")).toBeTruthy();
    view.rerender(<HistoryPanel {...props} history={[]} corruptRows={2} />);
    expect(screen.queryByText(t().noHistory)).toBeNull();
    expect(screen.getByText(t().historyUnreadable)).toBeTruthy();
    expect(screen.getByRole("button", { name: t().clearHistory }).hasAttribute("disabled")).toBe(false);
  });

  it("ignores a closed or replaced history read", async () => {
    let finish!: (rows: Awaited<ReturnType<typeof api.history>>) => void;
    vi.mocked(api.history).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    const error = vi.fn();
    const { result } = renderHook(() => useMoreHistory(error));
    let old!: Promise<void>;
    act(() => { old = result.current.loadHistory(); });
    expect(result.current.historyLoading).toBe(true);
    act(() => result.current.closeHistory());
    vi.mocked(api.history).mockRejectedValueOnce(new Error("current denied"));
    await act(async () => { await result.current.loadHistory(); });
    const currentError = result.current.historyLoadError;
    await act(async () => { finish([]); await old; });
    expect(result.current.historyLoadError).toBe(currentError);
    expect(result.current.openHistory).toBe(false);
    expect(result.current.historyLoading).toBe(false);
    expect(error).toHaveBeenCalledOnce();
  });

  it.each(["zh", "en"] as const)("separates loading, failed and empty history in %s", lang => {
    setLang(lang);
    const L = t();
    const reload = vi.fn();
    const props = { history: [], histQ: "", setHistQ: vi.fn(), onDelete: vi.fn(), onClearAll: vi.fn(), onClose: vi.fn(), onReload: reload };
    const view = render(<HistoryPanel {...props} loading />);
    expect(screen.getByRole("status").textContent).toBe(L.loadingGeneric);
    expect(screen.queryByText(L.noHistory)).toBeNull();
    view.rerender(<HistoryPanel {...props} loadError="read denied" />);
    expect(screen.getByRole("alert").textContent).toContain("read denied");
    expect(screen.queryByText(L.noHistory)).toBeNull();
    act(() => screen.getByRole("button", { name: L.manageReload }).click());
    expect(reload).toHaveBeenCalledOnce();
    view.rerender(<HistoryPanel {...props} />);
    expect(screen.getByText(L.noHistory)).toBeTruthy();
  });
  beforeEach(() => {
    vi.clearAllMocks();
    (requestConfirm as ReturnType<typeof vi.fn>).mockResolvedValue(true);
  });

  it("loads history and opens the panel", async () => {
    (api.history as ReturnType<typeof vi.fn>).mockResolvedValue([
      { id: "L1", app_name: "Demo", deleted: 1, failed: 0, skipped: 0, delayed: 0, aborted: false, dry_run: false, backup_dir: "", created_at: "1" },
    ]);
    const onError = vi.fn();
    const { result } = renderHook(() => useMoreHistory(onError));
    await act(async () => {
      await result.current.loadHistory();
    });
    expect(result.current.openHistory).toBe(true);
    expect(result.current.history).toHaveLength(1);
    expect(onError).not.toHaveBeenCalled();
  });

  it("routes load failures to onError", async () => {
    (api.history as ReturnType<typeof vi.fn>).mockRejectedValue("boom");
    const onError = vi.fn();
    const { result } = renderHook(() => useMoreHistory(onError));
    await act(async () => {
      await result.current.loadHistory();
    });
    expect(onError).toHaveBeenCalled();
    expect(result.current.openHistory).toBe(false);
  });

  it("skips delete when confirm is declined", async () => {
    (requestConfirm as ReturnType<typeof vi.fn>).mockResolvedValue(false);
    (api.history as ReturnType<typeof vi.fn>).mockResolvedValue([]);
    const onError = vi.fn();
    const { result } = renderHook(() => useMoreHistory(onError));
    await act(async () => {
      await result.current.deleteHistory("L1");
    });
    expect(api.deleteHistory).not.toHaveBeenCalled();
    expect(onError).not.toHaveBeenCalled();
  });

  it("reloads after confirmed deletion and retains rows on failure", async () => {
    const rows = [{ id: "L1", app_name: "Demo", deleted: 1, failed: 0, skipped: 0, delayed: 0, aborted: false, dry_run: false, backup_dir: "", created_at: "1" }];
    vi.mocked(api.history).mockResolvedValue(rows);
    const error = vi.fn();
    const { result } = renderHook(() => useMoreHistory(error));
    await act(async () => { await result.current.loadHistory(); });
    vi.mocked(api.deleteHistory).mockRejectedValueOnce(new Error("denied"));
    await act(async () => { await result.current.deleteHistory("L1"); });
    expect(result.current.history).toEqual(rows);
    expect(error).toHaveBeenCalledOnce();
    expect(toast.success).not.toHaveBeenCalled();
    vi.mocked(api.deleteHistory).mockResolvedValueOnce(1);
    vi.mocked(api.history).mockResolvedValueOnce([]);
    await act(async () => { await result.current.deleteHistory("L1"); });
    expect(api.deleteHistory).toHaveBeenCalledWith(["L1"]);
    expect(result.current.history).toEqual([]);
    expect(toast.success).toHaveBeenCalledOnce();
  });

  it("only clears history after confirmation and a successful native write", async () => {
    const rows = [{ id: "L1", app_name: "Demo", deleted: 1, failed: 0, skipped: 0, delayed: 0, aborted: false, dry_run: false, backup_dir: "", created_at: "1" }];
    vi.mocked(api.history).mockResolvedValue(rows);
    const error = vi.fn();
    const { result } = renderHook(() => useMoreHistory(error));
    await act(async () => { await result.current.loadHistory(); });
    vi.mocked(requestConfirm).mockResolvedValueOnce(false);
    await act(async () => { await result.current.clearHistory(); });
    expect(api.clearHistory).not.toHaveBeenCalled();
    vi.mocked(api.clearHistory).mockRejectedValueOnce("denied");
    await act(async () => { await result.current.clearHistory(); });
    expect(result.current.history).toEqual(rows);
    expect(error).toHaveBeenCalledOnce();
    vi.mocked(api.clearHistory).mockResolvedValueOnce(undefined);
    await act(async () => { await result.current.clearHistory(); });
    expect(result.current.history).toEqual([]);
    expect(toast.success).toHaveBeenCalledOnce();
  });

  it("refreshes a zero-row deletion without reporting success", async () => {
    const row = { id: "L1", app_name: "Demo", deleted: 1, failed: 0, skipped: 0, delayed: 0, aborted: false, dry_run: false, backup_dir: "", created_at: "1" };
    const error = vi.fn();
    const { result } = renderHook(() => useMoreHistory(error));
    vi.mocked(api.history).mockResolvedValueOnce([row]);
    await act(async () => { await result.current.loadHistory(); });
    vi.mocked(api.deleteHistory).mockResolvedValueOnce(0);
    vi.mocked(api.history).mockResolvedValueOnce([]);
    await act(async () => { await result.current.deleteHistory(row.id); });

    expect(result.current.history).toEqual([]);
    expect(toast.info).toHaveBeenCalledExactlyOnceWith(t().historyDeleteNoMatch);
    expect(toast.success).not.toHaveBeenCalled();
    expect(error).not.toHaveBeenCalled();
  });

  const laterRow = { id: "L2", app_name: "Later", deleted: 2, failed: 0, skipped: 0, delayed: 0, aborted: false, dry_run: false, backup_dir: "", created_at: "2" };

  // A cleanup that finishes elsewhere appends a record. The toolbox panel
  // used to keep the list it had read when it opened.
  it.each(["zh", "en"] as const)("shows a record appended while the panel is open and keeps the search (%s)", async language => {
    setLang(language);
    const rows = [demoEntry];
    vi.mocked(api.history).mockImplementation(async () => ({ entries: [...rows], corrupt_rows: 0 }));
    const { result } = renderHook(() => useMoreHistory(vi.fn()));
    await act(async () => { await result.current.loadHistory(); });
    act(() => result.current.setHistQ("later"));
    const reads = () => vi.mocked(api.history).mock.calls.length;
    const before = reads();
    let finish!: (value: Awaited<ReturnType<typeof api.history>>) => void;
    vi.mocked(api.history).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    rows.push(laterRow);
    await act(async () => { notifyHistoryChanged(); });
    // The rows on screen stay until the refreshed list arrives.
    expect(result.current.history).toEqual([demoEntry]);
    expect(result.current.historyLoading).toBe(true);
    await act(async () => { finish({ entries: rows, corrupt_rows: 1 }); });
    expect(result.current.history).toEqual([demoEntry, laterRow]);
    expect(result.current.historyCorruptRows).toBe(1);
    expect(result.current.histQ).toBe("later");
    expect(result.current.historyLoading).toBe(false);
    expect(reads()).toBe(before + 1);
  });

  it("an appended record reaches a panel whose first read is still in flight", async () => {
    let finishOld!: (value: Awaited<ReturnType<typeof api.history>>) => void;
    vi.mocked(api.history).mockImplementationOnce(() => new Promise(resolve => { finishOld = resolve; }));
    const { result } = renderHook(() => useMoreHistory(vi.fn()));
    let first!: Promise<void>;
    act(() => { first = result.current.loadHistory(); });
    vi.mocked(api.history).mockResolvedValueOnce({ entries: [demoEntry, laterRow], corrupt_rows: 0 });
    await act(async () => { notifyHistoryChanged(); });
    await waitFor(() => expect(result.current.history).toEqual([demoEntry, laterRow]));
    // The older, shorter answer arrives last and must not replace the list.
    await act(async () => { finishOld({ entries: [demoEntry], corrupt_rows: 0 }); await first; });
    expect(result.current.history).toEqual([demoEntry, laterRow]);
    expect(result.current.historyLoading).toBe(false);
  });

  it("a failed refresh after an appended record replaces the stale rows with a reload", async () => {
    vi.mocked(api.history).mockResolvedValueOnce({ entries: [demoEntry], corrupt_rows: 0 });
    const error = vi.fn();
    const { result } = renderHook(() => useMoreHistory(error));
    await act(async () => { await result.current.loadHistory(); });
    vi.mocked(api.history).mockRejectedValueOnce(new Error("read denied"));
    await act(async () => { notifyHistoryChanged(); });
    await waitFor(() => expect(result.current.historyLoadError).toBeTruthy());
    expect(result.current.history).toEqual([]);
    expect(result.current.historyLoading).toBe(false);
    expect(error).toHaveBeenCalledOnce();
    vi.mocked(api.history).mockResolvedValueOnce({ entries: [demoEntry, laterRow], corrupt_rows: 0 });
    await act(async () => { await result.current.loadHistory(); });
    expect(result.current.history).toEqual([demoEntry, laterRow]);
    expect(result.current.historyLoadError).toBeNull();
  });

  it("a closed panel does not read on a change and reads afresh when it opens", async () => {
    vi.mocked(api.history).mockResolvedValue({ entries: [demoEntry], corrupt_rows: 0 });
    const { result } = renderHook(() => useMoreHistory(vi.fn()));
    await act(async () => { await result.current.loadHistory(); });
    act(() => result.current.closeHistory());
    const reads = vi.mocked(api.history).mock.calls.length;
    await act(async () => { notifyHistoryChanged(); });
    expect(vi.mocked(api.history).mock.calls.length).toBe(reads);
    vi.mocked(api.history).mockResolvedValue({ entries: [demoEntry, laterRow], corrupt_rows: 0 });
    await act(async () => { await result.current.loadHistory(); });
    expect(result.current.history).toEqual([demoEntry, laterRow]);
  });

  it.each(["delete", "clear"] as const)("a write announces its own change without a second read (%s)", async action => {
    vi.mocked(api.history).mockResolvedValue({ entries: [demoEntry], corrupt_rows: 0 });
    vi.mocked(api.deleteHistory).mockResolvedValue(1);
    vi.mocked(api.clearHistory).mockResolvedValue(undefined);
    const { result } = renderHook(() => useMoreHistory(vi.fn()));
    await act(async () => { await result.current.loadHistory(); });
    const reads = vi.mocked(api.history).mock.calls.length;
    await act(async () => {
      if (action === "delete") await result.current.deleteHistory(demoEntry.id);
      else await result.current.clearHistory();
    });
    // A delete re-reads once by itself; a clear empties the list without one.
    expect(vi.mocked(api.history).mock.calls.length).toBe(reads + (action === "delete" ? 1 : 0));
  });

  it.each([1, 0])("drops the stale rows when the read after a delete of %s record fails", async removed => {
    vi.mocked(api.history).mockResolvedValueOnce({ entries: [demoEntry], corrupt_rows: 0 });
    const error = vi.fn();
    const { result } = renderHook(() => useMoreHistory(error));
    await act(async () => { await result.current.loadHistory(); });
    vi.mocked(api.deleteHistory).mockResolvedValueOnce(removed);
    vi.mocked(api.history).mockRejectedValueOnce(new Error("read denied"));
    await act(async () => { await result.current.deleteHistory(demoEntry.id); });
    // The record is gone; no row may offer it for deletion again.
    expect(result.current.history).toEqual([]);
    expect(result.current.historyLoadError).toBeTruthy();
    expect(result.current.historyMutating).toBe(false);
    expect(toast.success).not.toHaveBeenCalled();
    expect(toast.info).not.toHaveBeenCalled();
    expect(error).toHaveBeenCalledOnce();
    vi.mocked(api.history).mockResolvedValueOnce({ entries: [laterRow], corrupt_rows: 0 });
    const reads = vi.mocked(api.history).mock.calls.length;
    await act(async () => { await result.current.loadHistory(); });
    expect(result.current.history).toEqual([laterRow]);
    expect(result.current.historyLoadError).toBeNull();
    expect(vi.mocked(api.history).mock.calls.length).toBe(reads + 1);
  });

  // Two cleanups of one app can share a minute. The list, the delete buttons
  // and the confirmation used to name them identically.
  const sameMinute = (id: string, offset: number, deleted: number, failed: number) => ({
    ...demoEntry, id, app_name: "Same app", created_at: String(1_700_000_040 + offset), deleted, failed,
  });

  it.each(["zh", "en"] as const)("names two records of one app in the same minute by time and result (%s)", language => {
    setLang(language);
    const L = t();
    const first = sameMinute("R1", 5, 8, 0);
    const second = sameMinute("R2", 10, 0, 2);
    const onDelete = vi.fn();
    render(<HistoryPanel history={[first, second]} histQ="" setHistQ={vi.fn()} onDelete={onDelete} onClearAll={vi.fn()} onClose={vi.fn()} />);
    const buttons = screen.getAllByRole("button", { name: name => name.startsWith(L.deleteHistoryFor("Same app", "")) });
    expect(buttons.map(button => button.getAttribute("aria-label"))).toEqual([
      L.deleteHistoryFor("Same app", `${historyWhen(first.created_at)} · ${L.histRow(8, 0)}`),
      L.deleteHistoryFor("Same app", `${historyWhen(second.created_at)} · ${L.histRow(0, 2)}`),
    ]);
    fireEvent.click(buttons[1]!);
    expect(onDelete).toHaveBeenCalledExactlyOnceWith("R2");
  });

  it.each(["zh", "en"] as const)("the confirmation names the same record as the delete button (%s)", async language => {
    setLang(language);
    const L = t();
    const first = sameMinute("R1", 5, 8, 0);
    const second = sameMinute("R2", 10, 0, 2);
    vi.mocked(api.history).mockResolvedValue({ entries: [first, second], corrupt_rows: 0 });
    vi.mocked(api.deleteHistory).mockResolvedValue(1);
    const { result } = renderHook(() => useMoreHistory(vi.fn()));
    await act(async () => { await result.current.loadHistory(); });
    await act(async () => { await result.current.deleteHistory(second.id); });
    expect(requestConfirm).toHaveBeenCalledWith(expect.objectContaining({
      message: L.deleteHistoryConfirm("Same app", `${historyWhen(second.created_at)} · ${L.histRow(0, 2)}`),
    }));
    expect(api.deleteHistory).toHaveBeenCalledExactlyOnceWith(["R2"]);
  });

  it.each(["zh", "en"] as const)("opens each same-name history backup by its own accessible name (%s)", async language => {
    setLang(language);
    const { useBackupSessionRequest, clearBackupSessionRequest } = await import("../lib/backupSessionNavigation");
    const rows = ["alpha", "beta"].map(name => ({
      ...sameMinute(name, 5, 8, 0), backup_dir: "D:/Backups/" + name,
    }));
    const { result } = renderHook(() => useBackupSessionRequest());
    render(<HistoryPanel history={rows} histQ="" setHistQ={vi.fn()} onDelete={vi.fn()} onClearAll={vi.fn()} onClose={vi.fn()} />);
    for (const row of rows) {
      const name = [t().homeShowBackup, row.app_name, historyRecordDetail(row, rows, t())].join(" · ");
      const button = screen.getByRole("button", { name });
      expect(name).toContain(row.id);
      fireEvent.click(button);
      expect(result.current?.name).toBe(row.id);
      act(() => clearBackupSessionRequest(result.current!.id));
    }
  });

  // Two records of one app can share a second and a result, or have no time
  // at all. The button and the confirmation must still tell them apart, in
  // both languages.
  it.each(["zh", "en"] as const)("separates records that share a second and a result, or have no time (%s)", async language => {
    setLang(language);
    const L = t();
    const twin = { ...sameMinute("R0000000000aaaaaa", 5, 8, 0), backup_dir: "C:\\Backups\\Same app-20231114-221320" };
    const other = { ...twin, id: "R0000000000bbbbbb", backup_dir: "" };
    expect(historyRecordDetail(twin, [twin, other], L))
      .toBe(`${historyWhen(twin.created_at)} · ${L.histRow(8, 0)} · Same app-20231114-221320`);
    expect(historyRecordDetail(other, [twin, other], L))
      .toBe(`${historyWhen(other.created_at)} · ${L.histRow(8, 0)} · ${L.historyRecordRef("bbbbbb")}`);
    // A record unlike any other of its app gets no extra detail.
    expect(historyRecordDetail(twin, [twin], L)).toBe(`${historyWhen(twin.created_at)} · ${L.histRow(8, 0)}`);
    // A legacy row has no usable time; its twin is told apart the same way.
    const legacy = { ...demoEntry, id: "x", app_name: "Legacy", created_at: "", backup_dir: "" };
    const legacyTwin = { ...legacy, id: "R0000000000cccccc" };
    expect(historyRecordDetail(legacy, [legacy, legacyTwin], L)).toBe(`${L.histRow(1, 0)} · ${L.historyRecordRef("x")}`);
    expect(historyRecordDetail(legacyTwin, [legacy, legacyTwin], L)).toBe(`${L.histRow(1, 0)} · ${L.historyRecordRef("cccccc")}`);

    // The list says the same thing as the detail, and the confirmation repeats it.
    const onDelete = vi.fn();
    render(<HistoryPanel history={[twin, other]} histQ="" setHistQ={vi.fn()} onDelete={onDelete} onClearAll={vi.fn()} onClose={vi.fn()} />);
    expect(screen.getByRole("button", {name:L.homeShowBackup+" · "+twin.app_name+" · "+historyRecordDetail(twin,[twin,other],L)})).toBeTruthy();
    const labels = screen.getAllByRole("button", { name: name => name.startsWith(L.deleteHistoryFor("Same app", "")) })
      .map(button => button.getAttribute("aria-label"));
    expect(new Set(labels).size).toBe(2);
    expect(labels).toContain(L.deleteHistoryFor("Same app", historyRecordDetail(twin, [twin, other], L)));
    expect(labels).toContain(L.deleteHistoryFor("Same app", historyRecordDetail(other, [twin, other], L)));

    vi.mocked(api.history).mockResolvedValue({ entries: [legacy, legacyTwin], corrupt_rows: 0 });
    vi.mocked(api.deleteHistory).mockResolvedValue(1);
    vi.mocked(requestConfirm).mockResolvedValue(true);
    const { result } = renderHook(() => useMoreHistory(vi.fn()));
    await act(async () => { await result.current.loadHistory(); });
    await act(async () => { await result.current.deleteHistory(legacyTwin.id); });
    expect(requestConfirm).toHaveBeenCalledWith(expect.objectContaining({
      message: L.deleteHistoryConfirm("Legacy", historyRecordDetail(legacyTwin, [legacy, legacyTwin], L)),
    }));
    expect(api.deleteHistory).toHaveBeenCalledExactlyOnceWith(["R0000000000cccccc"]);
  });

  it.each([0, 2])("downloads CSV with corrupt count %s and releases its URL and temporary anchor", async corrupt => {
    const warning = corrupt ? `\n# skipped_unreadable_rows,${corrupt}\n` : "";
    vi.mocked(api.exportHistoryCsv).mockResolvedValueOnce("name,count\nDemo,1" + warning);
    const create = vi.fn(() => "blob:csv"), revoke = vi.fn();
    vi.stubGlobal("URL", class extends URL { static createObjectURL = create; static revokeObjectURL = revoke; });
    const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      expect(this.download).toBe("remova-history.csv");
      expect(this.href).toBe("blob:csv");
      expect(this.isConnected).toBe(true);
    });
    const error = vi.fn();
    const { result } = renderHook(() => useMoreHistory(error));
    await act(async () => { await result.current.exportCsv(); });
    expect(create).toHaveBeenCalledWith(expect.any(Blob));
    expect(click).toHaveBeenCalledOnce();
    expect(revoke).toHaveBeenCalledExactlyOnceWith("blob:csv");
    expect(document.querySelector('a[download="remova-history.csv"]')).toBeNull();
    if (corrupt) expect(toast.info).toHaveBeenCalledWith(t().historyPartial(corrupt));
    else expect(toast.success).toHaveBeenCalledWith(t().exportCsv);
    vi.mocked(api.exportHistoryCsv).mockRejectedValueOnce("denied");
    await act(async () => { await result.current.exportCsv(); });
    expect(error).toHaveBeenCalledOnce();
    expect(click).toHaveBeenCalledOnce();
  });
});

it.each(["delete","clear","refused"])("retires an older background read when a write takes over (%s)", async action => {
  const onError=vi.fn();
  const {result}=renderHook(()=>useMoreHistory(onError));
  let release!:()=>void;
  vi.mocked(requestConfirm).mockReset().mockResolvedValue(true);
  vi.mocked(api.history).mockReset().mockResolvedValueOnce({entries:[demoEntry],corrupt_rows:0})
    .mockImplementationOnce(()=>new Promise(resolve=>{release=()=>resolve({entries:[demoEntry],corrupt_rows:0});}))
    .mockResolvedValue({entries:[],corrupt_rows:0});
  vi.mocked(api.deleteHistory).mockReset().mockResolvedValue(1);
  vi.mocked(api.clearHistory).mockReset().mockResolvedValue(undefined);
  if(action==="refused") vi.mocked(api.clearHistory).mockRejectedValueOnce("denied");
  await act(async()=>result.current.loadHistory());
  await act(async()=>notifyHistoryChanged());
  expect(result.current.historyLoading).toBe(true);
  await act(async()=>action==="delete"?result.current.deleteHistory(demoEntry.id):result.current.clearHistory());
  await act(async()=>release());
  expect(result.current.historyLoading).toBe(false);
  expect(result.current.historyMutating).toBe(false);
  expect(result.current.history).toHaveLength(action==="refused" ? 1 : 0);
  expect(onError).toHaveBeenCalledTimes(action==="refused" ? 1 : 0);
});

it("does not drop appends that race with the read after a deletion", async () => {
  const later = {...demoEntry,id:"next"};
  let finish!: () => void;
  const read = vi.mocked(api.history).mockReset()
    .mockResolvedValueOnce([demoEntry])
    .mockImplementationOnce(()=>new Promise(resolve=>{finish=()=>resolve([]);}))
    .mockResolvedValue([later]);
  vi.mocked(requestConfirm).mockResolvedValue(true);
  vi.mocked(api.deleteHistory).mockResolvedValueOnce(1);
  const {result}=renderHook(()=>useMoreHistory(vi.fn()));
  await act(async()=>result.current.loadHistory());
  let write!: Promise<void>;
  await act(async()=>{write=result.current.deleteHistory(demoEntry.id);});
  expect(read).toHaveBeenCalledTimes(2);
  await act(async()=>{notifyHistoryChanged();notifyHistoryChanged();finish();await write;});
  await waitFor(()=>expect(result.current.history).toEqual([later]));
  expect(read).toHaveBeenCalledTimes(3);
});

it("retranslates a retained history read without replaying it or displacing another error",async()=>{
  const {useAppCoreState}=await import("../hooks/useAppCoreState");
  vi.mocked(api.history).mockClear().mockRejectedValueOnce("inventory:rules");
  const view=renderHook(()=>{
    const core=useAppCoreState();
    return {core,history:useMoreHistory(core.setError)};
  });
  await act(async()=>view.result.current.history.loadHistory());
  expect(view.result.current.history.historyLoadError).toBe(t().inventoryRules);
  setLang("en");
  view.rerender();
  expect.soft(view.result.current.core.error).toBe(t().inventoryRules);
  expect.soft(view.result.current.history.historyLoadError).toBe(t().inventoryRules);
  act(()=>{view.result.current.core.setError("unrelated");});
  setLang("zh");
  view.rerender();
  expect(view.result.current.core.error).toBe("unrelated");
  expect(api.history).toHaveBeenCalledOnce();
});

it.each(["zh","en"] as const)("preserves partial cache progress on home and in history in %s",async lang=>{
  setLang(lang);
  const entry={...demoEntry,deleted:0,failed:1,partial_cache:{removed:17,reason:"changed"}};
  vi.mocked(api.history).mockResolvedValue([entry]);
  const noop=vi.fn();
  render(<TaskHome onSoftware={noop} onSpace={noop} onRadar={noop} onOrphans={noop} onHistory={noop} onPending={noop}/>);
  await screen.findByText(entry.app_name);
  const L=t();
  expect(document.body.textContent).toContain(L.cacheChanged);
  expect(historyRecordDetail(entry,[entry],L)).toContain(L.cacheChanged);
  expect(historyRecordDetail(entry,[entry],L)).toContain("17");
  expect(historyRecordDetail(demoEntry,[demoEntry],L)).not.toContain(L.cacheChanged);
  expect(screen.getByRole("button",{name:L.homeShowHistory})).toBeTruthy();
});

it.each(["zh","en"] as const)("distinguishes actual changes, Windows errors and unknown cache errors in %s",lang=>{
  setLang(lang);
  const L=t();
  for(const [reason,label] of [["changed",L.cacheChanged],["locked",L.reportFileBusy],["access",L.cacheAccessDenied],["io",L.cacheIoError]] as const){
    const detail=historyRecordDetail({...demoEntry,partial_cache:{removed:2,reason}},[demoEntry],L);
    expect(detail).toContain(L.cachePartialCount(2));
    expect(detail).toContain(label);
    if(reason!=="changed")expect(detail).not.toContain(L.cacheChanged);
  }
});
