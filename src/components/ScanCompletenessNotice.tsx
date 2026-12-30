import type { ScanCoverage } from "../lib/scopedScan";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";

export function ScanCompletenessNotice({ completeness }: { completeness: ScanCoverage }) {
  if (completeness.status === "complete") return null;
  const L = t();
  if (completeness.status === "unknown" && completeness.failed_roots.includes("not_scanned")) return null;
  const roots = completeness.failed_roots.filter(root => root !== "legacy_payload" && root !== "not_scanned");
  const {limit} = completeness;
  const omitted = limit && (limit.source === "orphan" ? L.orphanOmitted(limit.count)
    : limit.source === "firewall" ? L.firewallOmitted(limit.count) : L.scanOmitted(limit.count));
  const rulesOnly = completeness.status === "failed" && roots.length === 1 && roots[0] === "inventory:rules";
  const capOnly = completeness.status === "partial" && !roots.length && !!limit;
  const descriptions = new Map([
    ["inventory:rules", L.inventoryRules],
    ["installations", L.healthRecord],
    ...["HKCU","HKLM32","HKLM64"].map(view=>[view+":installations", L.healthRecord+" · "+view] as const),
    ["orphan:unreadable", L.orphanUnreadable],
    ["orphan:probe_limit", L.orphanProbeLimit],
  ]);
  const detail = roots.length && !rulesOnly ? (
    <ul style={{ margin: "4px 0 0", paddingLeft: 18 }}>
      {roots.map((root, i) => <li key={`${root}-${i}`}>{descriptions.get(root) ?? root}</li>)}
    </ul>
  ) : null;
  const text = completeness.status === "cancelled"
    ? L.scanCompletenessCancelled
    : completeness.status === "failed"
      ? L.scanCompletenessFailed
      : completeness.status === "unknown"
        ? L.scanCompletenessUnknown
        : L.scanCompletenessPartial;
  return (
    // role="note": panels already carry role="status" live regions (progress,
    // scan state) and a second one would break their queries.
    <div role="note" style={{
      ...css.muted,
      fontSize: 12,
      margin: "6px 0",
      padding: "6px 8px",
      borderLeft: "3px solid var(--warn)",
      background: "var(--surface-2)",
    }}>
      {!capOnly && <div>{rulesOnly ? L.inventoryRules : text}</div>}
      {omitted && <div>{omitted}</div>}
      {completeness.roots_scanned > 0 && (
        <div>{L.scanCompletenessRoots(completeness.roots_scanned)}</div>
      )}
      {detail}
    </div>
  );
}
