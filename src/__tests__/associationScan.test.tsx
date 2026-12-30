// @vitest-environment jsdom
import { act, renderHook, render, screen, cleanup } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { InstalledApp, ScanResult } from "../types";
const native = vi.hoisted(() => ({ beginAssociationScan: vi.fn(), cancelAssociationScan: vi.fn(async () => true),
  associationScanProgress: vi.fn(async (): Promise<{ stage: string; found: number } | null> => null), analyze: vi.fn() }));
vi.mock("../lib/api", () => ({ api: native }));
import { useAssociationScan } from "../hooks/useAssociationScan";
import { ScanProgressBar } from "../components/ScanProgressBar";
import { setLang, t } from "../i18n";
afterEach(() => { cleanup(); vi.clearAllMocks(); vi.useRealTimers(); });
const app = { name: "sample" } as InstalledApp;
const complete: ScanResult = { app_name: "sample", items: [] };
describe("association scan cancellation", () => {
  it.each(["declined", "rejected"])("keeps polling and allows retry when cancellation is %s", async outcome => {
    vi.useFakeTimers();
    native.beginAssociationScan.mockResolvedValueOnce(62);
    native.associationScanProgress
      .mockResolvedValueOnce({ stage: "files", found: 1 })
      .mockResolvedValueOnce({ stage: "files", found: 3 });
    if (outcome === "declined") native.cancelAssociationScan.mockResolvedValueOnce(false);
    else native.cancelAssociationScan.mockRejectedValueOnce(new Error("cancel unavailable"));
    let finish!: (scan: ScanResult) => void;
    native.analyze.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    const { result } = renderHook(useAssociationScan);
    let pending!: Promise<ScanResult>;
    await act(async () => { pending = result.current.run(app); });
    expect(result.current.progress?.found).toBe(1);

    await act(async () => {
      const cancelling = result.current.cancel();
      if (outcome === "declined") await cancelling;
      else await expect(cancelling).rejects.toThrow("cancel unavailable");
    });
    expect(result.current.progress?.status).toBe("running");
    await act(async () => { await vi.advanceTimersByTimeAsync(250); });
    expect(result.current.progress?.found).toBe(3);

    const cancelled = expect(pending).rejects.toThrow("scan:cancelled");
    await act(async () => { await result.current.cancel(); finish(complete); await cancelled; });
    expect(result.current.progress?.status).toBe("cancelled");
  });

  it("waits for cancellation acknowledgement and preserves an already committed result", async () => {
    native.beginAssociationScan.mockResolvedValueOnce(61);
    let acknowledge!: (accepted: boolean) => void;
    native.cancelAssociationScan.mockImplementationOnce(() => new Promise(resolve => { acknowledge = resolve; }));
    let finish!: (scan: ScanResult) => void;
    native.analyze.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    const view = renderHook(useAssociationScan);
    let pending!: Promise<ScanResult>;
    let cancelling!: Promise<void>;
    await act(async () => { pending = view.result.current.run(app); });
    await act(async () => { cancelling = view.result.current.cancel(); finish(complete); });
    expect(view.result.current.progress?.status).toBe("stopping");
    await act(async () => { acknowledge(false); await cancelling; expect(await pending).toEqual(complete); });
    expect(view.result.current.progress?.status).toBe("complete");
  });
  it("counts specialty results and rejects late failures after unmount as cancellation", async () => {
    native.beginAssociationScan.mockResolvedValueOnce(51).mockResolvedValueOnce(52);
    const view = renderHook(useAssociationScan);
    const scan = vi.fn(async () => ["a", "b"]);
    await act(async () => { expect(await view.result.current.runItems(scan)).toEqual(["a", "b"]); });
    expect(scan).toHaveBeenCalledWith(51);
    expect(view.result.current.progress?.found).toBe(2);
    let fail!: (error: Error) => void;
    let pending!: Promise<string[]>;
    await act(async () => {
      pending = view.result.current.runItems(() => new Promise<string[]>((_resolve, reject) => { fail = reject; }));
    });
    const rejection = expect(pending).rejects.toThrow("scan:cancelled");
    view.unmount();
    fail(new Error("late native error"));
    await rejection;
    expect(native.cancelAssociationScan).toHaveBeenCalledWith(52);
  });
  it("cancels a pending reservation and never starts its late worker", async () => {
    let reserve!: (id: number) => void;
    native.beginAssociationScan.mockImplementationOnce(() => new Promise<number>(r => { reserve = r; }));
    const { result } = renderHook(useAssociationScan);
    let run!: Promise<ScanResult>;
    await act(async () => { run = result.current.run(app); });
    const rejection = expect(run).rejects.toThrow("scan:cancelled");
    await act(async () => { await result.current.cancel(); reserve(41); await rejection; });
    expect(native.cancelAssociationScan).toHaveBeenCalledWith(41);
    expect(native.analyze).not.toHaveBeenCalled();
    expect(result.current.progress?.status).toBe("cancelled");
  });
  it("rejects cancelled results even if the backend resolves successfully", async () => {
    native.beginAssociationScan.mockResolvedValueOnce(42);
    let finish!: (scan: ScanResult) => void;
    native.analyze.mockImplementationOnce(() => new Promise<ScanResult>(r => { finish = r; }));
    const { result } = renderHook(useAssociationScan);
    let run!: Promise<ScanResult>;
    await act(async () => { run = result.current.run(app); });
    const rejection = expect(run).rejects.toThrow("scan:cancelled");
    await act(async () => { await result.current.cancel(); finish(complete); await rejection; });
    expect(result.current.progress?.status).toBe("cancelled");
    expect(native.cancelAssociationScan).toHaveBeenCalledWith(42);
  });
  it("labels cancellation as incomplete in both languages and never shows a percent", () => {
    for (const lang of ["zh", "en"] as const) {
      setLang(lang);
      render(<ScanProgressBar progress={{ status: "cancelled", stage: "files", found: 0, elapsedMs: 1200 }} onCancel={async () => {}} />);
      expect(screen.getByRole("status").textContent).toBe(t().scanCancelledIncomplete);
      expect(screen.queryByRole("progressbar")).toBeNull();
      cleanup();
    }
    setLang("zh");
    render(<ScanProgressBar progress={{ status: "running", stage: "files", found: 3, elapsedMs: 800 }} onCancel={async () => {}} />);
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(screen.getByText(t().scanFound(3))).toBeTruthy();
  });
  it("fills the meter only with measured work or completed stages", () => {
    const base = { status: "running", stage: "files", found: 20, elapsedMs: 800 } as const;
    const stages = ["preparing", "files", "sizes", "finalizing"];
    const view = render(<ScanProgressBar progress={base} stages={stages} onCancel={async () => {}} />);
    expect(screen.getByRole("progressbar")).toHaveProperty("value", 1);
    view.rerender(<ScanProgressBar progress={{ ...base, stage: "sizing" }} stages={stages} onCancel={async () => {}} />);
    expect(screen.getByRole("progressbar")).toHaveProperty("value", 2);
    view.rerender(<ScanProgressBar progress={{ ...base, stage: "sizes", work: { completed: 8, total: 12, unit: "folders" } }} onCancel={async () => {}} />);
    const bar = screen.getByRole("progressbar");
    expect(bar).toHaveProperty("value", 8);
    expect(bar).toHaveProperty("max", 12);
    expect(bar.getAttribute("aria-valuetext")).toBe(t().scanProgressFolders(8, 12));
  });
  it("ignores old polling and scan results after a newer run completes", async () => {
    native.beginAssociationScan.mockResolvedValueOnce(43).mockResolvedValueOnce(44);
    let oldResult!: (scan: ScanResult) => void;
    let oldProgress!: (p: { stage: string; found: number } | null) => void;
    native.analyze.mockImplementationOnce(() => new Promise<ScanResult>(r => { oldResult = r; }))
      .mockResolvedValueOnce(complete);
    native.associationScanProgress.mockImplementationOnce(() => new Promise(r => { oldProgress = r; }));
    const { result } = renderHook(useAssociationScan);
    let old!: Promise<ScanResult>;
    await act(async () => { old = result.current.run(app); });
    const rejection = expect(old).rejects.toThrow("scan:cancelled");
    await act(async () => { await result.current.run(app); });
    await act(async () => { oldProgress({ stage: "files", found: 99 }); oldResult(complete); await rejection; });
    expect(result.current.progress).toEqual({ status: "complete", stage: "finalizing", found: 0, elapsedMs: expect.any(Number) });
    expect(native.cancelAssociationScan).toHaveBeenCalledWith(43);
  });
  it("freezes elapsed time at the terminal state and renders it in the bar", async () => {
    native.beginAssociationScan.mockResolvedValueOnce(81);
    const view = renderHook(useAssociationScan);
    await act(async () => { await view.result.current.runItems(async () => ["x"]); });
    const p = view.result.current.progress!;
    expect(p.status).toBe("complete");
    expect(p.elapsedMs).toBeGreaterThanOrEqual(0);
    render(<ScanProgressBar progress={{ ...p, status: "cancelled", found: 3, elapsedMs: 65_400 }} onCancel={async () => {}} />);
    expect(screen.getByText(t().scanElapsed("1m05s"))).toBeTruthy();
  });
});

it.each([false,true])("serializes release with cancellation after analysis rejection (%s)",async accepted=>{
  native.beginAssociationScan.mockResolvedValueOnce(88);
  let end!:(ok:boolean)=>void;
  native.cancelAssociationScan.mockImplementationOnce(()=>new Promise(ok=>{end=ok;}));
  let fail!:()=>void;
  native.analyze.mockImplementationOnce(()=>new Promise((_,reject)=>{fail=()=>reject(new Error("read failed"));}));
  const {result}=renderHook(useAssociationScan);
  let run!:Promise<ScanResult>,cancel!:Promise<void>;
  await act(async()=>{run=result.current.run(app);});
  await act(async()=>{cancel=result.current.cancel();});
  const rejected=expect(run).rejects.toThrow("read failed");
  await act(async()=>{fail();await rejected;});
  const calls=native.cancelAssociationScan.mock.calls.length;
  await act(async()=>{end(accepted);await cancel;});
  expect(calls).toBe(1);
  expect(native.cancelAssociationScan).toHaveBeenCalledTimes(accepted?1:2);
  expect(native.cancelAssociationScan).toHaveBeenCalledWith(88);
});
