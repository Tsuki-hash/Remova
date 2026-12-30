import { useMemo } from "react";
import { t } from "../i18n";
import { readReviews } from "./PendingUninstallReviews";
import { migrationReminderText, usePendingScope } from "../lib/pendingSources";
import { useActivityRead, useTaskSources } from "../lib/activityReads";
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
  const hiddenNames = useMemo(() => new Set(ignoredNames?.map(name => name.trim().toLowerCase())), [ignoredNames]);
  const key = disabled || ignoredNames === null ? null : scope;
  const snapshot = useTaskSources(key, revision, disabled ? null : scope);
  const followup = useActivityRead(key, readReviews, revision);
  const rows: [ToolIconName, string, string][] = [];
  const gate = snapshot.gate;
  if (gate && gate !== "clear") rows.push(["shield",
    gate === "pending" ? L.rebootGatePending : gate === "corrupt" ? L.rebootGateCorruptTitle : L.rebootGateUnknown,
    L.homeOpenPending]);
  if (monitoring || recovery) rows.push(["monitor", L.monitorInstall, monitoring ? L.badgeRunning : L.monitorRecoveryBadge]);
  for (const item of followup?.data ?? []) {
    const hidden = item.hidden || ignoredNames === null || hiddenNames.has(item.name.trim().toLowerCase());
    rows.push(["refresh", hidden ? L.backendAppIgnored : item.name, L.homeRecheck]);
    if (rows.length >= 2) break;
  }
  const move = snapshot.migrations.find(item => item.state !== "copied") ?? snapshot.migrations[0];
  if (move) rows.push(["migrate", L.toolboxMigrate, move.manual_only ? L.pendingMoveCheck : migrationReminderText(move, L)]);
  if (snapshot.backupCount) rows.push(["shield", L.restore, L.pendingExpiringBackup(snapshot.backupCount)]);
  return <>
    {rows.slice(0, 2).map(([icon, title, hint], index) =>
      <button key={index} type="button" className="home-reminder" disabled={disabled} onClick={open}>
        <ToolGlyph name={icon} size={16} /><strong>{title}</strong><span>{hint}</span><ToolGlyph name="arrow" size={15} />
      </button>)}
    {ignoredNames === null || snapshot.incomplete || followup?.failed ? <p role="status">{L.pendingSourcesIncomplete}</p> :
      !rows.length && <p>{disabled ? L.taskBusy : snapshot.loading || !followup ? L.loadingGeneric : L.homePendingHint}</p>}
  </>;
}
