import { ToolPageHeader, useToolReload, moveReloadFocus } from "./ToolPage";
import { ToolEmpty } from "./MoreToolCard";
import { BackButton } from "./ui/BackButton";
import { useCallback, useId, useState } from "react";
import { api } from "../lib/api";
import { LocalItemIcon } from "./AppIcon";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import { formatError } from "../lib/format";
import { backendErrorText } from "../lib/backendText";
import { isKnownNonElevated, needsAdminRights, offerElevatedRestart } from "../lib/elevate";
import { toast } from "../lib/toast";
import { requestConfirmEx } from "../lib/confirm";
import { panelSource, usePanelRead } from "../hooks/usePanelRead";
import { panelWrites, usePanelWrites } from "../hooks/usePanelWrites";
import type { ItemDetail, ScanCompleteness } from "../types";
import { scanCoverage } from "../lib/scopedScan";
import { ScanCompletenessNotice } from "./ScanCompletenessNotice";
import { CleanupResultDetails } from "./CleanupResultDetails";
import { actionResults, useActionReceipt } from "./ActionResult";

const firewallWrites = panelWrites<number>();
const firewallResults = actionResults<{
  message: string;
  error: boolean;
  failed?: ItemDetail[];
  backupDir?: string;
}>();

// Native failures use the exact registry value name followed by ": "
// and the diagnostic. A name itself can contain the separator. Never guess
// which rule failed when two submitted names could explain the same line.
function ruleFailure(line: string, names: Set<string>): ItemDetail {
  const raw = { path: line, kind: "registry", status: "failed", message: "" };
  if (names.has(line)) return raw;
  let match = -1;
  for (let pos=line.indexOf(": "); pos>=0; pos=line.indexOf(": ", pos+2)) {
    if (!names.has(line.slice(0,pos))) continue;
    if (match >= 0) return raw;
    match = pos;
  }
  return match < 0 ? raw : {...raw, path:line.slice(0,match), message:line.slice(match+2)};
}

const firewallSource = panelSource(() => api.firewallOrphans());
const unknownScan: ScanCompleteness = {status:"unknown",roots_scanned:0,failed_roots:["legacy_payload"]};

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
  // A scan owns the list, never the outcome of an already dispatched write.
  const lastResult = useActionReceipt(firewallResults)?.(L);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const writes = usePanelWrites(firewallWrites, "firewall");
  const {retire, busy:removing} = writes;
  const clearSelection = useCallback(() => {
    retire();
    setSelected(new Set());
  }, [retire]);
  const {result, loadError, reading: busy, scan, afterWrite} = usePanelRead(firewallSource, onError, {onStart:clearSelection, clearOnStart:true});
  const rows = result?.rules ?? (loadError ? [] : null);
  const completeness = scanCoverage(result?.completeness ?? unknownScan, result?.omitted ?? 0, "firewall");
  const hintId = useId();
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
    const operation = writes.begin();
    if (!operation) return;
    const {signal} = operation;
    let show: ReturnType<typeof firewallResults.begin> | undefined;
    try {
      const needsRestart = await isKnownNonElevated();
      if (signal.aborted) return;
      const prompt = t();
      if (needsRestart) {
        await offerElevatedRestart(prompt.firewallNeedAdmin, signal);
        return;
      }
      const { ok } = await requestConfirmEx({
        signal,
        title: prompt.firewallDeleteSelected,
        message: prompt.firewallDeleteConfirm(selections.length),
        targets: picked.map(row => [
          row.rule_name, row.direction === "Out" ? prompt.firewallDirectionOut : prompt.firewallDirectionIn,
          row.action === "Block" ? prompt.firewallActionBlock : prompt.firewallActionAllow,
          row.protocol, row.app_path, row.value_name,
        ].filter(Boolean).join(" · ")),
        confirmLabel: prompt.firewallDeleteSelected,
        danger: true,
      });
      if (!ok || !operation.dispatch(selections.length)) return;
      firewallResults.show(null);
      show = firewallResults.begin();
      const report = await api.deleteFirewallRules(selections);
      const outcome = t();
      const names = new Set(selections.map(selection => selection.value_name));
      const failed = report.failed.map(line => ruleFailure(line, names));
      show(labels => ({
        message: failed.length ? labels.firewallDeletePartial(failed.length) : labels.firewallDeleteOk,
        error: failed.length > 0, failed, backupDir: report.backup_dir,
      }));
      if (report.failed.length > 0) {
        toast.error(outcome.firewallDeletePartial(report.failed.length), {
          detail: report.backup_dir,
        });
      } else {
        toast.success(outcome.firewallDeleteOk, { detail: report.backup_dir });
      }
      afterWrite();
    } catch (e) {
      if (!show && signal.aborted) return;
      show?.(labels => ({
        error: true,
        message: needsAdminRights(e) ? labels.firewallNeedAdmin : labels.firewallDeleteFailed(backendErrorText(formatError(e))),
      }));
      if (!signal.aborted && needsAdminRights(e)) {
        await offerElevatedRestart(t().firewallNeedAdmin, signal);
      } else {
        toast.error(needsAdminRights(e) ? t().firewallNeedAdmin : t().firewallDeleteFailed(backendErrorText(formatError(e))));
      }
    } finally {
      operation.finish();
    }
  };

  const { heading, reload } = useToolReload(scan);
  return (
    <section style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }}
      data-scan-state={busy || removing ? "pending" : loadError ? "failed" : completeness.status}>
      <ToolPageHeader titleRef={heading} tool="firewall" title={L.firewallTitle}
        headline={L.introFirewall}
        hint={<span id={hintId}>{L.firewallHint}</span>} art="report"
        back={<BackButton onClick={onClose} />}>
        <div className="remova-tool-actions">
          <button style={{ ...css.btnGhost, height: 30 }} disabled={busy || removing} onClick={reload}>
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
      {result && <ScanCompletenessNotice completeness={completeness} />}
      {writes.progress !== null && <div role="status" style={css.muted}>{L.firewallDeleting(writes.progress)}</div>}
      {lastResult && (
        <div style={{ marginTop: 10, padding: 10, border: "1px solid var(--border)", borderRadius: 8 }}>
          <div role={lastResult.error ? "alert" : "status"}>
            {lastResult.message}
          </div>
          {lastResult.failed && lastResult.failed.length > 0 && (
            <CleanupResultDetails owner={lastResult.failed} title={L.cleanupResultTitle} items={lastResult.failed} />
          )}
          {lastResult.backupDir && <div style={{ ...css.muted, fontSize: 12 }}>{lastResult.backupDir}</div>}
          <button type="button" style={css.btnGhost} onClick={event => { moveReloadFocus(event, heading.current); firewallResults.show(null); }}>{L.actionDismiss}</button>
        </div>
      )}
      {loadError ? (
        <div role="alert" style={{ ...css.muted, padding: "10px 0", color: "var(--danger)" }}>
          {loadError}{" "}
          <button style={{ ...css.btnGhost, height: 26 }} disabled={busy || removing} onClick={reload}>
            {L.manageReload}
          </button>
        </div>
      ) : rows === null ? (
        <div role="status" style={{ ...css.muted, padding: "10px 0" }}>{L.loadingGeneric}</div>
      ) : rows.length === 0 ? (
        completeness.status === "complete" && <ToolEmpty>{L.firewallEmpty}</ToolEmpty>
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
    </section>
  );
}
