import { useEffect, useState } from "react";
import { t } from "../i18n";
import { readReviews } from "./PendingUninstallReviews";
import { usePendingScope } from "../lib/pendingSources";
import { readPendingTasks } from "./PendingTasks";
import { ToolGlyph, type ToolIconName } from "./ToolIcons";

export function HomeReminders({ rules, ignoredNames, disabled, monitoring, recovery, open, revision }: {
  rules?: import("../lib/api").IgnoreLists;
  ignoredNames?: readonly string[] | null;
  disabled?: boolean;
  monitoring?: boolean;
  recovery?: "recovered" | "unavailable" | null;
  open: () => void;
  revision: number;
}) {
  const L = t();
  const scope = usePendingScope(rules);
  const [result, setSnapshot] = useState<Awaited<ReturnType<typeof reminders>> & { scope:string; rules?: readonly string[] }>();
  const snapshot = result?.scope === scope ? result : undefined;
  useEffect(() => {
    if (disabled || ignoredNames === null) return;
    let live = true;
    void reminders(scope).then(data => { if (live) setSnapshot({ ...data, scope, rules: ignoredNames }); });
    return () => { live = false; };
  }, [revision, disabled, ignoredNames, scope]);

  const rows: [ToolIconName, string, string][] = [];
  const gate = snapshot?.gate;
  if (gate && gate !== "clear") rows.push(["shield",
    gate === "pending" ? L.rebootGatePending : gate === "corrupt" ? L.rebootGateCorruptTitle : L.rebootGateUnknown,
    L.homeOpenPending]);
  if (monitoring || recovery) rows.push(["monitor", L.monitorInstall, monitoring ? L.badgeRunning : L.monitorRecoveryBadge]);
  for (const item of snapshot?.rules === ignoredNames ? snapshot?.reviews ?? [] : []) {
    const hidden = item.hidden || ignoredNames === null || ignoredNames?.some(value =>
      value.trim().toLowerCase() === item.name.trim().toLowerCase());
    rows.push(["refresh", hidden ? L.backendAppIgnored : item.name, L.homeRecheck]);
    if (rows.length >= 2) break;
  }
  if (snapshot?.moves) rows.push(["migrate", L.toolboxMigrate, L.pendingMoveCheck]);
  if (snapshot?.expiring) rows.push(["shield", L.restore, L.pendingExpiringBackup(snapshot.expiring)]);
  return <>
    {rows.slice(0, 2).map(([icon, title, hint], index) =>
      <button key={index} type="button" className="home-reminder" disabled={disabled} onClick={open}>
        <ToolGlyph name={icon} size={16} /><strong>{title}</strong><span>{hint}</span><ToolGlyph name="arrow" size={15} />
      </button>)}
    {ignoredNames === null || snapshot?.incomplete ? <p role="status">{L.pendingSourcesIncomplete}</p> :
      !rows.length && <p>{disabled ? L.taskBusy : snapshot ? L.homePendingHint : L.loadingGeneric}</p>}
  </>;
}

async function reminders(scope: string) {
  const [reviews, tasks] = await Promise.allSettled([readReviews(scope), readPendingTasks(scope)]);
  return {
    gate: tasks.status === "fulfilled" ? tasks.value.gate : "unknown",
    reviews: reviews.status === "fulfilled" ? reviews.value : [],
    moves: tasks.status === "fulfilled" && tasks.value.migrations.length,
    expiring: tasks.status === "fulfilled" ? tasks.value.backupCount : 0,
    incomplete: reviews.status === "rejected" || tasks.status === "rejected" || tasks.value.incomplete,
  };
}
