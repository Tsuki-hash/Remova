import { expect, it } from "vitest";
import { cleanupItemKey, pathKey, summarizeCleanupPlan, summarizeScanTotal } from "../lib/cleanupPlan";
import type { CleanupItem } from "../types";

const item = (path: string, kind: CleanupItem["kind"], size_kb?: number | null): CleanupItem =>
  ({ path, kind, size_kb, risk: "low", confidence: "confirmed", score: 90, reason: "", evidence: [] });

it("estimates only selected file roots without double counting children or registry sizes", () => {
  const items = [item("C:/Tool", "dir", 100), item("c:/tool/child", "file", 40),
    item("C:/Toolbox", "file", 5), item("reg", "registry", 999), item("unselected", "file", 999)];
  expect(summarizeCleanupPlan(items, new Set(items.slice(0, 4).map(cleanupItemKey))))
    .toEqual({ count: 4, knownKb: 105, unknown: 0, review: 0, registry: 1, path: 0 });
});

it("counts all measured files but only includes eligible items in the selected plan", () => {
  const items = [item("zero", "file", 0), item("unknown", "dir"), item("invalid", "file", NaN),
    { ...item("shared", "file", 1), shared: true }, { ...item("user", "file", 2), user_library: true }];
  const plan = summarizeCleanupPlan(items, new Set([...items.map(cleanupItemKey), "stale-selection"]));
  expect(summarizeScanTotal(items)).toMatchObject({ knownKb: 3, unknown: 2 });
  expect(plan).toMatchObject({ count: 4, knownKb: 2, unknown: 2, review: 1 });
  // Deliberate review is allowed for library entries. A hard shared flag
  // excludes the item even if it was present in a stale selection.
  items[3] = { ...items[3]!, shared: false, risk: "medium" };
  expect(summarizeCleanupPlan(items, new Set(items.map(cleanupItemKey))))
    .toMatchObject({ count: 5, knownKb: 3, unknown: 2, review: 2 });
});

// the panel header shows what the scan found in total, because the biggest
// category is usually unchecked by default and "12 MB selected" read as "nothing".
it("scan total is independent of the selection and collapses nested dirs", () => {
  const items = [item("C:/Tool", "dir", 100), item("c:\\tool\\child", "file", 40),
    item("C:/Toolbox", "file", 5), item("reg", "registry", 999), item("hidden", "dir")];
  expect(summarizeScanTotal(items)).toEqual({ knownKb: 105, unknown: 1 });
  expect(summarizeScanTotal([])).toEqual({ knownKb: 0, unknown: 0 });
});

// `count` used exact strings while `knownKb` used a normalized key, so
// one header could report two rows and one row's bytes for the same path.
it("counts actions separately while collapsing equivalent file roots", () => {
  const items = [
    item("C:\\Tool\\", "dir", 100),
    item("\"c:/TOOL.\"", "dir", 100),
    item("C:\\Tool\\child", "file", 40),
  ];
  expect(pathKey("\"C:/Tool.\\\"")).toBe("c:\\tool");
  const plan = summarizeCleanupPlan(items, new Set(items.map(cleanupItemKey)));
  expect(plan.count).toBe(3);
  expect(plan.knownKb).toBe(100);
});
