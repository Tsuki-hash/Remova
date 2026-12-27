// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { api } from "../lib/api";

afterEach(clearMocks);

it("uses the Tauri channel for the first list and the original response for sizes", async () => {
  const first = { items: [], notes: [], omitted: 0, completeness: {
    status: "complete" as const, roots_scanned: 3, failed_roots: [],
  }};
  const received = vi.fn();
  mockIPC((command, payload) => {
    expect(command).toBe("scan_cli_globals");
    const args = JSON.parse(JSON.stringify(payload));
    expect(args.scanId).toBe(5);
    expect(args.onInventory).toMatch(/^__CHANNEL__:\d+$/);
    const callbacks = (window as unknown as {
      __TAURI_INTERNALS__: {runCallback(id:number, data:unknown):void};
    }).__TAURI_INTERNALS__;
    const id = Number(args.onInventory.split(":")[1]);
    callbacks.runCallback(id, { index: 0, message: first });
    callbacks.runCallback(id, { index: 1, end: true });
    expect(received).toHaveBeenCalledExactlyOnceWith(first);
    return { ...first, notes:["finished"] };
  });
  expect((await api.cliGlobals(5, received)).notes).toEqual(["finished"]);
});
