/** Decision chips & leftover risk buckets — only use data we already have. */
import type { CleanupItem, InstalledApp } from "../types";
import { backendText } from "./backendText";

export type ChipTone = "accent" | "warn" | "muted" | "danger" | "ok";

export type DecisionChip = {
  id: string;
  label: string;
  tone: ChipTone;
  title?: string;
};

/**
 * Build a local date, rejecting components that `Date` would silently roll over
 * (`2025-13-01` is not a date — treating it as 2026-01-01 invents data).
 */
function localDate(year: number, month: number, day: number): Date | null {
  if (year < 1) return null;
  // setFullYear avoids JavaScript treating years 1..99 as 1901..1999.
  const d = new Date(0);
  d.setFullYear(year, month - 1, day);
  d.setHours(0, 0, 0, 0);
  if (d.getFullYear() !== year || d.getMonth() !== month - 1 || d.getDate() !== day) return null;
  return d;
}

/** Same accepted registry formats as apps::format_install_date. */
export function parseInstallDate(raw: string | undefined | null): Date | null {
  const s = (raw || "").trim();
  if (!s) return null;
  const compact = /^(\d{4})(\d{2})(\d{2})$/.exec(s);
  if (compact) return localDate(Number(compact[1]), Number(compact[2]), Number(compact[3]));
  const ymd = /^(\d{4})([-/.])(\d{1,2})\2(\d{1,2})$/.exec(s);
  if (ymd) return localDate(Number(ymd[1]), Number(ymd[3]), Number(ymd[4]));
  const mdy = /^(\d{1,2})([-/.])(\d{1,2})\2(\d{4})$/.exec(s);
  return mdy ? localDate(Number(mdy[4]), Number(mdy[1]), Number(mdy[3])) : null;
}

export function formatInstallDate(raw: string | undefined | null): string {
  const day = parseInstallDate(raw);
  if (!day) return "";
  return [String(day.getFullYear()).padStart(4, "0"), String(day.getMonth()+1).padStart(2, "0"),
    String(day.getDate()).padStart(2, "0")].join("-");
}

/** Use local calendar boundaries, including days on which clocks change. */
export function recentRange(days = 30, now = Date.now()) {
  const today = new Date(now);
  today.setHours(0, 0, 0, 0);
  const first = new Date(today);
  first.setDate(first.getDate() - days + 1);
  const includes = (raw: string | undefined | null) => {
    const date = parseInstallDate(raw);
    return date && date >= first && date <= today ? date.getTime() : null;
  };
  return { first, includes };
}

export function isRecentInstall(raw: string | undefined | null, days = 30, now = Date.now()): boolean {
  return recentRange(days, now).includes(raw) !== null;
}

/** Fact-only health label — never claims leftovers without a scan. */
export function appHealth(
  app: InstalledApp,
  sizeKb: number,
  L: { healthOk: string; healthAttention: string },
): { id: "ok" | "attention"; label: string } {
  const hasCmd = Boolean((app.quiet_uninstall_string || app.uninstall_string || "").trim());
  if (!hasCmd || sizeKb >= 1024 * 1024) return { id: "attention", label: L.healthAttention };
  return { id: "ok", label: L.healthOk };
}

/** Factual cleanup progress from report counters — no marketing 100%. */
export function cleanupProgress(deleted: number, failed: number, skipped: number): {
  handled: number;
  total: number;
  pct: number;
  complete: boolean;
} {
  const total = deleted + failed + skipped;
  const handled = deleted;
  const pct = total === 0 ? 0 : Math.round((handled / total) * 100);
  return { handled, total, pct, complete: failed === 0 && total > 0 };
}

/** 1— chips under the app name; never invent usage we do not track. */
export function decisionChips(
  app: InstalledApp,
  sizeKb: number,
  L: {
    chipLarge: string;
    chipRecent: string;
    chipStore: string;
    chipDesktop: string;
    chipNoUninstall: string;
    chipHasPath: string;
  },
  opts?: { largeKb?: number; recentDays?: number; now?: number; compact?: boolean },
): DecisionChip[] {
  const largeKb = opts?.largeKb ?? 500 * 1024; // 500 MB
  const recentDays = opts?.recentDays ?? 30;
  const now = opts?.now ?? Date.now();
  const compact = opts?.compact ?? false;
  const out: DecisionChip[] = [];
  const hasCmd = Boolean((app.quiet_uninstall_string || app.uninstall_string || "").trim());

  if (!hasCmd) {
    out.push({ id: "no-uninstall", label: L.chipNoUninstall, tone: "warn" });
  }
  if (sizeKb >= largeKb) {
    out.push({
      id: "large",
      label: L.chipLarge,
      tone: "accent",
      title: `${sizeKb} KB`,
    });
  }
 // List rows: at most one high-signal chip —full metadata lives in detail panel.
  if (compact) {
    const priority = ["no-uninstall", "large"] as const;
    for (const id of priority) {
      const hit = out.find((c) => c.id === id);
      if (hit) return [hit];
    }
    return [];
  }
  if (isRecentInstall(app.install_date, recentDays, now)) {
    out.push({
      id: "recent",
      label: L.chipRecent,
      tone: "ok",
      title: formatInstallDate(app.install_date),
    });
  }
  if (out.length < 3) {
    if (app.source === "Store") {
      out.push({ id: "store", label: L.chipStore, tone: "muted" });
    } else if (app.source) {
      out.push({ id: "desktop", label: L.chipDesktop, tone: "muted" });
    }
  }
  if (out.length < 3 && app.install_location?.trim()) {
    out.push({ id: "path", label: L.chipHasPath, tone: "muted", title: app.install_location });
  }
  return out.slice(0, 3);
}

export type LeftoverBucket = {
  id: "safe" | "suggest" | "keep";
  count: number;
};

export type LeftoverSummary = {
  total: number;
  safe: number;
  suggest: number;
  keep: number;
  byKind: { kind: string; count: number }[];
};

/** Only low-risk items with confirmed ownership are eligible for default selection. */
export function scopeBlock(it: CleanupItem) {
  return it.evidence?.find(e => e.code === "scope_blocked")?.label;
}

export function bucketItem(it: CleanupItem): "safe" | "suggest" | "keep" {
  if (defaultSelectable(it)) return "safe";
  if (isKeepItem(it)) return "keep";
  return "suggest";
}

/** Keep bucket predicate (high risk / shared / user data) — single source for UI filters. */
// High risk can require deliberate review. A native keep rule can never
// be overridden by manual selection or by a group action.
export function canSelectCleanup(it: CleanupItem): boolean {
  return !it.shared && !it.service_bound && !it.user_data && !scopeBlock(it);
}

export function isKeepItem(it: CleanupItem): boolean {
  return it.risk === "high" || !canSelectCleanup(it);
}

export type RiskTier = "low" | "medium" | "high";

/** Highest risk among picked items — used to label confirms. */
export function maxRiskOf(items: CleanupItem[]): RiskTier {
  if (items.some((it) => it.risk === "high")) return "high";
  if (items.some((it) => it.risk === "medium")) return "medium";
  return "low";
}

export function riskTierLabel(
  tier: RiskTier,
  L: { riskTierLow: string; riskTierMedium: string; riskTierHigh: string },
): string {
  if (tier === "high") return L.riskTierHigh;
  if (tier === "medium") return L.riskTierMedium;
 // Safe only when nothing is medium/high — callers pass maxRisk so low means low-risk items only.
  return L.riskTierLow;
}

/** Shared cleanup-confirm risk callouts (high / user data / library / shared / suspected). */
export function buildCleanupRiskBits(
  items: CleanupItem[],
  L: {
    riskBitHigh: string;
    riskBitUserData: string;
    riskBitUserLibrary: string;
    riskBitShared: string;
    riskBitSuspected: string;
  },
): string[] {
  const bits: string[] = [];
  if (items.some((it) => it.risk === "high")) bits.push(L.riskBitHigh);
  if (items.some((it) => it.user_data)) bits.push(L.riskBitUserData);
  if (items.some((it) => it.user_library)) bits.push(L.riskBitUserLibrary);
  if (items.some((it) => it.shared)) bits.push(L.riskBitShared);
  // The specialty panels list-but-do-not-preselect this category: anything that
  // is only suspected, or that lives under a shared cache root. Without a bit the
  // confirm reads as if every row had been vetted.
  if (items.some((it) => it.confidence !== "confirmed" || it.shared)) bits.push(L.riskBitSuspected);
  return bits;
}

/** Format risk callouts for a confirm message body (no raw warning glyphs). */
/** Large-install threshold (KB). Single source — checkup tile and "large" filter share it. */
export const LARGE_APP_KB = 500 * 1024;

/** callers must pass localized title. */
export function formatRiskNote(bits: string[], title: string): string {
  return bits.length ? `\n\n${title}\n${bits.join("\n")}` : "";
}

/** Suggest = not default-selectable and not keep. */
export function isSuggestItem(it: CleanupItem): boolean {
  return !defaultSelectable(it) && !isKeepItem(it);
}

/** Single source of truth: should this leftover be pre-checked for cleanup? */
export function defaultSelectable(it: CleanupItem): boolean {
  return (
    it.confidence === "confirmed" &&
    it.risk === "low" &&
    canSelectCleanup(it) &&
    !it.user_library
  );
}

export function summarizeLeftovers(items: CleanupItem[]): LeftoverSummary {
  const byKind = new Map<string, number>();
  let safe = 0;
  let suggest = 0;
  let keep = 0;
  for (const it of items) {
    byKind.set(it.kind, (byKind.get(it.kind) || 0) + 1);
    const b = bucketItem(it);
    if (b === "safe") safe += 1;
    else if (b === "suggest") suggest += 1;
    else keep += 1;
  }
  return {
    total: items.length,
    safe,
    suggest,
    keep,
    byKind: [...byKind.entries()]
      .map(([kind, count]) => ({ kind, count }))
      .sort((a, b) => b.count - a.count),
  };
}

/** Human one-line reason for a leftover row (falls back to backend reason). */
export function leftoverReasonLine(
  it: CleanupItem,
  L: {
    reasonBelongs: string;
    reasonShared: string;
    reasonServiceBound: string;
    reasonHigh: string;
    reasonSuspect: string;
    reasonUserData: string;
    reviewUnknown?: string;
    reasonUserLibrary: string;
  },
): string {
  const blocked = scopeBlock(it);
  if (blocked) return backendText(blocked, "scan");
  if (it.reason === "personal data check incomplete" && L.reviewUnknown) return L.reviewUnknown;
  if (it.user_data) return L.reasonUserData;
  if (it.user_library) return L.reasonUserLibrary;
  if (it.service_bound) return L.reasonServiceBound;
  if (it.shared) return L.reasonShared;
  if (it.risk === "high") return L.reasonHigh;
  if (it.confidence === "confirmed") return L.reasonBelongs;
  return L.reasonSuspect;
}

/** Labels for backend gate skip codes shown in cleanup report details. */
export type GateReasonLabels = {
  reasonUserData: string;
  reasonShared: string;
  reasonServiceBound: string;
  reasonIgnored: string;
  reasonPathProtected: string;
  reasonSafetyGate: string;
  reasonNotAssociated: string;
  reasonPathMissing: string;
  reasonNotInPath: string;
  reasonRebootDelete: string;
};

/** Map policy/executor skip codes to user-facing Chinese/English copy. */
export function gateReasonText(message: string, L: GateReasonLabels): string {
  const raw = message || "";
  const m = raw.toLowerCase();
  if (!m) return message;
  if (m.includes("user_data") || m.includes("user data") || m.includes("sync conflict") || m.includes("sync_conflict")) {
    return L.reasonUserData;
  }
  if (m.includes("shared runtime") || m === "shared") return L.reasonShared;
  if (m.includes("service data directory")) return L.reasonServiceBound;
  if (m.includes("ignored")) return L.reasonIgnored;
  if (m.includes("protected path")) return L.reasonPathProtected;
  if (m.includes("safety gate") || m.includes("failed safety")) return L.reasonSafetyGate;
  if (m.includes("not associated")) return L.reasonNotAssociated;
  if (m.includes("path missing")) return L.reasonPathMissing;
  if (m.includes("not found in path")) return L.reasonNotInPath;
  if (m.includes("reboot delete")) return L.reasonRebootDelete;
 // Common Chinese backend / reason copy (same buckets as the codes above).
  if (raw.includes("用户数据") || raw.includes("用户资料")) return L.reasonUserData;
  if (raw.includes("共享运行") || raw.includes("共享组件") || raw.includes("共享库")) {
    return L.reasonShared;
  }
  if (raw.includes("忽略列表") || raw.includes("已在忽略") || raw.includes("已忽略")) {
    return L.reasonIgnored;
  }
  if (raw.includes("系统 PATH") || raw.includes("PATH 条目") || raw.includes("受保护路径") || raw.includes("受保护的路径")) {
    return L.reasonPathProtected;
  }
  if (raw.includes("安全门") || raw.includes("删除安全")) return L.reasonSafetyGate;
  if (raw.includes("无可靠关联") || raw.includes("未关联") || raw.includes("关联不上")) {
    return L.reasonNotAssociated;
  }
  if (raw.includes("路径不存在") || raw.includes("路径已不存在") || raw.includes("路径缺失")) {
    return L.reasonPathMissing;
  }
  if (raw.includes("PATH 中已不存在") || raw.includes("PATH 已不存在") || raw.includes("不在 PATH")) {
    return L.reasonNotInPath;
  }
  if (raw.includes("重启后删除") || raw.includes("已安排重启") || raw.includes("重启删除")) {
    return L.reasonRebootDelete;
  }
  return backendText(message);
}

/** Last path segment as a human "origin" hint (folder name, not full path). */
export function originLabel(path: string): string {
  const parts = (path || "")
    .replace(/\//g, "\\")
    .split("\\")
    .filter((s) => s && !/^[A-Za-z]:$/.test(s));
  if (parts.length === 0) return path || "-";
  let last = parts[parts.length - 1] ?? path;
 // File path → use parent folder as the origin hint.
  if (parts.length >= 2 && /\.[A-Za-z0-9]{1,12}$/.test(last) && !last.startsWith(".")) {
    last = parts[parts.length - 2] ?? last;
  }
  return last || path || "-";
}

export type OriginGroup = {
  origin: string;
  count: number;
  safe: number;
  suggest: number;
  keep: number;
  items: CleanupItem[];
};

/**
 * Group leftovers by path leaf (suspected software folder).
 * Orphans have no uninstall entry —never invent a product name.
 */
export function groupByOrigin(items: CleanupItem[]): OriginGroup[] {
  const map = new Map<string, CleanupItem[]>();
  for (const it of items) {
    const key = originLabel(it.path).toLowerCase();
    const list = map.get(key);
    if (list) list.push(it);
    else map.set(key, [it]);
  }
  return [...map.values()]
    .map((list) => {
      let safe = 0;
      let suggest = 0;
      let keep = 0;
      for (const it of list) {
        const b = bucketItem(it);
        if (b === "safe") safe += 1;
        else if (b === "suggest") suggest += 1;
        else keep += 1;
      }
      return {
        origin: originLabel(list[0]?.path ?? ""),
        count: list.length,
        safe,
        suggest,
        keep,
        items: list,
      };
    })
    .sort((a, b) => b.count - a.count || a.origin.localeCompare(b.origin));
}

/** Flatten groups back into a stable display order for tables. */
export function flattenOriginGroups(groups: OriginGroup[]): CleanupItem[] {
  return groups.flatMap((g) => g.items);
}
