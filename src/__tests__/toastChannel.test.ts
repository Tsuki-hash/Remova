import { beforeEach, describe, expect, it } from "vitest";
import { dismissToast, getToasts, toast } from "../lib/toast";

describe("toast channel", () => {
  beforeEach(() => {
    toast.clear();
  });

  it("preserves distinct recovery channels through replacement and transient bursts", () => {
    const a = toast.error("A", {channel:"a", sticky:true});
    const b = toast.error("B", {channel:"b", sticky:true});
    for (let i=0; i<8; i++) toast.info(String(i));
    expect(getToasts().map(item => item.message)).toEqual(["A","B","5","6","7"]);
    toast.error("A2", {channel:"a", sticky:true});
    expect(getToasts().some(item=>item.id===a)).toBe(false);
    expect(getToasts().find(item=>item.id===b)?.message).toBe("B");
    toast.success("done", {channel:"a"});
    expect(getToasts().some(item=>item.message==="A2")).toBe(false);
    dismissToast(b);
    expect(getToasts().some(item=>item.sticky)).toBe(false);
    toast.clear();
    expect(getToasts()).toHaveLength(0);
  });

  it("replaces previous toast in the same channel", () => {
    toast.info("扫描中", { channel: "orphan-scan", sticky: true });
    const first = getToasts();
    expect(first).toHaveLength(1);
    expect(first[0]?.message).toBe("扫描中");
    toast.success("扫描完成", { channel: "orphan-scan" });
    const second = getToasts();
    expect(second).toHaveLength(1);
    expect(second[0]?.message).toBe("扫描完成");
    expect(second[0]?.channel).toBe("orphan-scan");
  });

  it("keeps unrelated channels independent", () => {
    toast.info("A", { channel: "a", sticky: true });
    toast.info("B", { channel: "b", sticky: true });
    expect(getToasts()).toHaveLength(2);
  });

  it("dismiss works", () => {
    const id = toast.info("x", { channel: "c" });
    expect(getToasts()).toHaveLength(1);
    dismissToast(id);
    expect(getToasts()).toHaveLength(0);
  });
});
