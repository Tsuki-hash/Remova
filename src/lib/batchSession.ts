import type { BatchItemResult } from "../components/BatchPanels";
import type { InstalledApp, FullCleanupReport, OfficialUninstallResult } from "../types";
import { t } from "../i18n";
import { api, type BatchPreflight, type BatchCheck } from "./api";
import { appKey } from "./appKey";
import { installIdentity } from "./batchSelection";
import { uninstallNeedsRestart } from "./backendText";
import { sourceLabel, prettyAppName } from "./format";
import { captureConfirmIdle, getConfirmChecked, requestConfirmEx } from "./confirm";
import { unavailable } from "./cleanupObservation";
import { observedReport } from "./uninstallFeedback";
import { beginReview, retainObservedReview } from "./resultReview";
import { batchDetail, classifyOutcome, saveWarnings, vendorDetail } from "./batchOutcome";
import { toast } from "./toast";
import { branch, exportFirst } from "./saveCopy";

export type Intent = "new" | "retry" | "resume";
export type Session = {
  id: number;
  account: string;
  rows: BatchItemResult[];
  backup: boolean;
  stop: boolean;
};

/** A pre-write abort must not obscure an earlier, verifiable operation. */
export function lastExecution(row: BatchItemResult) {
  const report = row.report;
  return report && (!report.aborted || report.deleted || report.delayed || report.uninstall_ok)
    ? report : row.previous;
}

export function targetLabel(app: InstalledApp) {
  return [prettyAppName(app.name, app.source), app.version, sourceLabel(app.source, t()),
    app.install_location, app.registry_key.split("\\").at(-1)]
    .filter(Boolean).join(" · ").replace(/[\r\n\t\u2028\u2029]/g, " ");
}

export function eligible(r: BatchItemResult, intent: Intent) {
  if (r.readOnly) return false;
  if (intent === "new") return true;
  if (intent === "resume") return r.status === "not_run" && !r.dispatched && !r.operationId && !r.officialDone && r.uninstallReview === undefined;
  return r.status === "failed" && (!r.officialDone || r.uninstallReview !== undefined);
}

export function candidates(rows: BatchItemResult[], intent: Intent) {
  const seen = new Set<string>();
  return rows.flatMap(row => {
    if (!row.app || !eligible(row, intent)) return [];
    const id = installIdentity(row.app);
    if (seen.has(id)) return [];
    seen.add(id);
    return [{ app: row.app, stamp: row.stamp, receipt: intent === "retry" ? row.uninstallReview : undefined }];
  });
}

type Target = { app: InstalledApp; stamp?: string; receipt?: number };
export type BatchRestriction = Exclude<BatchCheck,"ready"> | "installed" | "excluded";

type Exclusion = {app:InstalledApp; reason:BatchRestriction};
export function restrictionText(reason: BatchRestriction) {
  const L = t();
  switch (reason) {
    case "unverified": return L.uninstallReviewUnverified;
    case "expired": return L.uninstallReviewExpired;
    case "installed": return L.uninstallReviewInstalled;
    case "reviewed": return L.batchResidualOnly;
    case "ignored": return L.backendAppIgnored;
    case "excluded": return L.batchExcluded;
    default: return L.batchItemChanged;
  }
}

/** The decision belongs to a specific installation. Keep its identity
 * attached to both reports for visibility checks, even on skipped rows. */
export function applyExclusions(rows: BatchItemResult[], excluded: Exclusion[], attempt?: number, intent: Intent = "new") {
  if (!excluded.length) return rows;
  const byApp = new Map(excluded.map(x=>[installIdentity(x.app),x.reason]));
  return rows.map((row): BatchItemResult => {
    const reason = row.app && byApp.get(installIdentity(row.app));
    if (!reason || (attempt !== undefined && (row.attempt ?? 0) > attempt)) return row;
    // Removing one item edits only this queue. A child attempt must not
    // consume the earlier receipt or change an unstarted row's eligibility.
    if (reason === "excluded") {
      if (intent !== "new") return row;
      return {...row,status:"skipped",skipReason:"excluded",detail:"",explanation:undefined,attempt};
    }
    const update = {restriction:reason, detail:restrictionText(reason), attempt:attempt ?? row.attempt};
    if (reason === "unverified" && row.uninstallReview !== undefined) return {...row,...update};
    return {...row,...update,status:"skipped",skipReason:"protected",
      readOnly:true,uninstallReview:undefined};
  });
}

export function checkedList(targets: Target[], check: BatchPreflight, account?: string) {
  if (!check.account || !check.rules || check.states.length !== targets.length || check.stamps?.length !== targets.length || (account && check.account !== account))
    throw new Error("batch:state");
  const accepted: Target[] = [];
  const excluded: Exclusion[] = [];
  targets.forEach((target, index) => {
    const stamp = check.stamps[index] ?? undefined;
    const changed = target.receipt === undefined && (!stamp || (target.stamp && target.stamp !== stamp));
    const state = changed && check.states[index] === "ready" ? "changed" : check.states[index]!;
    if (state === "ready") accepted.push({ ...target, stamp });
    else excluded.push({app:target.app,reason:state});
  });
  return { accepted, excluded, account: check.account, rules: check.rules };
}

/** Child attempts never replace unrelated rows. An unstarted retry still belongs
 * to the failed group, even if a previous retry stopped the new queue early. */
export function mergeAttempt(original: BatchItemResult[], queue: InstalledApp[], rows: BatchItemResult[], attempt: number) {
  const updates = new Map(queue.map((app, index) => [installIdentity(app), { app, row: rows[index] }]));
  return original.map(old => {
    const update = old.app && updates.get(installIdentity(old.app));
    if (!update || (old.attempt ?? 0) > attempt) return old;
    const { app, row } = update;
    if (!row || row.key !== appKey(app)) return { ...old, status: "unknown" as const, attempt, ...batchDetail("batchUnclear") };
    if (old.status === "failed" && row.status === "not_run") return old;
    return { ...row, app, attempt, number: old.number, previous: lastExecution(old),
      historyWarning: row.historyWarning || old.historyWarning,
      reviewRecordFailed: row.reviewRecordFailed || old.reviewRecordFailed,
      gateSaveFailed: row.gateSaveFailed || old.gateSaveFailed };
  });
}

export function observation(row: BatchItemResult, report: FullCleanupReport | null, late: OfficialUninstallResult | null): BatchItemResult {
  if (row.status !== "unknown" || !row.app) return row;
  const observed = report ?? row.report;
  if (observed && ((report || observed.app_key) && observed.app_key !== row.key || appKey(row.app) !== row.key ||
    (row.report?.report_id && row.report.report_id !== observed.report_id))) return row;
  // The observer already matched the native operation. Its receipt may
  // expire before the first expansion of a collapsed batch row.
  function reviewRecovered(current: FullCleanupReport | undefined) {
    if (!row.operationId || !current?.report_id || current.app_key !== row.key) return;
    if (row.report && row.report !== current && late) retainObservedReview(row.report, current);
    beginReview(current);
  }
  if(late?.message===unavailable || observed?.uninstall_message===unavailable){
    // No later exit can be delivered. Retire only the polling handle.
    const result = observed && late ? observedReport(observed,late) : observed;
    if(row.report && result && result!==row.report) retainObservedReview(row.report,result);
    return {...row,...saveWarnings(observed,late),...vendorDetail(unavailable),readOnly:true,
      operationId:undefined,report:result,officialDone:false,uninstallReview:undefined};
  }
  if (late) {
    const result:BatchItemResult = {
      ...row, ...saveWarnings(observed, late), status: late.reboot_initiated || uninstallNeedsRestart(late.message) ? "reboot" : late.ok ? "ok" : "review",
      officialDone: late.ok, readOnly: true, report: observed && observedReport(observed, late),
      ...vendorDetail(late.message, true),
    };
    reviewRecovered(result.report);
    return result;
  }
  if (!report) return row;
  const outcome = classifyOutcome(report, row.context ?? {runOfficial:!row.officialDone, empty:false});
  if (outcome.status === "unknown") return row;
  reviewRecovered(report);
  return { ...row, ...saveWarnings(report), ...outcome, report, readOnly: true,
    officialDone: report.uninstall_ok || row.officialDone };
}

export async function confirmAttempt(targets: Target[], intent: Intent, session: Session | undefined,
  visible: (app: InstalledApp) => boolean, valid: () => boolean,
  onChecked?: (excluded: Exclusion[]) => void) {
  let backup = session?.backup ?? false;
  let stop = session?.stop ?? true;
  const removed = new Set<string>();
  const handoffs = new Map<string,string>();
  const exportable = new Set<string>();
  const inspect = async () => {
    const idle=captureConfirmIdle();
    const check = await api.prepareBatch(targets);
    if (!idle()) return;
    check.states = check.states.map((state, i) => visible(targets[i]!.app) ? state : "ignored");
    const result = checkedList(targets, check, session?.account);
    handoffs.clear();
    exportable.clear();
    targets.forEach(({app,receipt},i)=>{
      const id=installIdentity(app);
      const ticket=check.handoffs ? check.handoffs[i] : check.stamps[i];
      if (ticket && receipt===undefined) {
        handoffs.set(id,ticket);
        if (check.exportable?.[i]) exportable.add(id);
      }
    });
    if (session && valid() && result.excluded.length) onChecked?.(result.excluded);
    return result;
  };
  let review = await inspect();
  if (!review) return;
  // A change of registration cannot be approved as the original selection,
  // even if every visible field and the installation date still match.
  const initial = new Map(review.accepted.map(x => [installIdentity(x.app),x.stamp]));
  targets = targets.map(x => ({...x, stamp: x.stamp ?? initial.get(installIdentity(x.app))}));
  while (valid()) {
    const L = t();
    const permitted = review.accepted.filter(target => !removed.has(installIdentity(target.app)));
    const excluded = [...review.excluded, ...review.accepted.filter(x => removed.has(installIdentity(x.app)))
      .map(({app}) => ({app, reason:"excluded" as const}))];
    const reasons = excluded.map(x => x.reason === "ignored" ? L.backendAppIgnored : targetLabel(x.app) + " · " + restrictionText(x.reason));
    if (!permitted.length) { toast.info([L.batchNone, ...new Set(reasons)].join("\n")); return; }
    const title = intent === "new" ? L.batchUninstall : intent === "retry" ? L.batchRetryFailed : L.batchResume;
    const names = permitted.map(x => targetLabel(x.app) + " · " + (x.receipt === undefined ? L.batchMode : L.batchResidualOnly));
    let changed = false;
    let exporting: InstalledApp | undefined;
    const { ok, checked } = await requestConfirmEx({
      title, confirmLabel: title, danger: true,
      message: [
        L.batchConfirm(permitted.length, permitted.some(x => x.receipt === undefined)),
        ...names.map(name => "• " + name),
        ...(reasons.length ? ["", L.batchOther, ...new Set(reasons)] : []),
      ].join("\n"),
      checkbox: { label: L.confirmBackupBeforeCleanup, defaultChecked: backup, status: L.cleanupBackupStatus },
      toggle: { label: L.batchStopped, initial: stop, onChange: value => { stop = value; } },
      actions: permitted.flatMap(({app},i) => exportable.has(installIdentity(app)) ?
        [branch(L.exportFirst+" · "+names[i],()=>{backup=getConfirmChecked(); exporting=app;})] : []),
      remove: permitted.map(({app}, index) => ({ label: names[index]!, run: () => {
        backup = getConfirmChecked();
        removed.add(installIdentity(app)); changed = true;
      } })),
    });
    if (exporting && valid()) {
      const ticket=handoffs.get(installIdentity(exporting));
      if(!ticket || !await exportFirst(exporting,{batchStamp:ticket},valid) || !valid()) return;
      const next=await inspect();
      if(!next)return;
      if(next.account!==review.account) throw new Error("batch:state");
      review=next;
      continue;
    }
    if (!ok && !changed) return;
    if (!valid()) { toast.info(t().cleanupSelectionChanged); return; }
    if (ok) backup = checked;
    const fresh = await inspect();
    if (!fresh || !valid()) return;
    if (fresh.account !== review.account) throw new Error("batch:state");
    if (changed || JSON.stringify(fresh) !== JSON.stringify(review)) {
      review = fresh;
      toast.info(t().cleanupSelectionChanged);
      continue;
    }
    return { queue: permitted.map(x => x.app), backup, stop, account: review.account, excluded, handoffs,
      stamps: new Map(permitted.map(x => [installIdentity(x.app),x.stamp])),
      receipts: new Map(permitted.flatMap(x => x.receipt === undefined ? [] : [[appKey(x.app),x.receipt] as const])) };
  }
}
