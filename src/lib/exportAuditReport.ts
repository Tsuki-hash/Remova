import { hasPartialRemoval } from "./reportPrivacy";
import { reportSizes } from "./reportSizes";
import { backupPresent } from "./reportVisibility";
import { detailReason, reportReason, withholdLocation, uninstallStatus } from "./reportPrivacy";
import { auditEvidence } from "./resultReview";
import type { FullCleanupReport } from "../types";
import { hasHistorySaveWarning } from "./cleanupFeedback";

/**
 * Reduce every user-profile prefix to a placeholder. Applied recursively.
 *
 * Covers what the first version missed: the profile segment is matched
 * case-insensitively (`C:\users\Aaron`), UNC shares keep their server but lose
 * the profile name (`\\host\Users\Aaron`), and a relocated profile root
 * (`D:\Profiles\Aaron`) is recognised by its profile-shaped segment.
 */
function profilePattern(profile: string) {
  const normalized = profile.replaceAll("\\", "/").replace(/^\/\/\?\/UNC\//i, "//")
    .replace(/^\/\/\?\//, "").replace(/\/+$/, "");
  const unc = normalized.startsWith("//");
  if (!/^(?:[a-z]:\/[^/]+|\/\/[^/]+\/[^/]+)/i.test(normalized)) return null;
  const separator = String.raw`[\\/]+`;
  const segments = normalized.slice(unc ? 2 : 0).split(/\/+/)
    .map(segment => segment.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  const prefix = unc ? String.raw`(?<![\w./\\-])(?:[\\/]{2}\?[\\/]UNC[\\/]|[\\/]{2})` : String.raw`(?<![\w./\\-])(?:[\\/]{2}\?[\\/])?`;
  return new RegExp(prefix + segments.join(separator) + String.raw`(?=$|[\\/\s"'<>|,;:)}\]])`, "gi");
}

export function redactUserProfiles(input: string, profile?: RegExp | null): string {
  if (profile) input = input.replace(profile, "<user>");
  return input.replace(
    /((?:\\\\\?\\)?(?:[A-Za-z]:[\\/]+|\\\\[^\\/]+[\\/]+)(?:Users|Profiles|Home)[\\/]+)[^\\/]+/gi,
    "$1<user>",
  );
}

function redactDeep(value: unknown, profile: RegExp | null): unknown {
  if (typeof value === "string") return redactUserProfiles(value, profile);
  if (Array.isArray(value)) return value.map(item => redactDeep(item, profile));
  if (value && typeof value === "object") {
    const out: Record<string, unknown> = {};
    for (const [key, v] of Object.entries(value)) {
      out[key] = redactDeep(v, profile);
    }
    return out;
  }
  return value;
}

/** Export options: summary mode keeps counters only; redaction is on by default. */
export type AuditExportOptions = {
  summaryOnly?: boolean;
  capturedAt?: string;
  evidence?: ReturnType<typeof auditEvidence>;
  /** Opt-in: export full user paths. Default (false) redacts to <user>. */
  includeUserPaths?: boolean;
  profileRoot?: string;
};

function redactReport<T>(report: T, profileRoot?: string): T {
  const profile = profileRoot ? profilePattern(profileRoot) : null;
  if (profileRoot && !profile) throw new Error("Invalid Windows profile path for audit export");
  return redactDeep(report, profile) as T;
}

function summarizeReport(report: FullCleanupReport) {
  return {
    dry_run: report.dry_run,
    partial_removal: hasPartialRemoval(report),
    backup_present: backupPresent(report),
    backup_verified: report.backup_verified,
    uninstall_ok: report.uninstall_ok,
    uninstall_status: uninstallStatus(report),
    deleted: report.deleted,
    failed: report.failed,
    skipped: report.skipped,
    delayed: report.delayed,
    processed: report.processed,
    reclaimed_kb: report.reclaimed_kb,
    kept_kb: report.kept_kb,
    size_incomplete: report.size_incomplete,
    delayed_kb: report.delayed_kb,
    aborted: report.aborted,
    reboot_pending: report.reboot_pending,
    reboot_gate_persisted: report.reboot_gate_persisted,
    review_record_failed: report.review_record_failed,
    restore_point_ok: report.restore_point_ok,
    history_save_failed: hasHistorySaveWarning(report),
    error_count: report.errors.length,
  };
}

// Project the same fields for both formats. The path switch never authorizes
// raw diagnostics, credentials, runtime identities or newly observed metadata.
function auditDetails(report: FullCleanupReport, options: AuditExportOptions) {
  const details = {
    ...summarizeReport(report),
    app_name: report.app_name,
    backup_dir: report.backup_dir,
    uninstall_message: reportReason(report.uninstall_message),
    restore_point_msg: reportReason(report.restore_point_msg),
    errors: report.errors.map(reportReason),
    item_details: report.item_details.map(row => ({
      kind: row.kind, scope: row.scope, status: row.status,
      path: withholdLocation(row) ? "<withheld>" : row.path,
      message: detailReason(row),
    })),
  };
  return options.includeUserPaths ? details : redactReport(details, options.profileRoot);
}

/** The exported shape: the report plus export metadata. */
export function buildAuditJson(
  report: FullCleanupReport,
  reviewRounds: number,
  reviewConverged: boolean | null,
  options: AuditExportOptions = {},
  reviewReason?: "insufficient" | "incomplete",
) {
  const summaryOnly = options.summaryOnly === true;
  const verification = options.evidence ?? auditEvidence(report);
  const body = summaryOnly ? summarizeReport(report) : auditDetails(report, options);
  return {
    exported_at: options.capturedAt ?? new Date().toISOString(),
    verification: summaryOnly ? { ...verification, scopes: undefined } : verification,
    kind: "remova-audit-report",
    version: 1,
    /** Verify: SHA-256 of `JSON.stringify(JSON.parse(text).report)` (compact
     * JS serialization, key insertion order). */
    report_sha256_recipe: "SHA-256 of JSON.stringify(JSON.parse(text).report)",
    summary_only: summaryOnly,
    review_rounds: reviewRounds,
    review_converged: reviewConverged,
    review_unavailable_reason: reviewReason,
    report: body,
  };
}

const REVIEW_TEXT = {
  converged: "residue review converged (two complete rounds agree)",
  open: "residue review NOT converged",
  insufficient: "residue review has fewer than two complete rounds",
  incomplete: "a residue review round failed or was cancelled",
} as const;

/**
 * One review line that says *why* a verdict is unavailable. Passing `null`
 * without a reason was the bug: "fewer than two rounds" and "a round failed"
 * read the same, so a failed review looked like an unfinished one.
 */
function reviewLine(
  rounds: number,
  converged: boolean | null,
  reason?: "insufficient" | "incomplete",
): string {
  if (converged === null) {
    const text = reason === "incomplete" ? REVIEW_TEXT.incomplete : REVIEW_TEXT.insufficient;
    return `- Review: ${text} (${rounds} rounds)`;
  }
  return `- Review: ${converged ? REVIEW_TEXT.converged : REVIEW_TEXT.open} (${rounds} rounds)`;
}

const markdownUninstallStatus = {
  observing: "still observing", reboot_required: "reboot required", reboot_initiated: "reboot initiated", unknown: "unknown",
  ok: "ok", failed: "failed", skipped: "skipped", not_run: "not run" };

function markdownInline(value: string) {
  return value.replace(/\r\n|[\r\n\u2028\u2029]/g, " ↵ ")
    .replace(/[\\`#*_~[\]]/g, "\\$&")
    .replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll("|", "&#124;");
}

/** Markdown rendering of the same evidence (per-item rows in full mode). */
export function buildAuditMarkdown(
  report: FullCleanupReport,
  reviewRounds: number,
  reviewConverged: boolean | null,
  options: AuditExportOptions = {},
  reviewReason?: "insufficient" | "incomplete",
): string {
  const summaryOnly = options.summaryOnly === true;
  const r = summaryOnly ? report : auditDetails(report, options);
  const backupStatus = !backupPresent(report) ? "none" : r.backup_verified === true ? "verified" : "unverified";
  const backupLocation = !summaryOnly && r.backup_dir ? ` · ${markdownInline(r.backup_dir)}` : "";
  const review = options.evidence ?? auditEvidence(report);
  const sizes = reportSizes(report, true);
  const head = [
    summaryOnly ? "# Remova audit summary" : `# Remova audit — ${markdownInline(r.app_name)}`,
    "",
    `- Exported: ${options.capturedAt ?? new Date().toISOString()}`,
    `- Uninstall: ${markdownUninstallStatus[uninstallStatus(report)]}${r.dry_run ? " (dry run)" : ""}`,
    `- Deleted: ${r.deleted} · Failed: ${r.failed} · Skipped: ${r.skipped}${r.delayed ? ` · Reboot-delayed: ${r.delayed}` : ""}`,
    ...(sizes ? ["- " + sizes] : []),
    `- Backup: ${backupStatus}${backupLocation}`,
    ...(hasPartialRemoval(report) ? ["- Partial removal. Some files may already be gone. Rescan and check the backup before retrying."] : []),
    ...(hasHistorySaveWarning(report) ? ["- Cleanup history could not be saved."] : []),
    ...(report.reboot_gate_persisted === false ? ["- Restart protection could not be saved."] : []),
    ...(report.review_record_failed ? ["- The follow-up reminder could not be saved."] : []),
    reviewLine(reviewRounds, reviewConverged, reviewReason),
    "- Verification round " + review.round + " · " + review.phase + " · Removed " + review.removed +
      " · Present " + review.present + " · Unknown " + review.unknown + " · " + review.agreement,
    ...(review.registry.before_exit ? ["- Registry results predate the observed uninstaller exit"] : []),
    "- Registry round " + review.registry.round + " · " + review.registry.phase + " · Hits " + (review.registry.hits ?? "?"),
    ...(review.registry.sources ?? []).map(s => "- " + s.root + " · " + s.state + " · " + s.scanned),
    "- New candidates " + (review.rescan.candidates ?? "?") + " · Incomplete sources " + (review.rescan.omitted ?? "?"),
    ...(summaryOnly ? [] : review.scopes.map(s=>"- #" + (s.row+1) + " · " + s.kind + " " + (s.scope ?? "") + " · " + s.result)),
    "",
  ];
  if (summaryOnly) {
    return head.join("\n");
  }
  const rows = (r.item_details || [])
    .map((d) => `| ${[d.scope ? d.kind+" "+d.scope : d.kind, d.status, d.path, d.message].map(markdownInline).join(" | ")} |`)
    .join("\n");
  return [
    ...head,
    "| Kind | Status | Path | Message |",
    "|---|---|---|---|",
    rows,
    "",
  ].join("\n");
}

/** SHA-256 over the exact report payload bytes — the export carries it so a
 * reviewer can re-hash the `report` field and verify nothing was altered. */
async function sha256Hex(text: string): Promise<string> {
  const bytes = new TextEncoder().encode(text);
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(digest))
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}

/** Build and trigger the download (same mechanism as the HTML report). */
export async function downloadAudit(
  report: FullCleanupReport,
  reviewRounds: number,
  reviewConverged: boolean | null,
  format: "json" | "md",
  options: AuditExportOptions = {},
  reviewReason?: "insufficient" | "incomplete",
) {
  const stem = options.summaryOnly ? "summary" :
    (report.app_name || "app").replace(/[\\/:*?"<>|]+/g, "_").replace(/\s+/g, "_");
  if (format === "md") {
    const md = buildAuditMarkdown(report, reviewRounds, reviewConverged, options, reviewReason);
    const blob = new Blob([md], { type: "text/markdown;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `remova-audit-${stem}.md`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
    return;
  }
  const payload = buildAuditJson(report, reviewRounds, reviewConverged, options, reviewReason);
  const json = JSON.stringify(
    { ...payload, report_sha256: await sha256Hex(JSON.stringify(payload.report)) },
    null,
    2,
  );
  const blob = new Blob([json], { type: "application/json;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = `remova-audit-${stem}.json`;
  document.body.appendChild(a);
  a.click();
  a.remove();
  URL.revokeObjectURL(url);
}
