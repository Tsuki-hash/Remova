// @vitest-environment jsdom
import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { api } from "../lib/api";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

it("requests a new disk reading after all cache outcomes without assuming bytes freed", async () => {
  const changed = vi.fn();
  window.addEventListener("remova:disk-changed", changed);
  try {
    const call = () => api.deleteRegenerableLayouts(["A", "B"], "stamp");
    for (const result of [
      { cleaned: ["A", "B"], skipped: [], reclaimed_kb: 1 },
      { cleaned: ["A"], skipped: [{ path: "B", message: "busy" }], reclaimed_kb: null },
      { cleaned: [], skipped: [{ path: "A", message: "partial" }], reclaimed_kb: null },
    ]) {
      vi.mocked(invoke).mockResolvedValueOnce(result);
      const pending = call();
      expect(changed).not.toHaveBeenCalled();
      expect(await pending).toEqual(result);
      expect(changed).toHaveBeenCalledTimes(1);
      changed.mockClear();
    }
    vi.mocked(invoke).mockRejectedValueOnce("cache:rescan");
    await expect(call()).rejects.toBe("cache:rescan");
    expect(changed).toHaveBeenCalledTimes(1);
    changed.mockClear();
    vi.mocked(invoke).mockResolvedValue(undefined);
    await api.regenerableLayouts();
    await api.manageYarnClassic({ kind: "status" });
    await api.previewRestore("test", "read");
    expect(changed).not.toHaveBeenCalled();
    await api.removeNpmGlobals([]);
    await api.manageYarnClassic({ kind: "discard" });
    await api.deleteBackupSession("test", "verified", "preview");
    await api.migrateCopy(1);
    expect(changed).toHaveBeenCalledTimes(4);
  } finally {
    window.removeEventListener("remova:disk-changed", changed);
  }
});
