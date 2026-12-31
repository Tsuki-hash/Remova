import { canSelectCleanup } from "./decision";
import type { Strings } from "../i18n";
import type { CleanupItem, FullCleanupReport } from "../types";

/**
 * The frontend mirror of `fsutil::path_key`: slashes, surrounding quotes,
 * trailing dots/spaces per segment, and casing all resolve to one identity.
 * Used for file size estimates, where overlapping file targets count once.
 */
export const pathKey = (path: string) =>
  path
    .replaceAll("/", "\\")
    .trim()
    .replace(/^"+|"+$/g, "")
    .toLowerCase()
    .replace(/\\+$/, "")
    .split("\\")
    .map(seg => (seg === "." || seg === ".." ? seg : seg.replace(/[. ]+$/, "")))
    .join("\\");

/** One selectable action in the current scan. Keep the server's spelling. */
export function cleanupItemKey(item: Pick<CleanupItem, "kind" | "path"> & { reason?: string }): string {
  if (item.kind === "path" && item.reason?.startsWith("PATH entry (")) return [item.kind,item.path,item.reason].join("\0");
  return `${item.kind}\0${item.path}`;
}

export function chosenItems(items: CleanupItem[], selected: Set<string>) {
  return items.filter(item => canSelectCleanup(item) && selected.has(cleanupItemKey(item)));
}

/** Reconcile a mixed filesystem result against exactly the confirmed scan.
 * Never transfer a partial, missing or ambiguous receipt to another choice. */
export function completedScopeKeys(picked: CleanupItem[], report: FullCleanupReport) {
  const expected = new Set(picked.map(cleanupItemKey));
  const completed = new Set<string>();
  let failed = 0;
  if (expected.size !== picked.length) return null;
  for (const detail of report.item_details) {
    if (detail.kind !== "file" && detail.kind !== "dir") return null;
    const key = cleanupItemKey({kind:detail.kind,path:detail.path});
    if (!expected.delete(key) || detail.disposition) return null;
    if (detail.status === "deleted") completed.add(key);
    else if (detail.status === "failed") failed++;
    else return null;
  }
  return !expected.size && completed.size === report.deleted && failed === report.failed &&
    !report.delayed && !report.skipped ? completed : null;
}

/** Pure estimate behind the scan action bar's size/attention numbers. */
export function summarizeCleanupPlan(items: CleanupItem[], selected: Set<string>) {
  const picked = chosenItems(items, selected);
  return { count: picked.length, ...summarizeScanTotal(picked),
    review: picked.filter(item => item.risk !== "low" || item.confidence !== "confirmed"
      || item.shared || item.user_data || item.user_library).length,
    registry: picked.filter(item => item.kind === "registry").length,
    path: picked.filter(item => item.kind === "path").length };
}

/** Collapse nested directories: an item already inside another picked dir adds no bytes of its own. */
function pickRoots(unique: Map<string, CleanupItem>): [string, CleanupItem][] {
  const directories = new Set([...unique].filter(([, item]) => item.kind === "dir").map(([path]) => path));
  return [...unique].filter(([path]) => {
    for (let end = path.lastIndexOf("\\"); end >= 0; end = path.lastIndexOf("\\", end - 1)) {
      if (directories.has(path.slice(0, end))) return false;
      if (end === 0) break;
    }
    return true;
  });
}

/** the same subtotal over EVERY scan-found row, not just the selected ones. */
export function summarizeScanTotal(items: CleanupItem[]) {
  const unique = new Map<string, CleanupItem>();
  for (const item of items.filter(item => item.kind === "file" || item.kind === "dir")) {
    if (!unique.has(pathKey(item.path))) unique.set(pathKey(item.path), item);
  }
  const roots = pickRoots(unique);
  let knownKb = 0, unknown = 0;
  for (const [, item] of roots) {
    if (item.size_kb != null && Number.isFinite(item.size_kb) && item.size_kb >= 0) knownKb += item.size_kb;
    else unknown++;
  }
  return { knownKb, unknown };
}

export function cleanupKindLabel(item: {kind:string; scope?:string; reason?:string}, L: Strings) {
  if (item.kind === "dir") return L.rvDirectory;
  if (item.kind !== "path") return L.kindLabel(item.kind);
  if (item.scope === "User" || item.reason === "PATH entry (User)") return L.rvScopeUser;
  if (item.scope === "Machine" || item.reason === "PATH entry (Machine)") return L.rvScopeMachine;
  return L.rvScopeUnknown;
}
