// @vitest-environment jsdom
import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { renderHook, act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useMoreHistory } from "../hooks/useMoreHistory";
import { HistoryPanel } from "../components/HistoryPanel";
import { TaskHome } from "../components/TaskHome";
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
  render(<TaskHome onSoftware={noop} onSpace={noop} onRadar={noop} onOrphans={noop} onHistory={noop} onPending={noop} onIdle={noop} />);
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
