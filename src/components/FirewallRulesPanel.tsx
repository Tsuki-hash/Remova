import { ToolPageHeader } from "./ToolPage";
import { ToolEmpty } from "./MoreToolCard";
import { BackButton } from "./ui/BackButton";
import { useCallback, useEffect, useId, useState } from "react";
import { api } from "../lib/api";
import { LocalItemIcon } from "./AppIcon";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import { formatError } from "../lib/format";
import { backendErrorText } from "../lib/backendText";
import { isKnownNonElevated, needsAdminRights, offerElevatedRestart } from "../lib/elevate";
import { toast } from "../lib/toast";
import { requestConfirmEx } from "../lib/confirm";
import { useRequestSeq } from "../hooks/useRequestSeq";
import type { FirewallRule, ItemDetail, ScanCompleteness } from "../types";
import { ScanCompletenessNotice } from "./ScanCompletenessNotice";
import { CleanupResultDetails } from "./CleanupResultDetails";

/**
 * M3 (SOP §8-1): firewall rules whose program file no longer exists. The scan
 * is read-only; deletion re-verifies every value name server-side and exports
 * the registry values to a Safety Vault session first.
 */
export function FirewallRulesPanel({
  onClose,
  onError,
}: {
  onClose: () => void;
  onError: (msg: string) => void;
}) {
  const L = t();
  const [rows, setRows] = useState<FirewallRule[] | null>(null);
  // The last destructive result stays on screen. A 3-second toast was the only
  // record of which rules failed and why; a reload used to erase it.
  const [lastResult, setLastResult] = useState<{
    failed: ItemDetail[];
    removed: string[];
    backupDir: string;
  } | null>(null);
  const [omitted, setOmitted] = useState(0);
  const [completeness, setCompleteness] = useState<ScanCompleteness>({
    status: "unknown",
    roots_scanned: 0,
    failed_roots: ["not_scanned"],
  });
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [removing, setRemoving] = useState(false);
  const { next: nextRemoval, isCurrent: isCurrentRemoval, invalidate: invalidateRemoval } = useRequestSeq();
  const hintId = useId();
  useEffect(() => invalidateRemoval, [invalidateRemoval]);
  // A failed scan ends the loading state and stays visible with a retry; the
  // parent toast alone left this panel showing "loading" indefinitely.
  const [loadError, setLoadError] = useState<string | null>(null);

  const scan = useCallback(async () => {
    setBusy(true);
    setLoadError(null);
    setSelected(new Set());
    setOmitted(0);
    setCompleteness({status:"unknown",roots_scanned:0,failed_roots:[]});
    setRows(null);
    try {
      const result = await api.firewallOrphans();
      setRows(result.rules);
      setOmitted(result.omitted);
      setCompleteness(result.completeness ?? { status: "unknown", roots_scanned: 0, failed_roots: ["legacy_payload"] });
    } catch (e) {
      const msg = formatError(e);
      setLoadError(msg);
      setRows([]);
      onError(msg);
    } finally {
      setBusy(false);
    }
  }, [onError]);

  useEffect(() => {
    void scan();
  }, [scan]);

  const toggle = (name: string, on: boolean) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (on) next.add(name);
      else next.delete(name);
      return next;
    });
  };

  const removeSelected = async () => {
    if (busy || removing || selected.size === 0) return;
    const picked = (rows ?? []).filter(row => selected.has(row.value_name));
    const selections = picked.map(({ value_name, revision }) => ({ value_name, revision }));
    if (!selections.length) return;
    const id = nextRemoval();
    setRemoving(true);
    try {
      const needsRestart = await isKnownNonElevated();
      if (!isCurrentRemoval(id)) return;
      if (needsRestart) {
        await offerElevatedRestart(L.firewallNeedAdmin);
        return;
      }
      const { ok } = await requestConfirmEx({
        title: L.firewallDeleteSelected,
        message: L.firewallDeleteConfirm(selections.length),
        targets: picked.map(row => [
          row.rule_name, row.direction === "Out" ? L.firewallDirectionOut : L.firewallDirectionIn,
          row.action === "Block" ? L.firewallActionBlock : L.firewallActionAllow,
          row.protocol, row.app_path, row.value_name,
        ].filter(Boolean).join(" · ")),
        confirmLabel: L.firewallDeleteSelected,
        danger: true,
      });
      if (!ok || !isCurrentRemoval(id)) return;
      const report = await api.deleteFirewallRules(selections);
      if (isCurrentRemoval(id)) {
        setLastResult({
          failed: report.failed.map(name => ({
            path: name,
            kind: "registry",
            status: "failed",
            message: L.firewallDeletePartial(report.failed.length),
          })),
          removed: report.removed,
          backupDir: report.backup_dir,
        });
      }
      if (report.failed.length > 0) {
        toast.error(L.firewallDeletePartial(report.failed.length), {
          detail: report.backup_dir,
        });
      } else {
        toast.success(L.firewallDeleteOk, { detail: report.backup_dir });
      }
      if (isCurrentRemoval(id)) await scan();
    } catch (e) {
      if (isCurrentRemoval(id) && needsAdminRights(e)) {
        await offerElevatedRestart(L.firewallNeedAdmin);
      } else {
        toast.error(L.firewallDeleteFailed(backendErrorText(formatError(e))));
      }
    } finally {
      if (isCurrentRemoval(id)) setRemoving(false);
    }
  };

  return (
    <section style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }}
      data-scan-state={busy || removing ? "pending" : loadError ? "failed" : completeness.status}>
      <ToolPageHeader tool="firewall" title={L.firewallTitle}
        headline={L.introFirewall}
        hint={<span id={hintId}>{L.firewallHint}</span>} art="report"
        back={<BackButton onClick={onClose} />}>
        <div className="remova-tool-actions">
          <button style={{ ...css.btnGhost, height: 30 }} disabled={busy || removing} onClick={() => void scan()}>
            {L.manageReload}
          </button>
          <button
            style={{ ...css.btnGhost, height: 30 }}
            disabled={busy || removing || (rows?.length ?? 0) === 0}
            onClick={() =>
              setSelected((prev) =>
                prev.size === rows?.length
                  ? new Set()
                  : new Set((rows ?? []).map((r) => r.value_name)),
              )
            }
          >
            {L.orphanSelectAll}
          </button>
          <button
            style={{
              ...css.btn,
              height: 30,
              background: "var(--danger-text)",
              color: "var(--surface)",
              opacity: busy || removing || selected.size === 0 ? 0.5 : 1,
            }}
            disabled={busy || selected.size === 0}
            aria-disabled={removing || undefined}
            aria-describedby={hintId}
            onClick={() => void removeSelected()}
          >
            {L.firewallDeleteSelected} ({selected.size})
          </button>
        </div>
      </ToolPageHeader>
      <ScanCompletenessNotice completeness={completeness} />
      {lastResult && (
        <div style={{ marginTop: 10, padding: 10, border: "1px solid var(--border)", borderRadius: 8 }}>
          <CleanupResultDetails items={lastResult.failed} title={L.cleanupResultTitle} />
          {lastResult.failed.length === 0 && (
            <div style={{ ...css.muted, fontSize: 12 }}>
              {L.firewallDeleteOk}
              {lastResult.backupDir ? ` · ${lastResult.backupDir}` : ""}
            </div>
          )}
          {lastResult.failed.length > 0 && lastResult.backupDir && (
            <div style={{ ...css.muted, fontSize: 12 }}>{lastResult.backupDir}</div>
          )}
        </div>
      )}
      {loadError ? (
        <div role="alert" style={{ ...css.muted, padding: "10px 0", color: "var(--danger)" }}>
          {loadError}{" "}
          <button style={{ ...css.btnGhost, height: 26 }} disabled={busy || removing} onClick={() => void scan()}>
            {L.manageReload}
          </button>
        </div>
      ) : rows === null ? (
        <div role="status" style={{ ...css.muted, padding: "10px 0" }}>{L.loadingGeneric}</div>
      ) : rows.length === 0 ? (
        <ToolEmpty>{completeness.status === "complete" ? L.firewallEmpty : L.scanEmptyNone}</ToolEmpty>
      ) : (
        <div style={{ display: "flex", flexDirection: "column", gap: 8, marginTop: 10 }}>
          {rows.map((row) => (
            <label
              key={row.value_name}
              style={{
                display: "flex",
                gap: 10,
                alignItems: "flex-start",
                padding: "8px 10px",
                borderRadius: 8,
                border: "1px solid var(--border)",
                background: "var(--surface-2)",
                cursor: "pointer",
              }}
            >
              <input
                type="checkbox"
                checked={selected.has(row.value_name)}
                disabled={busy || removing}
                onChange={(e) => toggle(row.value_name, e.target.checked)}
              />
              <LocalItemIcon path={row.app_path} />
              <div style={{ minWidth: 0, flex: 1 }}>
                <div style={{ fontWeight: 600 }}>{row.rule_name}</div>
                <div style={{ ...css.muted, fontSize: 11.5 }}>
                  {L.firewallApp}: <span style={{ fontFamily: "var(--mono)", overflowWrap: "anywhere" }}>{row.app_path}</span>
                </div>
                <div style={{ ...css.muted, fontSize: 11 }}>
                  {row.direction === "Out" ? L.firewallDirectionOut : L.firewallDirectionIn}
                  {" · "}
                  {row.action === "Block" ? L.firewallActionBlock : L.firewallActionAllow}
                  {row.protocol ? ` · ${row.protocol}` : ""}
                </div>
              </div>
            </label>
          ))}
        </div>
      )}
      {omitted > 0 && (
        <div style={{ ...css.muted, marginTop: 6, fontSize: 12 }}>{L.firewallOmitted(omitted)}</div>
      )}
    </section>
  );
}
