import { visibleHistory, cacheHistoryDetail } from "../lib/historyRecord";
import { historyDate } from "../lib/format";
import { useEffect, useState } from "react";
import { readRecentHistory } from "../lib/activityReads";
import { currentLang, t } from "../i18n";
import type { HistoryEntry } from "../types";
import { useHistoryRevision } from "../hooks/useMoreHistory";
import { ToolGlyph, type ToolIconName } from "./ToolIcons";
import { requestBackupSession } from "../lib/backupSessionNavigation";
import { ReportLink, type ActiveReport } from "./ReportLink";
import { HomeReminders } from "./HomeReminders";
import { AppStack } from "./AppStack";
import "./TaskHome.css";

export function TaskHome({ activeReport, rules, monitoring, monitorRecovery, ignoredNames, installed, disk, onSoftware, onSpace, onRadar, onOrphans, onHistory, onPending, pendingBlocked, batchActive }: {
  activeReport?: ActiveReport;
  rules?: import("../lib/api").IgnoreLists;
  ignoredNames?: readonly string[] | null;
  monitoring?: boolean;
  monitorRecovery?: "recovered" | "unavailable" | null;
  installed?: number;
  disk?: string;
  onSoftware: () => void;
  onSpace: () => void;
  onRadar: () => void;
  onOrphans: () => void;
  onHistory: () => void;
  pendingBlocked?:boolean;
  batchActive?:boolean;
  onPending: () => void;
}) {
  const L = t();
  const historyRevision = useHistoryRevision();
  const [history, setHistory] = useState<HistoryEntry | null | undefined>(undefined);
  const [historyIssue, setHistoryIssue] = useState(false);
  useEffect(() => {
    let current = true;
    void readRecentHistory(String(historyRevision)).then(result => {
      if (!current) return;
      const entries = Array.isArray(result) ? result : result.entries;
      setHistory(entries.find(entry => !entry.dry_run) ?? null);
      setHistoryIssue(!Array.isArray(result) && result.corrupt_rows > 0);
    }).catch(() => {
      if (current) {
        setHistory(null);
        setHistoryIssue(true);
      }
    });
    return () => { current = false; };
  }, [historyRevision]);

  const actions: [ToolIconName, string, string, () => void][] = [
    ["apps", L.homeUninstall, L.homeUninstallHint, onSoftware],
    ["drive", L.homeLowSpace, L.homeLowSpaceHint, onSpace],
    ["disk", L.homeLargeFolders, L.homeLargeFoldersHint, onRadar],
    ["orphan", L.homeLooseEnds, L.homeLooseEndsHint, onOrphans],
  ];
  const entry = history && visibleHistory(history, ignoredNames, ignoredNames === null ? L.rvUnknown : L.backendAppIgnored);
  const session = entry?.backup_dir?.split(/[\\/]/).filter(Boolean).at(-1);
  const time = historyDate(history?.created_at);
  const when = time?.toLocaleString(currentLang() === "zh" ? "zh-CN" : "en");
  return (
    <div className="remova-task-home">
      <section aria-labelledby="task-home-heading">
        <div className="home-overview">
          <AppStack />
          <h2 id="task-home-heading">{L.homeChooseTask}</h2>
          <div className="home-facts">
            {installed !== undefined && <span><ToolGlyph name="apps" />{L.installedCount(installed)}</span>}
            {disk && <span><ToolGlyph name="drive" />{disk} · {L.homeDriveSpace}</span>}
          </div>
        </div>
        <div className="remova-home-tasks">
          {actions.map(([icon, label, hint, onClick]) => (
            <button type="button" className="remova-home-task" key={icon} data-icon={icon} disabled={batchActive && icon !== "apps"} onClick={onClick} aria-label={label}>
              <span className="remova-home-task-icon"><ToolGlyph name={icon} size={26} /></span>
              <span><strong>{label}</strong><span className="remova-home-task-hint">{hint}</span></span>
              <span aria-hidden="true" className="remova-home-task-arrow"><ToolGlyph name="arrow" size={19} /></span>
            </button>
          ))}
        </div>
      </section>
      <section className="remova-home-record" aria-labelledby="task-home-record">
        <div>
          <header><h2 id="task-home-record"><ToolGlyph name="history" />{L.homeRecentCleanup}</h2>
            <button type="button" className="remova-home-link" disabled={batchActive} onClick={onHistory}>{L.homeShowHistory}</button>
          </header>
          {history && (
            <>
              <p><strong>{entry?.app_name}</strong>{" "}{time && (
                <time dateTime={time.toISOString()}>{when}</time>
              )}</p>
              <p>{L.homeCleanupCounts(history.deleted, history.failed, history.skipped)}
                {history.partial_cache && " · " + cacheHistoryDetail(history, L)}
                {Boolean(history.delayed) && ` · ${L.reportPendingReboot} ${history.delayed}`}
                {history.aborted && ` · ${L.homeCleanupInterrupted}`}
              </p>
            </>
          )}
          {historyIssue ? <p role="status">{L.homeHistoryUnavailable}</p>
            : history === undefined ? <p role="status">{L.loadingGeneric}</p>
            : history === null && <p>{L.homeNoCleanup}</p>}
        </div>
        {entry && <details className="home-history-details">
          <summary>{L.homeSeeDetails}</summary>
          {time && <time dateTime={time.toISOString()}>{when}</time>}
          <p>{L.reportDeleted} {entry.deleted} · {L.reportFailed} {entry.failed} · {L.reportSkipped} {entry.skipped}</p>
          {entry.partial_cache && <p>{cacheHistoryDetail(entry,L)}</p>}
          <ReportLink active={entry === history && !historyIssue ? activeReport : undefined}
            entryId={entry.id} disabled={pendingBlocked}/>
          {session && <button type="button" className="remova-home-link" disabled={pendingBlocked}
            onClick={() => requestBackupSession(session)}>{L.homeShowBackup}</button>}
        </details>}
      </section>
      <section className="remova-home-record" aria-labelledby="task-home-pending">
        <div>
          <header><h2 id="task-home-pending"><ToolGlyph name="inbox" />{L.homePending}</h2>
            <button type="button" className="remova-home-link" disabled={pendingBlocked} onClick={onPending}>{L.homeOpenPending}</button>
          </header>
          {monitoring === undefined ? <p>{L.homePendingHint}</p> :
            <HomeReminders rules={rules} revision={historyRevision} open={onPending} ignoredNames={ignoredNames}
              disabled={pendingBlocked} monitoring={monitoring} recovery={monitorRecovery} />}
        </div>
      </section>
    </div>
  );
}
