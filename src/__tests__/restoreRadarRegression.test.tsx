// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { useMoreRestore } from "../hooks/useMoreRestore";
import { RestorePanel } from "../components/RestorePanel";
import { DiskRadarPanel } from "../components/DiskRadarPanel";
import { refreshPending, watchPendingWrite } from "../lib/pendingSources";
import { t, formatSize, setLang } from "../i18n";
import { requestConfirm } from "../lib/confirm";
import { toast } from "../lib/toast";
import type { BackupSessionStatus } from "../lib/backupSession";

const native = vi.hoisted(() => ({ previewRestore: vi.fn(), backupSessions: vi.fn(), deleteBackupSession: vi.fn(), restoreSessionByName: vi.fn(), listLocalDrives: vi.fn(), listTopDirSizes: vi.fn(), listDirChildren: vi.fn(), openPath: vi.fn(),
  cancelRestorePreview: vi.fn(async (_operationId: string) => true),
  beginAssociationScan: vi.fn(async () => 201), cancelAssociationScan: vi.fn(async () => {}),
  associationScanProgress: vi.fn(async () => null) }));
vi.mock("../lib/api", () => ({ api: native }));
vi.mock("../lib/confirm", () => ({ getConfirm: () => null, requestConfirm: vi.fn(async () => true) }));
vi.mock("../lib/toast", () => ({ toast: { success: vi.fn(), info: vi.fn(), error: vi.fn() } }));
afterEach(() => { cleanup(); setLang("zh"); });
beforeEach(() => {
  vi.clearAllMocks();
  native.backupSessions.mockResolvedValue([{ name: "older-backup", size_kb: 1, created_at: "", sealed: true }]);
  native.previewRestore.mockImplementation(async (name: string) => ({ name, review_version: "preview", files: 1, registry: 0, path_entries: 0, existing: 0, unavailable: 0, entries: [] }));
  native.listLocalDrives.mockResolvedValue([{ letter: "C", is_system: true, total_gb: 1, free_gb: 1 }]);
  native.listTopDirSizes.mockResolvedValue([{ path: "root", name: "root", size_kb: 1, capped: true, scanned: 12345 }]);
  native.openPath.mockResolvedValue(undefined);
});

function renderVisibleRestore(onError: (message: string) => void = vi.fn()) {
  const hook = renderHook(() => useMoreRestore(onError));
  act(() => hook.result.current.setPreviewVisible(true));
  return hook;
}

it("rejects a late successful disk result after cancellation", async () => {
  const scan = native.listTopDirSizes;
  let finish!: (rows: []) => void;
  scan.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  const onError = vi.fn();
  render(<DiskRadarPanel onClose={vi.fn()} onError={onError} />);
  await waitFor(() => expect(scan).toHaveBeenCalledOnce());
  fireEvent.click(screen.getByRole("button", { name: t().cancelScan }));
  await act(async () => { finish([]); });
  // The radar is read-only and has no cleanup to re-run, so it says what
  // actually happened instead of borrowing the cleanup wording.
  expect(screen.getByRole("status").textContent).toBe(
    // First load: there is no previous result to keep, so the radar
    // says so instead of promising one.
    t().diskRadarCancelledEmpty,
  );
  expect(onError).not.toHaveBeenCalled();
  expect(native.cancelAssociationScan).toHaveBeenCalledWith(201);
  expect(screen.queryByText(t().radarEmpty)).toBeNull();
});

it("shows the radar wording for the progress counter", async () => {
  let finish!: (rows: unknown[]) => void;
  native.listTopDirSizes.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  render(<DiskRadarPanel onClose={vi.fn()} onError={vi.fn()} />);
  await waitFor(() => expect(native.listTopDirSizes).toHaveBeenCalled());
  // The radar counts entries checked, not "items found".
  expect(screen.getByText(t().scanFoundRadar(0))).toBeTruthy();
  expect(screen.queryByText(t().scanFound(0))).toBeNull();
  await act(async () => { finish([{ path: "root", name: "root", size_kb: 1, capped: true, scanned: 12345 }]); });
});

it("names the failed radar scan without pointing at an analyze button", async () => {
  native.listTopDirSizes.mockRejectedValueOnce(new Error("boom"));
  render(<DiskRadarPanel onClose={vi.fn()} onError={vi.fn()} />);
  const L = t();
  // The radar has a reload button, not an analyze button, so the failure note
  // must not borrow the cleanup scan's "analyze again" phrasing.
  expect(await screen.findByText(L.diskRadarFailed)).toBeTruthy();
  expect(screen.queryByText(L.scanFailedIncomplete)).toBeNull();
});

it("refreshes the drilled-down parent instead of jumping back to the top", async () => {
  native.listDirChildren.mockResolvedValue({ rows: [{ path: "A/child", name: "A child", size_kb: 1, capped: false }], omitted: 0, capped: false });
  render(<DiskRadarPanel onClose={vi.fn()} onError={vi.fn()} />);
  const topFloor = (await screen.findAllByText((_c, el) =>
    (el?.textContent ?? "").includes(t().diskRadarFloor(formatSize(1), 12345))))[0]!;
  expect(topFloor).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: t().detailShow }));
  await screen.findByText("A child");
  // A refresh while inside a drill-down must re-scan the open folder —
  // jumping back to the top view would throw away the user's place and the
  // partial-list notes with it.
  fireEvent.click(screen.getByRole("button", { name: t().manageReload }));
  await waitFor(() => expect(native.listDirChildren).toHaveBeenCalledTimes(2));
  expect(screen.getByText("A child")).toBeTruthy();
  expect(screen.getByRole("button", { name: t().folderParent })).toBeTruthy();
  expect(native.listTopDirSizes).toHaveBeenCalledTimes(1);
});

it("keeps the visible list when a refresh is cancelled", async () => {
  // First load succeeds; the refresh hangs; cancelling it must not wipe the
  // rows the user is reading.
  render(<DiskRadarPanel onClose={vi.fn()} onError={vi.fn()} />);
  expect(await screen.findByText("root")).toBeTruthy();
  let finish!: (rows: unknown[]) => void;
  native.listTopDirSizes.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  fireEvent.click(screen.getByRole("button", { name: t().manageReload }));
  await waitFor(() => expect(native.listTopDirSizes).toHaveBeenCalledTimes(2));
  fireEvent.click(screen.getByRole("button", { name: t().diskRadarViewPrevious }));
  expect(document.activeElement).toBe(screen.getByRole("list", { name: t().diskRadarTitle }));
  expect(native.listTopDirSizes).toHaveBeenCalledTimes(2);
  fireEvent.click(screen.getByRole("button", { name: t().cancelScan }));
  await act(async () => { finish([]); });
  // The previous row survives, and the note says the list was kept.
  expect(screen.getByText("root")).toBeTruthy();
  expect(screen.getByRole("status").textContent).toBe(t().diskRadarCancelled);
});

it("keeps restore failures beyond the twentieth row in a bounded scroll area", () => {
  const messages = Array.from({ length: 25 }, (_, i) => `restore-row-${i + 1}`);
  const { container } = render(<RestorePanel sessions={[]} pick="" setPick={() => {}}
    busy={false} msgs={messages} onRun={() => {}} onDelete={() => {}} onClose={() => {}} />);
  const details = container.querySelector("pre")!;
  expect(details.textContent).toContain("restore-row-25");
  expect(details.style.maxHeight).toBe("240px");
  expect(details.style.overflow).toBe("auto");
});

it("names the selected backup and reports skipped or failed rows without a success toast", async () => {
  native.restoreSessionByName.mockResolvedValue(["restored file", "skipped protected restore target: protected", "restore failed for broken: denied"]);
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  await act(async () => { await result.current.runRestore(); });
  expect(requestConfirm).toHaveBeenCalledWith(expect.objectContaining({ message: t().restorePlan("older-backup",1,0,0,false,false) }));
  expect(native.restoreSessionByName).toHaveBeenCalledWith("older-backup", expect.any(String), "preview");
  expect(toast.success).not.toHaveBeenCalled();
  expect(toast.info).toHaveBeenCalledWith(t().restoreIncomplete);
  expect(result.current.restoreMsgs).toEqual([
    `${t().restoreDone}: file`,
    `${t().restoreSkippedProtectedTarget}: protected`,
    `${t().restoreFileFailed}: broken: denied`,
  ]);
});

it.each(["zh", "en"] as const)("keeps backup verification and cancellation reasons in %s", async (lang) => {
  setLang(lang);
  const L = t();
  const unknownReason = "skipped unreadable backup stream: C:\\backup\\future-file";
  native.restoreSessionByName.mockResolvedValue([
    "restored C:\\data\\first.txt",
    "skipped existing restore target: C:\\data\\late.txt",
    "restore directory may be incomplete: C:\\data\\partial: cancelled",
    "skipped modified backup entry (digest mismatch): demo/file.txt",
    "skipped backup directory too large to verify: demo",
    "skipped unrecorded backup file: demo/unexpected.txt",
    "skipped backup directory with missing recorded file: demo/missing.txt",
    "skipped changed PATH scope: Machine",
    "PATH scope restore failed for User: access denied",
    "PATH restore failed for C:\\OldTool\\bin: access denied",
    "restore cancelled",
    "restore cancelled before remaining PATH entries",
    "restore cancelled before remaining registry imports",
    unknownReason,
  ]);
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  await act(async () => { await result.current.runRestore(); });
  expect(requestConfirm).toHaveBeenCalledWith(expect.objectContaining({
    message: expect.stringContaining(lang === "zh" ? "现有文件和目录会保留" : "Existing files and directories will be kept"),
  }));
  expect(result.current.restoreMsgs).toEqual([
    `${L.restoreDone}: C:\\data\\first.txt`,
    `${L.restoreTargetOccupied}: C:\\data\\late.txt`,
    `${L.restoreDirectoryIncomplete}: C:\\data\\partial: cancelled`,
    `${L.restoreSkippedDigestMismatch}: demo/file.txt`,
    `${L.restoreSkippedVerificationLimit}: demo`,
    `${L.restoreSkippedUnrecordedFile}: demo/unexpected.txt`,
    `${L.restoreSkippedIncompleteDirectory}: demo/missing.txt`,
    `${L.restorePathScopeChanged}: Machine`,
    `${L.restorePathScopeFailed}: User: access denied`,
    `${L.restorePathFailed}: C:\\OldTool\\bin: access denied`,
    L.restoreFilesCancelled,
    L.restorePathCancelled,
    L.restoreCancelled,
    unknownReason,
  ]);
  expect(toast.success).not.toHaveBeenCalled();
  expect(toast.info).toHaveBeenCalledWith(L.restoreIncomplete);
});

it("localizes cancelled and failed registry import rows", async () => {
  native.restoreSessionByName.mockResolvedValue([
    "restore cancelled before remaining registry imports",
    "registry import failed HKLM\\X: reg import failed",
  ]);
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  await act(async () => { await result.current.runRestore(); });
  expect(result.current.restoreMsgs).toEqual([
    t().restoreCancelled,
    `${t().restoreImportFailed}: HKLM\\X: reg import failed`,
  ]);
});

it("only announces confirmed restore rows as complete", async () => {
  native.restoreSessionByName.mockResolvedValue([
    "restored PATH entry tools",
    "PATH entry already present: present",
    "restored PATH scope: User",
    "PATH scope already matches backup: Machine",
  ]);
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  await act(async () => { await result.current.runRestore(); });
  expect(toast.success).toHaveBeenCalledWith(t().restoreDone);
  expect(result.current.restoreMsgs).toEqual([
    `${t().restoreDone}: tools`,
    `${t().restoreAlreadyPresent}: present`,
    `${t().restoreDone}: User`,
    `${t().restoreAlreadyPresent}: Machine`,
  ]);
});

it("exposes backup loading failures with a retry action instead of the empty vault", async () => {
  native.backupSessions.mockRejectedValueOnce(new Error("failed"));
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  const retry = vi.fn();
  render(<RestorePanel sessions={[]} pick="" setPick={() => {}} busy={false} msgs={[]} loadError={result.current.restoreLoadError} onReload={retry} onRun={() => {}} onDelete={() => {}} onClose={() => {}} />);
  expect(screen.getByRole("alert").textContent).toContain(t().restoreLoadFailed);
  expect(screen.queryByText(t().restoreNoSessions)).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: t().manageReload }));
  expect(retry).toHaveBeenCalledOnce();
});

it("shows capped sizes as one floor marker and catches open failures", async () => {
  native.openPath.mockRejectedValueOnce(new Error("failed"));
  const onError = vi.fn();
  render(<DiskRadarPanel onClose={() => {}} onError={onError} />);
  const size = (await screen.findAllByText((_c, el) =>
      (el?.textContent ?? "").includes(t().diskRadarFloor(formatSize(1), 12345))))[0]!;
  // The floor states how far the bounded walk got — the count is part of the
  // honesty contract, not decoration.
  expect(size.textContent).toContain("12345");
  expect(size.textContent).not.toMatch(/约|~/);
  fireEvent.click(screen.getByRole("button", { name: t().openLocation }));
  await waitFor(() => expect(onError).toHaveBeenCalledOnce());
});

it("rejects old sibling rows while loading and commits navigation only with the response", async () => {
  native.listTopDirSizes.mockResolvedValue([
    { path: "A", name: "A", size_kb: 1, capped: true, scanned: 12345 },
    { path: "B", name: "B", size_kb: 1, capped: false },
  ]);
  let resolveChild!: (value: { rows: unknown[]; omitted: number; capped: boolean }) => void;
  native.listDirChildren.mockImplementationOnce(() => new Promise(resolve => { resolveChild = resolve; }));
  render(<DiskRadarPanel onClose={() => {}} onError={vi.fn()} />);
  const topFloors = await screen.findAllByText((_c, el) =>
    (el?.textContent ?? "").includes(t().diskRadarFloor(formatSize(1), 12345)));
  expect(topFloors.length).toBeGreaterThan(0);
  const drill = ["A","B"].map(path => screen.getByRole("button", { name: t().detailShow + " · " + path }));
  fireEvent.click(drill[0]!);
  fireEvent.click(drill[1]!);
  await waitFor(() => expect(native.listDirChildren).toHaveBeenCalledTimes(1));
  expect(native.listDirChildren).toHaveBeenCalledWith("A", 201);
  expect((drill[1] as HTMLButtonElement).disabled).toBe(true);
  expect(screen.queryByRole("button", { name: t().folderParent })).toBeNull();
  await act(async () => { resolveChild({ rows: [{ path: "A/child", name: "A child", size_kb: 10, capped: false }], omitted: 0, capped: false }); });
  expect(screen.getByText("A child")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: t().folderParent }));
  await waitFor(() => expect(native.listTopDirSizes).toHaveBeenCalledTimes(2));
  expect(native.listDirChildren).toHaveBeenCalledTimes(1);
  const floors = await screen.findAllByText((_c, el) =>
    (el?.textContent ?? "").includes(t().diskRadarFloor(formatSize(1), 12345)));
  expect(floors.length).toBeGreaterThan(0);
});

it("keeps the current parent after a failed drill and disables back while pending", async () => {
  native.listDirChildren.mockResolvedValueOnce({ rows: [{ path: "A/child", name: "A child", size_kb: 1, capped: false }], omitted: 0, capped: false });
  const error = vi.fn();
  render(<DiskRadarPanel onClose={() => {}} onError={error} />);
  const topFloor = (await screen.findAllByText((_c, el) =>
    (el?.textContent ?? "").includes(t().diskRadarFloor(formatSize(1), 12345))))[0]!;
  expect(topFloor).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: t().detailShow }));
  await screen.findByText("A child");
  let reject!: (error: Error) => void;
  native.listDirChildren.mockImplementationOnce(() => new Promise((_, no) => { reject = no; }));
  fireEvent.click(screen.getByRole("button", { name: t().detailShow }));
  const back = screen.getByRole("button", { name: t().folderParent });
  expect((back as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(back);
  expect(native.listTopDirSizes).toHaveBeenCalledTimes(1);
  await waitFor(() => expect(native.listDirChildren).toHaveBeenCalledTimes(2));
  await act(async () => reject(new Error("read failed")));
  expect(error).toHaveBeenCalledTimes(1);
  expect(screen.getByText("A child")).toBeTruthy();
  fireEvent.click(back);
  await waitFor(() => expect(native.listTopDirSizes).toHaveBeenCalledTimes(2));
  expect(native.listDirChildren).toHaveBeenCalledTimes(2);
});

it("keeps a deleted named backup unselected across write notifications and future refreshes", async () => {
  const selected = { name: "selected", size_kb: 1, created_at: "1", sealed: true };
  const other = { ...selected, name: "other" };
  native.backupSessions.mockResolvedValueOnce([other, selected]).mockResolvedValue([other]);
  native.deleteBackupSession.mockImplementationOnce(() =>
    watchPendingWrite("delete_backup_session", Promise.resolve()));
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(selected.name); });
  expect(result.current.restorePick).toBe(selected.name);
  await act(async () => { await result.current.deleteSession(selected.name); });
  expect(result.current.restorePick).toBe("");
  expect(native.backupSessions).toHaveBeenCalledTimes(2);
  await act(async () => { refreshPending(); });
  await act(async () => { await result.current.reloadRestore(); });
  expect(result.current.restorePick).toBe("");
  expect(result.current.sessions).toEqual([other]);
  await act(async () => { await result.current.runRestore(); });
  expect(native.restoreSessionByName).not.toHaveBeenCalled();
  expect(native.previewRestore).not.toHaveBeenCalledWith(other.name, expect.anything());
  act(() => result.current.setRestorePick(other.name));
  expect(result.current.restorePick).toBe(other.name);
});

it("updates the selected backup after deletion and preserves selection when another is deleted", async () => {
  const older = { name: "older-backup", size_kb: 1, created_at: "", sealed: true };
  const newer = { ...older, name: "newer-backup" };
  native.backupSessions.mockResolvedValueOnce([older, newer]);
  native.deleteBackupSession.mockResolvedValue(undefined);
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  native.backupSessions.mockResolvedValueOnce([newer]);
  await act(async () => { await result.current.deleteSession(older.name); });
  expect(native.deleteBackupSession).toHaveBeenCalledWith(older.name, "verified", "preview");
  expect(result.current.restorePick).toBe(newer.name);
  await act(async () => { await result.current.deleteSession("another-backup"); });
  expect(result.current.restorePick).toBe(newer.name);
  native.backupSessions.mockResolvedValueOnce([]);
  await act(async () => { await result.current.deleteSession(newer.name); });
  expect(result.current.restorePick).toBe("");
});

it("refreshes the preview after an interruption and confirms a resumable directory", async () => {
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  const partial = { name: "older-backup", review_version: "partial", files: 1, registry: 0, path_entries: 0,
    existing: 0, resumable: 1, unavailable: 0,
    entries: [{ target: "folder", status: "resumable" }] };
  native.restoreSessionByName.mockImplementationOnce(async () => {
    native.previewRestore.mockResolvedValue(partial);
    return ["restore directory interrupted: folder: fixture"];
  });
  await act(async () => { await result.current.runRestore(); });
  await waitFor(() => expect(result.current.restorePreview?.resumable).toBe(1));
  expect(result.current.restoreMsgs[0]).toContain(t().restoreDirectoryInterrupted);
  native.restoreSessionByName.mockResolvedValueOnce(["restored folder"]);
  await act(async () => { await result.current.runRestore(); });
  expect(requestConfirm).toHaveBeenLastCalledWith(expect.objectContaining({
    message: expect.stringContaining(t().restoreResumable(1)),
  }));
});

it.each(["zh", "en"] as const)("shows separate guidance for restore conflicts and unreadable targets in %s", async lang => {
  setLang(lang);
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  native.restoreSessionByName.mockResolvedValueOnce([
    "restore directory kept conflicts: 3 · folder/a · folder/b · … (+1)",
    "restore could not read targets: 2 · folder/locked · folder/denied",
  ]);
  await act(async () => { await result.current.runRestore(); });
  expect(result.current.restoreMsgs).toEqual([
    t().restoreDirectoryConflicts + ": 3 · folder/a · folder/b · … (+1)",
    t().restoreTargetsUnreadable + ": 2 · folder/locked · folder/denied",
  ]);
  expect(toast.success).not.toHaveBeenCalled();
});

it("preserves backups on deletion cancellation or failure", async () => {
  const error = vi.fn();
  const { result } = renderVisibleRestore(error);
  await act(async () => { await result.current.loadRestore(); });
  vi.mocked(requestConfirm).mockResolvedValueOnce(false);
  await act(async () => { await result.current.deleteSession("older-backup"); });
  expect(native.deleteBackupSession).not.toHaveBeenCalled();
  native.deleteBackupSession.mockRejectedValueOnce("denied");
  await act(async () => { await result.current.deleteSession("older-backup"); });
  expect(error).toHaveBeenCalledOnce();
  expect(result.current.sessions).toHaveLength(1);
  expect(result.current.restorePick).toBe("older-backup");
});

it("reports rejected restore IPC and releases busy state so it can be retried", async () => {
  native.restoreSessionByName.mockRejectedValueOnce("denied");
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  await act(async () => { await result.current.runRestore(); });
  expect(result.current.restoreBusy).toBe(false);
  expect(result.current.restoreMsgs).toHaveLength(1);
  expect(toast.error).toHaveBeenCalledOnce();
  expect(toast.success).not.toHaveBeenCalled();
  native.restoreSessionByName.mockResolvedValueOnce(["restored file"]);
  await act(async () => { await result.current.runRestore(); });
  expect(toast.success).toHaveBeenCalledOnce();
});

it("selects the requested backup by identity and never falls back to the newest session", async () => {
  native.backupSessions.mockResolvedValueOnce([{ name: "newest", size_kb: 1, created_at: "2", sealed: true },
    { name: "requested", size_kb: 1, created_at: "1", sealed: true }]);
  const onError = vi.fn();
  const { result } = renderVisibleRestore(onError);
  await act(async () => { await result.current.loadRestore("requested"); });
  expect(result.current.restorePick).toBe("requested");
  native.backupSessions.mockResolvedValueOnce([{ name: "newest", size_kb: 1, created_at: "2", sealed: true }]);
  await act(async () => { await result.current.loadRestore("missing"); });
  expect(result.current.restorePick).toBe("");
  expect(result.current.restoreLoadError).toBe(t().restoreSessionMissing);
  expect(result.current.openRestore).toBe(true);
  expect(onError).toHaveBeenCalledWith(t().restoreSessionMissing,expect.any(Function));
  const render=onError.mock.calls[0]![1] as ()=>string;
  expect(render()).toBe(t().restoreSessionMissing);
  setLang("en");
  expect(render()).toBe(t().restoreSessionMissing);
});

it("discards an old backup preview after selection changes", async () => {
  native.backupSessions.mockResolvedValueOnce(["older-backup", "newer-backup"].map(name =>
    ({ name, size_kb: 1, created_at: "", sealed: true })));
  let finish!: (preview: unknown) => void;
  native.previewRestore.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  const oldId = native.previewRestore.mock.calls.at(-1)?.[1];
  await act(async () => { result.current.setRestorePick("newer-backup"); });
  expect(oldId).toBeTruthy();
  expect(native.cancelRestorePreview).toHaveBeenCalledWith(oldId);
  expect(native.previewRestore.mock.calls.at(-1)?.[1]).not.toBe(oldId);
  await act(async () => { finish({ name: "older-backup", review_version: "preview", files: 999, entries: [] }); });
  expect(result.current.restorePreview?.name).toBe("newer-backup");
  expect(result.current.previewLoading).toBe(false);
});

it("cancels an unfinished backup preview when the vault closes", async () => {
  let finish!: (preview: unknown) => void;
  native.previewRestore.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  const id = native.previewRestore.mock.calls.at(-1)?.[1];
  expect(id).toBeTruthy();
  await act(async () => { result.current.closeRestore(); });
  expect(native.cancelRestorePreview).toHaveBeenCalledWith(id);
  await act(async () => { finish({ name: "closed", files: 99, entries: [] }); });
  expect(result.current.restorePreview).toBeNull();
  expect(result.current.previewLoading).toBe(false);
});

it("rejects a failed fresh preview before confirmation or any restore write", async () => {
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  native.previewRestore.mockRejectedValueOnce("seal:map_mismatch");
  await act(async () => { await result.current.runRestore(); });
  expect(requestConfirm).not.toHaveBeenCalled();
  expect(native.restoreSessionByName).not.toHaveBeenCalled();
  expect(result.current.restoreBusy).toBe(false);
  expect(result.current.restoreMsgs).toEqual([]);
  expect(toast.error).toHaveBeenCalledOnce();
});

it("retries only the preview after a preview failure", async () => {
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  expect(native.backupSessions).toHaveBeenCalledOnce();
  native.previewRestore.mockRejectedValueOnce("seal:map_mismatch");
  await act(async () => { result.current.retryPreview(); });
  expect(result.current.previewError).toBeTruthy();
  expect(result.current.restorePreview).toBeNull();
  native.previewRestore.mockResolvedValueOnce({ name: "older-backup", review_version: "preview", files: 1, registry: 0, path_entries: 0, existing: 0, unavailable: 0, entries: [] });
  await act(async () => { result.current.retryPreview(); });
  expect(result.current.previewError).toBeNull();
  expect(result.current.restorePreview?.name).toBe("older-backup");
  expect(native.backupSessions).toHaveBeenCalledOnce();
  expect(result.current.restorePick).toBe("older-backup");
});

it("lists unfinished backups without offering them for restore", async () => {
  native.backupSessions.mockResolvedValueOnce([
    { name: "aborted", review_version: "shell", size_kb: 1, created_at: "", sealed: false, status: "unsealed" },
    { name: "good", size_kb: 1, created_at: "", sealed: true },
  ]);
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  expect(result.current.sessions.map(s => s.name)).toEqual(["aborted", "good"]);
  expect(result.current.restorePick).toBe("good");
  await act(async () => { result.current.setRestorePick("aborted"); });
  expect(result.current.restorePick).toBe("good");
  native.backupSessions.mockResolvedValueOnce([]);
  await act(async () => { await result.current.deleteSession("aborted"); });
  expect(native.deleteBackupSession).toHaveBeenCalledWith("aborted", "unsealed", "shell");
});

it.each(["zh", "en"] as const)("shows unavailable backup reasons and only proven actions in %s", lang => {
  setLang(lang);
  const L = t();
  const statuses: BackupSessionStatus[] = ["unsealed", "requires_admin", "missing_metadata", "unknown", "invalid", "legacy"];
  const sessions = statuses.map(status => ({ name: status, status, size_kb: 1, created_at: "", sealed: false }));
  const onDelete = vi.fn();
  render(<RestorePanel sessions={sessions} pick="" setPick={vi.fn()} busy={false} msgs={[]}
    onRun={vi.fn()} onDelete={onDelete} onClose={vi.fn()} />);
  for (const label of [L.restoreSessionUnsealed, L.restoreSessionRequiresAdmin, L.restoreSessionMissingMetadata,
    L.restoreSessionUnknown, L.restoreSessionInvalid, L.restoreSessionLegacy]) {
    expect(screen.getByText(label)).toBeTruthy();
  }
  expect(screen.queryByText(L.restoreNoSessions)).toBeNull();
  expect(screen.queryByRole("radio")).toBeNull();
  expect(screen.queryByRole("button", { name: L.restoreRun })).toBeNull();
  const remove = screen.getByRole("button", { name: `${L.deleteSession}: unsealed · —` });
  fireEvent.click(remove);
  expect(onDelete).toHaveBeenCalledWith("unsealed");
  for (const status of statuses.slice(1)) {
    expect(screen.queryByRole("button", { name: `${L.deleteSession}: ${status} · —` })).toBeNull();
  }
});

it.each(["zh", "en"] as const)("names older npm backups and opens the exact folder without offering restore (%s)", lang => {
  setLang(lang);
  const L = t();
  const name = "1700000000_npm-globals_1";
  const folder = `C:\\ProgramData\\Remova\\Backup\\${name}`;
  const onOpenFolder = vi.fn();
  const onRun = vi.fn();
  render(<RestorePanel sessions={[{ name, folder, status: "missing_metadata", size_kb: null, sealed: false, created_at: "1700000000" }]}
    pick="" setPick={vi.fn()} busy={false} msgs={[]} onRun={onRun} onOpenFolder={onOpenFolder}
    onDelete={vi.fn()} onClose={vi.fn()} />);
  expect(screen.getByRole("heading", { name: new RegExp(L.restoreOtherBackups) })).toBeTruthy();
  expect(screen.getByText(L.restoreSourceNpm)).toBeTruthy();
  expect(screen.queryByText(name)).toBeNull();
  expect(screen.queryByRole("button", { name: L.restoreRun })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: new RegExp(L.restoreOpenFolder) }));
  expect(onOpenFolder).toHaveBeenCalledWith(folder);
  expect(onRun).not.toHaveBeenCalled();
});

it("focuses the next displayed backup after deleting a row", async () => {
  const L = t();
  const a = { name: "backup-a", status: "verified" as const, size_kb: 1, created_at: "1700000000", expires_at_unix: 1700300000, sealed: true };
  const b = { ...a, name: "backup-b", expires_at_unix: 1700400000 };
  const c = { ...a, name: "backup-c", expires_at_unix: 1700500000 };
  const panel = (sessions: typeof a[]) => <RestorePanel sessions={sessions} pick="" setPick={vi.fn()}
    busy={false} msgs={[]} onRun={vi.fn()} onDelete={remove} onClose={vi.fn()} />;
  const remove = vi.fn(() => { view.rerender(panel([b, c])); });
  const view = render(panel([b, a, c]));
  const opener = screen.getByRole("button", { name: name => name.startsWith(L.deleteSession + ": " + a.name + " · ") });
  opener.focus();
  fireEvent.click(opener);
  await waitFor(() => expect(document.activeElement?.closest("[data-backup-session]")?.getAttribute("data-backup-session")).toBe(b.name));
});

it("only exposes removal and size for a pending session after its own preview validates", () => {
  const L = t();
  const name = "pending-backup";
  const props = {
    sessions: [{ name, size_kb: null, created_at: "", sealed: true, status: "pending_verification" as const }],
    pick: name, setPick: vi.fn(), busy: false, msgs: [], onRun: vi.fn(), onDelete: vi.fn(), onClose: vi.fn(),
  };
  const view = render(<RestorePanel {...props} previewLoading />);
  expect(screen.getByRole("radio")).toBeTruthy();
  expect(screen.queryByRole("button", { name: `${L.deleteSession}: ${name} · —` })).toBeNull();
  expect(screen.getByText(L.restoreSessionPending)).toBeTruthy();
  const preview = { name, size_kb: 64, files: 1, registry: 0, path_entries: 0, existing: 0, unavailable: 0, entries: [] };
  view.rerender(<RestorePanel {...props} preview={{ ...preview, name: "another-session" }} />);
  expect(screen.queryByRole("button", { name: `${L.deleteSession}: ${name} · —` })).toBeNull();
  view.rerender(<RestorePanel {...props} preview={preview} />);
  expect(screen.queryByText(L.restoreSessionPending)).toBeNull();
  expect(screen.getByText(/64 KB/i)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: `${L.deleteSession}: ${name} · —` }));
  expect(props.onDelete).toHaveBeenCalledWith(name);
});

it.each(["zh","en"] as const)("confirms a rechecked restore in the current language after leaving %s", async lang => {
  setLang(lang);
  const {result,rerender} = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  const preview = { name:"older-backup", review_version:"preview", files:3, registry:1, path_entries:1, path_scopes:["Machine"],
    existing:1, resumable:1, unavailable:1, entries:[] };
  let resolve!: (value: typeof preview) => void;
  native.previewRestore.mockImplementationOnce(() => new Promise(done => { resolve = done; }));
  vi.mocked(requestConfirm).mockResolvedValueOnce(false);
  let running!: Promise<void>;
  act(() => { running = result.current.runRestore(); });
  expect(native.previewRestore).toHaveBeenLastCalledWith(preview.name, expect.any(String));
  setLang(lang === "zh" ? "en" : "zh");
  rerender();
  await act(async () => { resolve(preview); await running; });
  const labels = t();
  expect(native.restoreSessionByName).not.toHaveBeenCalled();
  expect(requestConfirm).toHaveBeenCalledTimes(1);
  expect(requestConfirm).toHaveBeenCalledWith(expect.objectContaining({
    title: labels.restore, confirmLabel: labels.restoreRun,
    message: [labels.restorePlan(preview.name, 3, 1, 1, false, true), labels.restoreConflict(1),
       labels.restoreResumable(1), labels.restoreUnavailable(1)].join("\n"),
  }));
});

it.each(["zh","en"] as const)("uses current manual recovery instructions after rechecking in %s", async lang => {
  setLang(lang);
  const { result, rerender } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  let release!: () => void;
  native.previewRestore.mockImplementationOnce(() => new Promise(done => { release = () => done({
    name: "older-backup", review_version: "manual", files: 1, registry: 1, path_entries: 0, existing: 0, unavailable: 1,
    manual_file_restore: true, files_need_newer_windows: true, entries: [],
  }); }));
  vi.mocked(requestConfirm).mockResolvedValueOnce(false);
  let running!: Promise<void>;
  act(() => { running = result.current.runRestore(); });
  setLang(lang === "zh" ? "en" : "zh");
  rerender();
  await act(async () => { release(); await running; });
  expect(native.restoreSessionByName).not.toHaveBeenCalled();
  expect(requestConfirm).toHaveBeenCalledWith(expect.objectContaining({
    title: t().restore, confirmLabel: t().restoreRun, message: expect.stringContaining(t().restoreManualFilesOnWindows),
  }));
});

it.each(["zh","en"] as const)("offers only applicable restore details for non-file backups in %s", lang => {
  setLang(lang);
  const props = { sessions: [{ name: "older-backup", size_kb: 1, created_at: "1700000000", sealed: true }],
    pick: "older-backup", setPick: vi.fn(), busy: false, msgs: [], onRun: vi.fn(), onDelete: vi.fn(), onClose: vi.fn() };
  const empty = { name: "older-backup", review_version: "preview", files: 0, registry: 0, path_entries: 0, existing: 0, unavailable: 0, entries: [] };
  for (const preview of [{...empty, registry: 1}, {...empty, path_entries: 1, path_scopes: ["Machine"]},
    {...empty, registry: 1, path_entries: 1, path_scopes: ["User"]}]) {
    const view = render(<RestorePanel {...props} preview={preview} />);
    expect(screen.getByText(t().restorePreviewSummary(0, preview.registry, preview.path_entries))).toBeTruthy();
    expect(screen.getByRole("button", { name: t().restoreRun })).toHaveProperty("disabled", false);
    expect.soft(screen.queryByText(t().restoreTargets)).toBeNull();
    view.unmount();
  }
  expect(props.onRun).not.toHaveBeenCalled();
  expect(props.onDelete).not.toHaveBeenCalled();
});

it("refreshes conflict counts before confirmation and locks duplicate restore requests", async () => {
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  native.previewRestore.mockResolvedValueOnce({ name: "older-backup", review_version: "newer", existing: 2, unavailable: 1, entries: [] });
  native.restoreSessionByName.mockResolvedValueOnce(["restored file"]);
  await act(async () => { await Promise.all([result.current.runRestore(), result.current.runRestore()]); });
  expect(requestConfirm).toHaveBeenCalledWith(expect.objectContaining({
    message: [t().restoreConfirm("older-backup"), t().restoreConflict(2), t().restoreUnavailable(1)].join("\n") }));
  expect(native.restoreSessionByName).toHaveBeenCalledOnce();
});

it.each(["zh", "en"] as const)("preserves distinct restore paths and manual backup locations in %s", lang => {
  setLang(lang);
  const L = t();
  const prefix = "D:\\Sample\\" + "Long directory\\".repeat(12);
  const targets = [prefix + "App  Data\\x", prefix + "App Data\\x", prefix + "App   Data\\x"] as const;
  const props = { sessions: [{ name: "older-backup", size_kb: 1, created_at: "1700000000", sealed: true }],
    pick: "older-backup", setPick: vi.fn(), busy: false, msgs: [], onRun: vi.fn(), onDelete: vi.fn(), onClose: vi.fn() };
  const preview = { name: "older-backup", review_version: "preview", files: 3, registry: 0, path_entries: 0, existing: 1, resumable: 1, unavailable: 0,
    entries: [{ target: targets[1], status: "available" as const }, { target: targets[2], status: "resumable" as const },
      { target: targets[0], status: "existing" as const }] };
  const view = render(<RestorePanel {...props} preview={preview} />);
  const assertPath = (el: Element, expected: string) => {
    expect(el.textContent).toBe(expected);
    expect(getComputedStyle(el).whiteSpace).toBe("pre-wrap");
    expect(getComputedStyle(el).overflowWrap).toBe("anywhere");
    expect(getComputedStyle(el).userSelect).toBe("text");
    expect(el.tagName === "BDI" || getComputedStyle(el).unicodeBidi === "isolate").toBe(true);
  };
  const summary = screen.getByText(L.restoreTargets);
  summary.focus();
  expect(document.activeElement).toBe(summary);
  fireEvent.click(summary);
  expect(summary.closest("details")?.open).toBe(false);
  fireEvent.click(summary);
  expect(summary.closest("details")?.open).toBe(true);
  const rows = screen.getAllByRole("listitem");
  expect(rows.map(row => row.lastElementChild?.textContent))
    .toEqual([L.restoreTargetExisting, L.restoreTargetResumable, L.restoreTargetAvailable]);
  ([0, 2, 1] as const).forEach((index, i) => assertPath(rows[i]!.firstElementChild!, targets[index]));
  const manual = { ...preview, files: 2, existing: 0, resumable: 0, manual_file_restore: true, unavailable: 2,
    entries: targets.slice(0, 2).map((target, i) => ({ target, status: "unverified" as const,
      backup_entry: i ? "files\\App Data\\entry" : "files\\App  Data\\entry" })) };
  view.rerender(<RestorePanel {...props} preview={manual} />);
  const manualRows = screen.getAllByRole("listitem");
  expect(manualRows).toHaveLength(2);
  manual.entries.forEach((entry, i) => {
    const row = manualRows[i]!;
    expect(row.lastElementChild?.textContent).toBe(L.restoreTargetUnverified);
    const path = row.firstElementChild!;
    expect(path.firstChild?.textContent).toBe(entry.target);
    expect(getComputedStyle(path).whiteSpace).toBe("pre-wrap");
    assertPath(path.lastElementChild!, L.restoreBackupEntry(entry.backup_entry));
  });
  expect(screen.getByRole("button", { name: L.restoreRun })).toHaveProperty("disabled", true);
  view.unmount();
  expect(props.onRun).not.toHaveBeenCalled();
  expect(props.onDelete).not.toHaveBeenCalled();
});

it("shows restore target conflicts and missing entries while rejecting stale or failed previews", () => {
  const props = { sessions: [{ name: "older-backup", size_kb: 1, created_at: "1700000000", sealed: true }],
    pick: "older-backup", setPick: vi.fn(), busy: false, msgs: [], onRun: vi.fn(), onDelete: vi.fn(), onClose: vi.fn() };
  const preview = { name: "older-backup", review_version: "preview", files: 201, registry: 1, path_entries: 2, existing: 1, resumable: 1, unavailable: 2,
    entries: [{ target: "available-file", status: "available" as const }, { target: "existing-file", status: "existing" as const },
      { target: "missing-file", status: "missing" as const }, { target: "blocked-file", status: "blocked" as const },
      { target: "interrupted-directory", status: "resumable" as const }] };
  const view = render(<RestorePanel {...props} preview={preview} />);
  expect(screen.getByRole("button", { name: t().restoreRun }).hasAttribute("disabled")).toBe(false);
  expect(screen.getByText(t().restoreConflict(1))).toBeTruthy();
  expect(screen.getByText(t().restoreTargetMissing)).toBeTruthy();
  expect(screen.getByText(t().restorePreviewLimited(5, 201))).toBeTruthy();
  expect(screen.getByText(t().restoreTargetResumable)).toBeTruthy();
  expect(screen.getByText(t().restoreResumable(1))).toBeTruthy();
  expect(screen.getByText(t().restoreUnavailable(2))).toBeTruthy();
  expect(screen.getByText(t().restoreTargets).closest("details")?.open).toBe(true);
  expect(screen.getAllByRole("listitem").map(row => row.firstElementChild?.textContent))
    .toEqual(["missing-file", "blocked-file", "existing-file", "interrupted-directory", "available-file"]);
  view.rerender(<RestorePanel {...props} preview={{ ...preview, name: "other" }} />);
  expect(screen.getByRole("button", { name: t().restoreRun }).hasAttribute("disabled")).toBe(true);
  expect(screen.queryByText("existing-file")).toBeNull();
  view.rerender(<RestorePanel {...props} previewError="failed" />);
  expect(screen.getByRole("alert").textContent).toContain("failed");
  expect(screen.getByRole("button", { name: t().restoreRun }).hasAttribute("disabled")).toBe(true);
  const onRetryPreview = vi.fn();
  view.rerender(<RestorePanel {...props} previewError="failed" onRetryPreview={onRetryPreview} />);
  fireEvent.click(screen.getByRole("button", { name: t().manageReload }));
  expect(onRetryPreview).toHaveBeenCalledOnce();
});

it("does not let an older preview erase a fresh validation failure for the same backup", async () => {
  let finish!: (preview: unknown) => void;
  native.previewRestore.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  native.previewRestore.mockRejectedValueOnce("seal:map_mismatch");
  await act(async () => { await result.current.runRestore(); });
  await act(async () => { finish({ name: "older-backup", review_version: "preview", files: 999, entries: [] }); });
  expect(result.current.restorePreview).toBeNull();
  expect(result.current.previewError).toBeTruthy();
  expect(result.current.previewLoading).toBe(false);
  expect(native.restoreSessionByName).not.toHaveBeenCalled();
});

it("explains manual file recovery and permits independently verified snapshots", () => {
  const props = { sessions: [{ name: "older-backup", size_kb: 1, created_at: "1700000000", sealed: true }],
    pick: "older-backup", setPick: vi.fn(), busy: false, msgs: [], onRun: vi.fn(), onDelete: vi.fn(), onClose: vi.fn() };
  const preview = { name: "older-backup", review_version: "preview", files: 1, registry: 0, path_entries: 0,
    existing: 0, unavailable: 1, manual_file_restore: true,
    entries: [{ target: "folder", status: "unverified" as const }] };
  const view = render(<RestorePanel {...props} preview={preview} />);
  expect(screen.getByText(t().restoreManualFiles)).toBeTruthy();
  expect(screen.getByText(t().restoreTargetUnverified)).toBeTruthy();
  expect(screen.getByRole("button", { name: t().restoreRun })).toHaveProperty("disabled", true);
  view.rerender(<RestorePanel {...props} preview={{ ...preview, registry: 1 }} />);
  expect(screen.getByRole("button", { name: t().restoreRun })).toHaveProperty("disabled", false);
});

it.each(["zh", "en"] as const)("shows older-Windows recovery guidance and the backup location in %s", lang => {
  setLang(lang);
  const folder = "C:\\Backup\\session";
  const onOpenFolder = vi.fn();
  const L = t();
  render(<RestorePanel sessions={[{ name: "older-backup", folder, size_kb: null, created_at: "1700000000", sealed: true }]}
    pick="older-backup" setPick={vi.fn()} busy={false} msgs={[]} onRun={vi.fn()} onDelete={vi.fn()}
    onClose={vi.fn()} onOpenFolder={onOpenFolder}
    preview={{ name: "older-backup", review_version: "preview", files: 1, registry: 0, path_entries: 0, existing: 0, unavailable: 1,
      manual_file_restore: true, files_need_newer_windows: true,
      entries: [{ target: "C:\\Example\\my-file", status: "unverified", backup_entry: "files\\stored-file" }] }} />);
  expect(screen.getByText(L.restoreManualFilesOnWindows)).toBeTruthy();
  expect(screen.getByText(L.restoreBackupEntry("files\\stored-file"))).toBeTruthy();
  expect(screen.getByRole("button", { name: L.restoreRun })).toHaveProperty("disabled", true);
  fireEvent.click(screen.getByRole("button", { name: new RegExp(L.restoreOpenFolder) }));
  expect(onOpenFolder).toHaveBeenCalledWith(folder);
});

it.each(["zh","en"] as const)("identifies PATH scope before confirmation and keeps registry snapshots intact (%s)",async lang=>{
  setLang(lang);
  const preview={name:"older-backup",review_version:"preview",files:0,registry:0,path_entries:1,path_scopes:["Machine"],existing:0,unavailable:0,entries:[]};
  native.previewRestore.mockResolvedValue(preview);
  vi.mocked(requestConfirm).mockResolvedValueOnce(false);
  const {result}=renderVisibleRestore();
  await act(async()=>{await result.current.loadRestore();});
  await act(async()=>{await result.current.runRestore();});
  const first=vi.mocked(requestConfirm).mock.calls.at(-1)![0].message!;
  expect(first).toContain("PATH");
  expect(first).toMatch(lang==="zh"?/系统|全机/:/machine/i);
  expect(first).not.toMatch(/注册表|registry/i);
  expect(native.restoreSessionByName).not.toHaveBeenCalled();
  for (const scopes of [["User"],["User","Machine"],undefined]){
    native.previewRestore.mockResolvedValue({...preview,registry:2,files:1,path_scopes:scopes});
    native.restoreSessionByName.mockResolvedValue(["skipped occupied registry target","skipped existing restore target: C:\\Vault\\session\\value.reg"]);
    await act(async()=>{await result.current.runRestore();});
    const prompt=vi.mocked(requestConfirm).mock.calls.at(-1)![0].message!;
    expect(prompt).toContain("PATH");
    expect(prompt).toMatch(lang==="zh"?/用户/:/user/i);
    if(!scopes || scopes.includes("Machine"))expect(prompt).toMatch(lang==="zh"?/系统|全机/:/machine/i);
    expect(prompt).toMatch(lang==="zh"?/注册表/:/registry/i);
    expect(result.current.restoreMsgs[0]).toMatch(lang==="zh"?/注册表/:/registry/i);
    expect(result.current.restoreMsgs.join(" ")).not.toMatch(/move it|移走/i);
    expect(toast.success).not.toHaveBeenCalled();
  }
});

it("keeps manual recovery guidance in the result after restoring other settings", async () => {
  native.previewRestore.mockResolvedValue({ name: "older-backup", review_version: "preview", files: 1, registry: 0, path_entries: 1,
    existing: 0, unavailable: 1, manual_file_restore: true, files_need_newer_windows: true, entries: [] });
  native.restoreSessionByName.mockResolvedValue([
    "automatic file restore requires newer Windows", "PATH scope already matches backup: user",
  ]);
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  await act(async () => { await result.current.runRestore(); });
  expect(requestConfirm).toHaveBeenCalledWith(expect.objectContaining({ message: expect.stringContaining(t().restoreManualFilesOnWindows) }));
  expect(result.current.restoreMsgs).toContain(t().restoreManualFilesOnWindows);
  expect(result.current.restoreMsgs).toContain(`${t().restoreAlreadyPresent}: user`);
  expect(toast.success).not.toHaveBeenCalled();
});

it("locks selection and deletion during confirmation and releases the lock on cancellation", async () => {
  native.backupSessions.mockResolvedValueOnce(["older-backup", "other"].map(name =>
    ({ name, size_kb: 1, created_at: "", sealed: true })));
  let cancel!: (ok: boolean) => void;
  vi.mocked(requestConfirm).mockImplementationOnce(() => new Promise(resolve => { cancel = resolve; }));
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  let pending!: Promise<void>;
  await act(async () => { pending = result.current.runRestore(); });
  await act(async () => {
    result.current.setRestorePick("other");
    await result.current.deleteSession("older-backup");
  });
  expect(result.current.restorePick).toBe("older-backup");
  expect(native.deleteBackupSession).not.toHaveBeenCalled();
  await act(async () => { cancel(false); await pending; });
  expect(native.restoreSessionByName).not.toHaveBeenCalled();
  expect(result.current.restoreBusy).toBe(false);
  await act(async () => { result.current.setRestorePick("other"); });
  expect(result.current.restorePick).toBe("other");
});

it.each(["zh","en"] as const)("distinguishes unsealed backups from the same source at the same time in %s", lang=>{
  setLang(lang);
  const sessions=["1700000000_Demo","1700000001_Demo"].map(name=>({name,status:"unsealed" as const,
    size_kb:1,created_at:"1700000000",sealed:false}));
  const onDelete=vi.fn();
  render(<RestorePanel sessions={sessions} pick="" setPick={vi.fn()} busy={false} msgs={[]}
    onRun={vi.fn()} onDelete={onDelete} onClose={vi.fn()}/>);
  for (const s of sessions) {
    const button=screen.getByRole("button",{name: name=>name.includes(t().deleteSession)&&name.endsWith(s.name)});
    expect(button.getAttribute("aria-label")).toContain("Demo · ");
  }
  expect(onDelete).not.toHaveBeenCalled();
});

it.each(["zh","en"] as const)("separates manual files from automatic restore consent in %s",async lang=>{
  setLang(lang);
  const { result } = renderVisibleRestore();
  await act(async()=>{await result.current.loadRestore();});
  for (const windows of [false,true]) {
    native.previewRestore.mockResolvedValueOnce({name:"older-backup",review_version:"preview",files:2,registry:1,path_entries:1,
      path_scopes:["User"], existing:0, unavailable:2, manual_file_restore:true, files_need_newer_windows:windows,entries:[]});
    vi.mocked(requestConfirm).mockResolvedValueOnce(false);
    await act(async()=>{await result.current.runRestore();});
    const message=vi.mocked(requestConfirm).mock.calls.at(-1)![0].message!;
    expect(native.restoreSessionByName).not.toHaveBeenCalled();
    expect(message).toContain(windows?t().restoreManualFilesOnWindows:t().restoreManualFiles);
    expect(message).toContain(t().restoreManualCount(2));
    expect.soft(message).toContain(t().restorePlan("older-backup",0,1,1,true,false));
    expect.soft(message).not.toContain(t().restorePlan("older-backup",2,1,1,true,false));
  }
});

it("retranslates a retained restore read without choosing a different backup",async()=>{
  native.backupSessions.mockClear().mockResolvedValueOnce([]);
  const view=renderVisibleRestore();
  await act(async()=>view.result.current.loadRestore("missing"));
  expect(view.result.current.restoreLoadError).toBe(t().restoreSessionMissing);
  setLang("en");
  view.rerender();
  expect.soft(view.result.current.restoreLoadError).toBe(t().restoreSessionMissing);
  expect(view.result.current.restorePick).toBe("");
  expect(native.backupSessions).toHaveBeenCalledOnce();
});

it("binds each whole-session confirmation to the exact preview and never retries a stale write", async () => {
  const name = "older-backup";
  const initial = { name, review_version: "first", member_version: null, files: 0, registry: 1,
    path_entries: 0, existing: 0, unavailable: 0, entries: [] };
  native.previewRestore.mockResolvedValueOnce(initial).mockResolvedValue({ ...initial, review_version: "confirmed" });
  native.restoreSessionByName.mockRejectedValueOnce("restore:changed");
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  await act(async () => { await result.current.runRestore(); });
  expect(native.restoreSessionByName).toHaveBeenCalledExactlyOnceWith(name, expect.any(String), "confirmed");
  expect(toast.error).toHaveBeenCalledWith(t().memberStale);
  native.deleteBackupSession.mockRejectedValueOnce("restore:changed");
  await act(async () => { await result.current.deleteSession(name); });
  expect(native.deleteBackupSession).toHaveBeenCalledExactlyOnceWith(name, "verified", "confirmed");
  expect(result.current.sessions.some(item => item.name === name)).toBe(true);
});

it("refuses missing and mismatched whole-session confirmations before invoking a write", async () => {
  const name = "older-backup";
  native.previewRestore.mockResolvedValue({ name, files: 1, registry: 0, path_entries: 0, entries: [] });
  const { result } = renderVisibleRestore();
  await act(async () => { await result.current.loadRestore(); });
  await act(async () => { await result.current.deleteSession(name); });
  await act(async () => { await result.current.runRestore(); });
  native.previewRestore.mockResolvedValueOnce({ name: "other", review_version: "other" });
  await act(async () => { await result.current.runRestore(); });
  expect(native.restoreSessionByName).not.toHaveBeenCalled();
  expect(native.deleteBackupSession).not.toHaveBeenCalled();
  expect(requestConfirm).not.toHaveBeenCalled();
  expect(toast.error).toHaveBeenCalledWith(t().memberStale);
});

it.each(["zh","en"] as const)("requires a fresh list and confirmation after a changed unfinished backup in %s",async lang=>{
  setLang(lang);
  const row={ name:"aborted",review_version:"first",size_kb:0,created_at:"",sealed:false,status:"unsealed" };
  native.backupSessions.mockResolvedValueOnce([row]).mockRejectedValueOnce("scan:busy").mockResolvedValueOnce([{...row,review_version:"second"}]);
  native.deleteBackupSession.mockRejectedValueOnce(new Error("restore:changed"));
  const {result}=renderVisibleRestore();
  await act(async()=>{await result.current.loadRestore();});
  await act(async()=>{await result.current.deleteSession(row.name);});
  expect(result.current.restoreLoadError).toBeTruthy();
  expect(result.current.restoreLoadError).toBe(t().restoreListChanged);
  expect(result.current.restoreLoadError).not.toContain(t().memberStale);
  await act(async()=>{await result.current.reloadRestore();});
  expect(result.current.restoreLoadError).toBeTruthy();
  await act(async()=>{await result.current.reloadRestore();});
  expect(result.current.restoreLoadError).toBeNull();
  vi.mocked(requestConfirm).mockResolvedValueOnce(false);
  await act(async()=>{await result.current.deleteSession(row.name);});
  expect(native.deleteBackupSession).toHaveBeenCalledTimes(1);
  await act(async()=>{await result.current.deleteSession(row.name);});
  expect(native.deleteBackupSession).toHaveBeenCalledTimes(2);
  expect(native.deleteBackupSession).toHaveBeenLastCalledWith(row.name,"unsealed","second");
  expect(native.restoreSessionByName).not.toHaveBeenCalled();
});

it.each(["zh","en"] as const)("keeps the changed-list refusal after the native write emits its revision in %s",async lang=>{
  setLang(lang);
  const row={name:"unfinished",review_version:"initial",size_kb:0,created_at:"",sealed:false,status:"unsealed"};
  native.backupSessions.mockResolvedValueOnce([row]).mockResolvedValue([{...row,review_version:"replacement"}]);
  native.deleteBackupSession.mockImplementationOnce(()=>watchPendingWrite("delete_backup_session",Promise.reject(new Error("restore:changed"))));
  const {result}=renderVisibleRestore();
  await act(async()=>{await result.current.loadRestore();});
  await act(async()=>{await result.current.deleteSession(row.name);});
  expect(result.current.restoreLoadError).toBe(t().restoreListChanged);
  expect(result.current.sessions).toEqual([]);
  expect(native.backupSessions).toHaveBeenCalledOnce();
  await act(async()=>{await result.current.reloadRestore();});
  expect(result.current.restoreLoadError).toBeNull();
  expect(result.current.sessions[0]?.review_version).toBe("replacement");
  expect(native.deleteBackupSession).toHaveBeenCalledOnce();
});
