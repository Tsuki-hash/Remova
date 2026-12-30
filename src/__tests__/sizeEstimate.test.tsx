// @vitest-environment jsdom
import "./spaceSession";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useSizeEstimate } from "../hooks/useSizeEstimate";
import { useAppFilter } from "../hooks/useAppFilter";
import { LARGE_APP_KB } from "../lib/decision";
import type { InstalledApp } from "../types";

const native = vi.hoisted(() => ({ beginSizeEstimate: vi.fn(), cancelSizeEstimate: vi.fn(), estimateDirSizeKb: vi.fn() }));
vi.mock("../lib/api", () => ({ api: native }));
type Size = { kb: number; capped: boolean };
let complete: Array<(v: Size) => void>;
const apps = ["A", "B", "C"].map(name => ({ name, estimated_size_kb: 0, install_location: `C:\\${name}` }) as InstalledApp);
beforeEach(() => {
  vi.resetAllMocks(); complete = [];
  native.beginSizeEstimate.mockResolvedValue(undefined);
  native.cancelSizeEstimate.mockResolvedValue(undefined);
  native.estimateDirSizeKb.mockImplementation(() => new Promise<Size>(resolve => complete.push(resolve)));
});
afterEach(cleanup);

it("uses the same trimmed install path for estimating, displaying and filtering sizes", async () => {
  const unpadded = { ...apps[0]! };
  const padded = { ...unpadded, install_location: `  ${unpadded.install_location}  ` };
  const noop = () => {};
  const list = [padded];
  const ignore: string[] = [];
  const kb = LARGE_APP_KB + 16_384;
  native.estimateDirSizeKb.mockResolvedValue({ kb, capped: true });
  const { result } = renderHook(() => {
    const sizes = useSizeEstimate(list, false);
    const { filtered } = useAppFilter({
      apps: list, copilotList: null, deferredQ: "", category: "large", sortCol: null, sortDesc: false,
      sizeOf: sizes.sizeOf, ignorePub: ignore, ignoreName: ignore, setSortCol: noop, setSortDesc: noop,
    });
    return { sizes, filtered };
  });
  await waitFor(() => expect(result.current.filtered).toEqual([padded]));
  expect(native.estimateDirSizeKb).toHaveBeenCalledWith(unpadded.install_location);
  expect(result.current.sizes.sizeOf(padded)).toBe(kb);
  expect(result.current.sizes.formatAppSize(padded)).toMatch(/^>=/);
  expect(result.current.sizes.formatAppSize(padded)).toBe(result.current.sizes.formatAppSize(unpadded));
  expect(result.current.sizes.sizeOf({ ...padded, estimated_size_kb: 99 })).toBe(99);
});

it("changed app version at the same path invalidates a completed estimate", async () => {
  native.estimateDirSizeKb.mockResolvedValue({ kb: 10, capped: false });
  const list = [{ ...apps[0]!, version: "1" }];
  const { result, rerender } = renderHook(({ list }) => useSizeEstimate(list, false), { initialProps: { list } });
  await waitFor(() => expect(result.current.sizeOf(list[0]!)).toBe(10));
  native.estimateDirSizeKb.mockResolvedValue({ kb: 20, capped: false });
  const newer = [{ ...list[0]!, version: "2" }];
  rerender({ list: newer });
  await waitFor(() => expect(result.current.sizeOf(newer[0]!)).toBe(20));
  expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(2);
});

it("explicit reload clears stopped paths and discards older in-flight responses", async () => {
  const list = apps.slice(0, 1);
  const { result, rerender } = renderHook(({ loading }) => useSizeEstimate(list, loading), { initialProps: { loading: false } });
  await waitFor(() => expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(1));
  const old = complete.shift()!;
  await act(async () => result.current.stopSizeEstimate());
  rerender({ loading: true });
  rerender({ loading: false });
  await waitFor(() => expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(2));
  await act(async () => old({ kb: 100, capped: false }));
  expect(result.current.sizeOf(list[0]!)).toBe(0);
  await finishOutstanding();
  await waitFor(() => expect(result.current.sizeOf(list[0]!)).toBe(10));
});
async function finishOutstanding() {
  await act(async () => complete.splice(0).forEach(resolve => resolve({ kb: 10, capped: false })));
}

it("stop remembers queued and in-flight paths when refresh beats responses", async () => {
  const { result, rerender } = renderHook(({ list }) => useSizeEstimate(list, false), { initialProps: { list: apps } });
  await waitFor(() => expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(2));
  await act(async () => result.current.stopSizeEstimate());
  rerender({ list: [...apps] });
  await finishOutstanding();
  expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(2);
  expect(result.current.estimating).toBe(false);
  expect(result.current.sizeOf(apps[0]!)).toBe(0);
});

it("stop remembers queued paths after in-flight responses finish", async () => {
  const { result, rerender } = renderHook(({ list }) => useSizeEstimate(list, false), { initialProps: { list: apps } });
  await waitFor(() => expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(2));
  await act(async () => result.current.stopSizeEstimate());
  await finishOutstanding();
  rerender({ list: [...apps] });
  await act(async () => {});
  expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(2);
});

it("ordinary refresh does not mark abandoned paths as explicitly stopped", async () => {
  const { result, rerender } = renderHook(({ list }) => useSizeEstimate(list, false), { initialProps: { list: apps.slice(0, 1) } });
  await waitFor(() => expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(1));
  rerender({ list: apps.slice(0, 1) });
  await waitFor(() => expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(2));
  await finishOutstanding();
  await waitFor(() => expect(result.current.sizeOf(apps[0]!)).toBe(10));
  rerender({ list: apps.slice(0, 1) });
  expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(2);
});

it("new begin waits for an earlier cancel before estimating a new path", async () => {
  let resolveCancel!: () => void;
  native.cancelSizeEstimate.mockImplementation(() => new Promise<void>(resolve => { resolveCancel = resolve; }));
  const { result, rerender } = renderHook(({ list }) => useSizeEstimate(list, false), { initialProps: { list: apps } });
  await waitFor(() => expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(2));
  let stopping!: Promise<void>;
  act(() => { stopping = result.current.stopSizeEstimate(); });
  await waitFor(() => expect(native.cancelSizeEstimate).toHaveBeenCalledTimes(1));
  const extra = { ...apps[0]!, install_location: "C:\\D" };
  rerender({ list: [...apps, extra] });
  await act(async () => {});
  expect(native.beginSizeEstimate).toHaveBeenCalledTimes(1);
  await act(async () => { resolveCancel(); await stopping; });
  await waitFor(() => expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(3));
  expect(native.estimateDirSizeKb).toHaveBeenLastCalledWith("C:\\D");
  await finishOutstanding();
});

it("a zero-KB success is not frozen into the cache — next refresh retries", async () => {
  native.estimateDirSizeKb.mockImplementation((path: string) =>
    path === "C:\\B" ? Promise.resolve({ kb: 0, capped: false }) : Promise.resolve({ kb: 10, capped: false }),
  );
  const { result, rerender } = renderHook(({ list }) => useSizeEstimate(list, false), { initialProps: { list: apps } });
  await waitFor(() => expect(result.current.estimating).toBe(false));
  expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(3);
  expect(result.current.sizeOf(apps[1]!)).toBe(0);
  rerender({ list: [...apps] });
  await waitFor(() => expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(4));
  expect(native.estimateDirSizeKb).toHaveBeenLastCalledWith("C:\\B");
});

it("update:busy failures are neither cached nor skipped — next refresh retries", async () => {
  let busyFired = false;
  native.estimateDirSizeKb.mockImplementation((path: string) => {
    if (path === "C:\\A" && !busyFired) {
      busyFired = true;
      return Promise.reject(new Error("update:busy"));
    }
    return new Promise<Size>(resolve => complete.push(resolve));
  });
  const { result, rerender } = renderHook(({ list }) => useSizeEstimate(list, false), { initialProps: { list: apps } });
  // Worker A dies on the busy error, worker B hangs on B.
  await waitFor(() => expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(2));
  await finishOutstanding(); // B resolves; worker B continues to C
  await waitFor(() => expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(3));
  await finishOutstanding();
  await waitFor(() => expect(result.current.estimating).toBe(false));
  // The busy path stayed out of the cache (no frozen kb:0) and out of the
  // explicit-stop list, so a later refresh estimates it again.
  expect(result.current.sizeOf(apps[0]!)).toBe(0);
  rerender({ list: [...apps] });
  await waitFor(() => expect(native.estimateDirSizeKb).toHaveBeenLastCalledWith("C:\\A"));
  await act(async () => complete.splice(0).forEach(resolve => resolve({ kb: 7, capped: false })));
  await waitFor(() => expect(result.current.sizeOf(apps[0]!)).toBe(7));
});

it("generic estimate failures are not cached — next refresh retries", async () => {
  let failing = true;
  native.estimateDirSizeKb.mockImplementation((path: string) =>
    path === "C:\\B" && failing
      ? Promise.reject(new Error("io error"))
      : Promise.resolve({ kb: 10, capped: false }),
  );
  const { result, rerender } = renderHook(({ list }) => useSizeEstimate(list, false), { initialProps: { list: apps } });
  await waitFor(() => expect(result.current.estimating).toBe(false));
  expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(3);
  expect(result.current.sizeOf(apps[1]!)).toBe(0);
  failing = false;
  rerender({ list: [...apps] });
  await waitFor(() => expect(native.estimateDirSizeKb).toHaveBeenCalledTimes(4));
  expect(native.estimateDirSizeKb).toHaveBeenLastCalledWith("C:\\B");
  await waitFor(() => expect(result.current.sizeOf(apps[1]!)).toBe(10));
});

// performance fix: `setSizeProgress` used to run once per estimated path, so a 300-app
// list caused ~300 App re-renders during the one phase the user is watching.
// The counter stays exact; only the publish is coalesced.
it("coalesces progress publishes instead of one per path", async () => {
  native.estimateDirSizeKb.mockResolvedValue({ kb: 10, capped: false });
  const list = Array.from({ length: 60 }, (_, i) =>
    ({ ...apps[0]!, name: `N${i}`, install_location: `C:\\N${i}` }));
  let renders = 0;
  const view = renderHook(() => { renders += 1; return useSizeEstimate(list, false); });
  await waitFor(() => expect(view.result.current.estimating).toBe(false));
  // One render per path would be >= 60; the coalesced path is a handful.
  expect(renders).toBeLessThan(20);
  // The counter itself is still exact — only the publishing was throttled.
  expect(view.result.current.sizeProgress).toEqual({ done: 0, total: 0 });
  expect(view.result.current.sizeOf(list[0]!)).toBe(10);
});

it("retires cached sizes until a vendor exit is confirmed",async()=>{
  const {space}=await import("../lib/spaceMeter");
  const list=[apps[0]!];
  const {result,unmount}=renderHook(()=>useSizeEstimate(list,false));
  await waitFor(()=>expect(complete).toHaveLength(1));
  await act(async()=>complete[0]!({kb:1,capped:false}));
  expect(result.current.sizeOf(list[0]!)).toBe(1);
  let finish!:()=>void;
  await act(async()=>{finish=space.write();});
  expect(result.current.sizeOf(list[0]!)).toBe(0);
  await act(async()=>{space.vendorUnconfirmed();finish();});
  unmount();
  const fresh=renderHook(()=>useSizeEstimate(list,false));
  await act(async()=>{const release=space.write();release();});
  expect(complete).toHaveLength(1);
  expect(fresh.result.current.estimating).toBe(false);
  expect(fresh.result.current.sizeOf(list[0]!)).toBe(0);
});
