import { ToolPageHeader } from "./ToolPage";
import { ToolEmpty } from "./MoreToolCard";
import { confirmVendor } from "../lib/vendorReview";
import { BackButton } from "./ui/BackButton";
import { useCallback, useEffect, useRef, useState } from "react";
import { useRequestSeq } from "../hooks/useRequestSeq";
import { InstalledAppIcon } from "./AppIcon";
import { api } from "../lib/api";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import { formatError } from "../lib/format";
import { pendingRevision, sharePendingRead } from "../lib/pendingSources";
import { installIdentity } from "../lib/batchSelection";
import { backendErrorText, uninstallNeedsRestart } from "../lib/backendText";
import { needsAdminRights, offerElevatedRestart } from "../lib/elevate";
import { notifyUninstall, observeVendor, uninstallFeedback } from "../lib/uninstallFeedback";
import { toast } from "../lib/toast";
import { requestConfirmEx } from "../lib/confirm";
import type { BrokenInstall, InventoryScan } from "../types";
import { normalizeScan } from "../lib/scopedScan";
import { appKey } from "../lib/appKey";
import { ActionResult, actionResults } from "./ActionResult";
import { ScanCompletenessNotice } from "./ScanCompletenessNotice";

/** A record is its registration and its product code. Two registrations can
 * share a product code, so neither alone names the record the user chose. */
const results = actionResults();
const scanBroken = async () => normalizeScan(await api.brokenInstalls());
// Opening a panel may join another initial read. Confirmation, explicit
// reloads and post-write checks always have their own observation window.
const readBroken = sharePendingRead(scanBroken);
const recordKey = (row: BrokenInstall) => `${appKey(row.app)}\0${row.guid}`;
const sameRecord = (a: BrokenInstall, b: BrokenInstall) =>
  recordKey(a) === recordKey(b) && a.app.version === b.app.version &&
  a.app.install_location === b.app.install_location && a.app.publisher === b.app.publisher &&
  a.app.install_date === b.app.install_date;

/**
 * M1 (SOP §9.7): an MSI product whose install directory was deleted by hand
 * keeps its Uninstall record, so Programs & Features can no longer remove it.
 * Detection is read-only; the first action is re-running the vendor uninstaller.
 */
export function BrokenInstallsPanel({
  onClose,
  onError,
  readInventory = api.listApps,
}: {
  readInventory?: () => Promise<import("../types").InstalledAppsSnapshot | undefined>;
  onClose: () => void;
  onError: (msg: string) => void;
}) {
  const L = t();
  const [result, setResult] = useState<InventoryScan<BrokenInstall> | null>(null);
  const rows = result?.items;
  const canRemove = (row: BrokenInstall) => !row.observing && !!row.cleanup?.length &&
    result?.completeness.status === "complete" && !result.completeness.failed_roots.length;
  // A failed load must end the loading state and stay visible. Reporting only
  // through the parent left the panel on "loading" forever.
  const [loadError, setLoadError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [running, setRunning] = useState<string | null>(null);

  const mounted = useRef(false);
  const { next, isCurrent, invalidate } = useRequestSeq();
  const scan = useCallback(async (refresh = true) => {
    if (!mounted.current) return;
    const request = next();
    const current = () => mounted.current && isCurrent(request);
    setBusy(true);
    setLoadError(null);
    try {
      let revision = pendingRevision();
      let inventory = refresh ? await scanBroken() : await readBroken(revision);
      while (current() && revision !== pendingRevision()) {
        revision = pendingRevision();
        inventory = await readBroken(revision);
      }
      if (!current()) return;
      setResult(inventory);
      return inventory;
    } catch (e) {
      if (!current()) return;
      const msg = formatError(e);
      setLoadError(msg);
      setResult(null);
      onError(msg);
    } finally {
      if (current()) setBusy(false);
    }
  }, [onError, next, isCurrent]);

  useEffect(() => {
    mounted.current = true;
    void scan(false);
    return () => { mounted.current = false; invalidate(); };
  }, [scan, invalidate]);

  const rerun = async (row: BrokenInstall) => {
    if (busy || row.observing || !rows) return;
    // The rows on screen may predate a restore of the install directory, and
    // the MSI path runs with /qn — no Windows confirmation appears afterwards.
    // State the app and the silent start, then re-check the record itself.
    // Two records can share a display name; the path and product code say
    // which one this action is for.
    const target = L.brokenInstallsTarget(row.app.install_location, row.guid);
    const { ok } = await requestConfirmEx({
      title: L.brokenInstallsRerun,
      message: L.brokenInstallsRerunConfirm(row.app.name, target),
      confirmLabel: L.brokenInstallsRerun,
      danger: true,
    });
    if (!ok || busy) return;
    const show = results.begin();
    setRunning(recordKey(row));
    setBusy(true);
    try {
      const latest = await scanBroken();
      if (!mounted.current) return;
      setResult(latest);
      // A scan that cannot confirm the record no longer proves the directory is
      // missing, so the entry stays closed until a clean scan says otherwise.
      // The product code alone is not the record: another registration can
      // carry it, and handing that one the confirmed action would run an
      // uninstaller the user never chose. Only the record still listed once.
      const confirmed = latest.items.filter((r) => sameRecord(r, row));
      const candidate = confirmed.length === 1 ? confirmed[0] : undefined;
      const inventory = candidate && !candidate.observing ? await readInventory() : undefined;
      if (!mounted.current) return;
      if (latest.completeness.status !== "complete" || latest.completeness.failed_roots.length ||
          !candidate || inventory?.completeness.status !== "complete" || inventory.completeness.failed_roots.length ||
          inventory.apps.filter(app => appKey(app) === appKey(candidate.app)).length !== 1 ||
          !inventory.apps.some(app => installIdentity(app) === installIdentity(candidate.app))) {
        show(labels => ({subject:row.app.name, message:labels.brokenInstallsRerunStale, error:true,
          detail:labels.brokenInstallsTarget(row.app.install_location, row.guid)}));
        toast.info(L.brokenInstallsRerunStale);
        return;
      }
      const review = await confirmVendor(candidate.app, false);
      if (!review || !mounted.current) return;
      const result = await api.officialUninstall(candidate.app, review);
      const publish = (remains: boolean, resultToShow = result) => show(labels => {
        const result = resultToShow;
        const outcome = uninstallFeedback(result);
        const summary = outcome.kind === "success" ? labels.brokenInstallsRerunOk :
          outcome.detail ? labels.brokenInstallsFailed(outcome.detail) : outcome.message;
        return {
          subject:row.app.name,
          message:[summary, result.review_record_failed && labels.pendingReviewSaveFailed].filter(Boolean).join(" "),
          error:outcome.kind === "error" || result.review_record_failed,
          restart:result.reboot_initiated || uninstallNeedsRestart(result.message) || result.message.startsWith("vendor:"),
          detail:[labels.brokenInstallsTarget(row.app.install_location,row.guid), remains && labels.brokenInstallsStillBroken]
            .filter(Boolean).join("\n"),
        };
      }, resultToShow !== result);
      publish(false);
      notifyUninstall(result);
      observeVendor(candidate.app, result.operation_id, late => {
        if (publish(false, late)) void scan();
      });
      // A new inventory is independent of the vendor outcome. Its failure
      // must not replace a restart warning or turn it into an uninstall error.
      const next = await scan();
      if (uninstallFeedback(result).kind === "error" && !result.reboot_initiated &&
          next?.items.some(r => sameRecord(r,row))) {
        if (publish(true)) toast.info(t().brokenInstallsStillBroken);
      }
    } catch (e) {
      show(labels => ({subject:row.app.name,message:formatError(e),error:true,
        detail:labels.brokenInstallsTarget(row.app.install_location, row.guid)}));
      if (mounted.current) onError(formatError(e));
      // The rows are now older than the last failed read; drop them so no
      // action can start from evidence the backend could not refresh.
      setResult(null);
      setLoadError(formatError(e));
    } finally {
      setRunning(null);
      setBusy(false);
    }
  };

  const remove = async (row: BrokenInstall) => {
    if (busy || !canRemove(row)) return;
    const { ok } = await requestConfirmEx({
      title: L.brokenInstallsRemove,
      message: L.brokenInstallsRemoveConfirm(
        row.app.name,
        L.brokenInstallsTarget(row.app.install_location, row.guid),
      ),
      targets: row.cleanup?.map(key => key.path),
      targetContext: [row.app.source,row.app.version].filter(Boolean).join(" · "),
      confirmLabel: L.brokenInstallsRemove,
      danger: true,
    });
    if (!ok) return;
    const show = results.begin();
    setRunning(recordKey(row));
    setBusy(true);
    try {
      const report = await api.cleanupBrokenInstall(row);
      show(labels => ({
        subject: row.app.name,
        report: {
          ...report,
          failed: report.failed.map(line => line.replace(
            /: (broken:[a-z_]+|inventory:rules|broken install record no longer present)$/,
            (_, reason: string) => " · " + formatError(reason),
          )),
        },
        detail: labels.brokenInstallsTarget(row.app.install_location, row.guid),
      }));
      if (report.failed.length > 0) {
        toast.error(L.brokenInstallsRemovePartial(report.failed.length), {
          detail: report.backup_dir,
        });
      } else {
        toast.success(L.brokenInstallsRemoveOk, { detail: report.backup_dir });
      }
      await scan();
    } catch (e) {
      // Match the raw refusal — formatError would already localize it away.
      const raw = typeof e === "string" ? e : e instanceof Error ? e.message : String(e);
      show(labels => ({ subject:row.app.name, error:true,
        message:needsAdminRights(raw) ? labels.brokenInstallsNeedAdmin : labels.brokenInstallsRemoveFailed(backendErrorText(formatError(e))),
        detail:labels.brokenInstallsTarget(row.app.install_location,row.guid) }));
      if (needsAdminRights(raw)) {
        await offerElevatedRestart(L.brokenInstallsNeedAdmin);
      } else {
        toast.error(L.brokenInstallsRemoveFailed(backendErrorText(formatError(e))));
      }
    } finally {
      setRunning(null);
      setBusy(false);
    }
  };

  return (
    <section style={{ ...css.card, marginBottom: 16, padding: 16, fontSize: 13 }}
      data-scan-state={busy ? "pending" : loadError ? "failed" : result?.completeness.status ?? "unknown"}>
      <ToolPageHeader tool="broken" title={L.brokenInstallsTitle}
        headline={L.introBroken}
        hint={L.introBrokenHint} art="report"
        back={<BackButton onClick={onClose} />}>
        <div style={{ marginLeft: "auto", display: "flex", gap: 8 }}>
          <button style={{ ...css.btnGhost, height: 30 }} disabled={busy} onClick={() => void scan()}>
            {L.manageReload}
          </button>
        </div>
      </ToolPageHeader>
      <ActionResult source={results}/>
      {result && <ScanCompletenessNotice completeness={result.completeness} />}
      {loadError ? (
        <div role="alert" style={{ ...css.muted, padding: "10px 0", color: "var(--danger)" }}>
          {loadError}{" "}
          <button style={{ ...css.btnGhost, height: 26 }} onClick={() => void scan()}>
            {L.manageReload}
          </button>
        </div>
      ) : !rows ? (
        <div role="status" style={{ ...css.muted, padding: "10px 0" }}>{L.loadingGeneric}</div>
      ) : rows.length === 0 ? (
        result.completeness.status === "complete" && <ToolEmpty>{L.brokenInstallsEmpty}</ToolEmpty>
      ) : (
        <div className="tool-results">
          {rows.map((row) => (
            <div
              key={recordKey(row)} className="tool-record"
            >
              <InstalledAppIcon app={row.app} />
              <div className="tool-record-text">
                <div style={{ fontWeight: 600 }}>{row.app.name}</div>
                <div style={{ ...css.muted, fontSize: 11.5 }}>
                  {L.brokenInstallsMissingDir}:{" "}
                  <span style={{ fontFamily: "var(--mono)", overflowWrap: "anywhere" }}>{row.app.install_location}</span>
                </div>
                <details className="remova-tool-row-detail">
                  <summary>{L.brokenInstallsGuid}</summary>
                  <span>{row.guid} · {row.app.source} · {row.app.version}</span>
                </details>
                {row.observing ? <span role="status">{L.batchMonitor}</span> :
                  !canRemove(row) && <span style={css.muted}>{L.brokenOwnerUnverified}</span>}
              </div>
              <div className="remova-tool-actions">
                {/* The visible label is the action; the accessible name also
                    says which record, for same-named products. */}
                <button
                  style={{ ...css.btn, height: 28, fontSize: 12, opacity: busy ? 0.5 : 1 }}
                  disabled={busy || row.observing}
                  aria-label={L.brokenInstallsActionFor(L.brokenInstallsRerun, row.app.name, row.app.install_location, row.guid)}
                  onClick={() => void rerun(row)}
                >
                  {running === recordKey(row) ? L.brokenInstallsRunning : L.brokenInstallsRerun}
                </button>
                <button
                  style={{ ...css.btnGhost, height: 28, color: "var(--danger-text)" }}
                  disabled={busy || !canRemove(row)}
                  aria-label={L.brokenInstallsActionFor(L.brokenInstallsRemove, row.app.name, row.app.install_location, row.guid)}
                  onClick={() => void remove(row)}
                >
                  {L.brokenInstallsRemove}
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
