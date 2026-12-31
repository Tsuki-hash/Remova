import { canSelectCleanup } from "./decision";
import { cleanupItemKey } from "./cleanupPlan";
import type { CleanupItem, OrphanScanResult, ScanCompleteness, ScopedScanResult } from "../types";

export const COMPLETE_SCAN: ScanCompleteness = {
  status: "complete",
  roots_scanned: 0,
  failed_roots: [],
};

/** Older backends remain readable, but their completeness is unknown—not complete. */
export const LEGACY_SCAN: ScanCompleteness = {
  status: "unknown",
  roots_scanned: 0,
  failed_roots: ["legacy_payload"],
};

export function normalizeScan<T>(raw: { items: T[]; omitted?: number; completeness?: ScanCompleteness } | T[] | null | undefined) {
  if (Array.isArray(raw)) return { items: raw, omitted: 0, completeness: LEGACY_SCAN };
  return {
    items: raw?.items ?? [],
    omitted: raw?.omitted ?? 0,
    completeness: raw?.completeness ?? LEGACY_SCAN,
  };
}

export type ScanCoverage = ScanCompleteness & {
  limit?: { count: number; source: "orphan" | "firewall" | "cli" };
};

/** Inventory completeness and the number of candidates actually inspected
 * are independent. Either can prevent a final count or an empty verdict. */
export function scanCoverage(completeness: ScanCompleteness, omitted: number,
  source: NonNullable<ScanCoverage["limit"]>["source"]): ScanCoverage {
  const status = completeness.status === "complete" && (omitted > 0 || completeness.failed_roots.length > 0)
    ? "partial" : completeness.status;
  return { ...completeness, status, ...(omitted > 0 ? {limit:{count:omitted, source}} : {}) };
}

export function normalizeOrphanScan(raw: OrphanScanResult | CleanupItem[] | null | undefined) {
  const { items, omitted, completeness } = normalizeScan<CleanupItem>(raw);
  const coverage = scanCoverage(completeness, omitted, "orphan");
  const approved = !Array.isArray(raw) && raw?.cleanup_allowed === true
    && (coverage.status === "complete" || coverage.status === "partial");
  return {
    items, omitted, completeness: coverage,
    scopeRevision: approved ? raw?.scope_revision : undefined,
    cleanupAllowed: approved,
  };
}

/**
 * Accept the scoped payload and, while the backend field rollout is in flight,
 * a bare item array. The legacy array is explicitly incomplete: crashing is
 * worse, but displaying it as a complete scan would be a false clean result.
 */
export function normalizeScopedScan(raw: ScopedScanResult | CleanupItem[] | null | undefined): ScopedScanResult {
  if (Array.isArray(raw)) return { items: raw, omitted: 0, degraded: ["legacy_payload"] };
  return { items: raw?.items ?? [], omitted: raw?.omitted ?? 0, degraded: raw?.degraded ?? [],
    ...(raw?.unverified !== undefined && { unverified: raw.unverified }),
    ...(raw?.scope_revision !== undefined && { scope_revision: raw.scope_revision }) };
}

export type ScannedGroup = { bucket: string; items: CleanupItem[] };

/** Unknown/missing buckets sort last but still get a named header. */
function bucketRank(bucket: string): number {
  return bucket ? 0 : 1;
}

/**
 * Group rows by backend bucket and sort by measured size descending inside each
 * group. Backend insertion order put a multi-GB browser cache below dozens of
 * KB-sized npm directories, and the panel only shows about seven rows per screen.
 */
export function groupScannedItems(items: CleanupItem[]): ScannedGroup[] {
  const byBucket = new Map<string, CleanupItem[]>();
  for (const it of items) {
    const key = it.bucket ?? "";
    const list = byBucket.get(key);
    if (list) list.push(it);
    else byBucket.set(key, [it]);
  }
  return [...byBucket.entries()]
    .map(([bucket, list]) => ({
      bucket,
      items: [...list].sort((a, b) => (b.size_kb ?? -1) - (a.size_kb ?? -1) || a.path.localeCompare(b.path)),
    }))
    .sort((a, b) => {
      const max = (g: ScannedGroup) => g.items.reduce((m, it) => Math.max(m, it.size_kb ?? -1), -1);
      return bucketRank(a.bucket) - bucketRank(b.bucket) || max(b) - max(a) || a.bucket.localeCompare(b.bucket);
    });
}

/** Resolve before regrouping. A missing field must not turn a failed lookup into a general scan. */
export function resolveLocation(raw: OrphanScanResult | CleanupItem[]) {
  if (Array.isArray(raw) || !raw?.location) return "stale";
  if (raw.location.state !== "located") return raw.location.state;
  const { items, completeness, cleanupAllowed, scopeRevision } = normalizeOrphanScan(raw);
  if (completeness.status !== "complete" || raw.omitted !== 0) return "incomplete";
  const index = raw.location.item_index;
  const item = items[index];
  if (!cleanupAllowed || !Number.isSafeInteger(scopeRevision) || !Number.isSafeInteger(index) ||
      !item || item.kind !== "dir" || !item.path || item.user_library || !canSelectCleanup(item)) return "stale";
  const key = cleanupItemKey(item);
  return items.filter(row => cleanupItemKey(row) === key).length === 1 ? { key } : "stale";
}

/** Only explicit stale errors establish that the source changed. */
export function lookupFailure(error: unknown) {
  const code = error instanceof Error ? error.message : String(error);
  switch (code) {
    case "scan:cancelled": return "cancelled";
    case "scan:busy":
    case "update:busy": return "busy";
    case "inventory:stale":
    case "pending_review:stale": return "stale";
    default: return "incomplete";
  }
}
