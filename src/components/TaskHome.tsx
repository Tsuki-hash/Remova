import { historyDate } from "../lib/format";
import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { currentLang, t } from "../i18n";
import type { HistoryEntry } from "../types";
import { useHistoryRevision } from "../hooks/useMoreHistory";
import { ToolGlyph, type ToolIconName } from "./ToolIcons";
import "./TaskHome.css";

export function TaskHome({ onSoftware, onSpace, onRadar, onOrphans, onHistory, onPending, onIdle }: {
  onSoftware: () => void;
  onSpace: () => void;
  onRadar: () => void;
  onOrphans: () => void;
  onHistory: () => void;
  onPending: () => void;
  onIdle: () => void;
}) {
  const L = t();
  const historyRevision = useHistoryRevision();
  const [history, setHistory] = useState<HistoryEntry | null | undefined>(undefined);
  const [historyIssue, setHistoryIssue] = useState(false);
  useEffect(() => {
    let current = true;
    void api.history().then(result => {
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
  const time = historyDate(history?.created_at);
  return (
    <div className="remova-task-home">
      <section aria-labelledby="task-home-heading">
        <h2 id="task-home-heading">{L.homeChooseTask}</h2>
        <div className="remova-home-tasks">
          {actions.map(([icon, label, hint, onClick]) => (
            <button type="button" className="remova-home-task" key={icon} onClick={onClick} aria-label={label}>
              <span className="remova-home-task-icon"><ToolGlyph name={icon} size={22} /></span>
              <span><strong>{label}</strong><span className="remova-home-task-hint">{hint}</span></span>
              <span aria-hidden="true" className="remova-home-task-arrow">›</span>
            </button>
          ))}
        </div>
        <button type="button" className="remova-home-link remova-home-idle" onClick={onIdle}>{L.toolboxIdle}</button>
      </section>
      <section className="remova-home-record" aria-labelledby="task-home-record">
        <div>
          <h2 id="task-home-record">{L.homeRecentCleanup}</h2>
          {history && (
            <>
              <p><strong>{history.app_name}</strong>{" "}{time && (
                <time dateTime={time.toISOString()}>{time.toLocaleString(currentLang() === "zh" ? "zh-CN" : "en")}</time>
              )}</p>
              <p>{L.homeCleanupCounts(history.deleted, history.failed, history.skipped)}
                {Boolean(history.delayed) && ` · ${L.reportPendingReboot} ${history.delayed}`}
                {history.aborted && ` · ${L.homeCleanupInterrupted}`}
              </p>
            </>
          )}
          {historyIssue ? <p role="status">{L.homeHistoryUnavailable}</p>
            : history === undefined ? <p role="status">{L.loadingGeneric}</p>
            : history === null && <p>{L.homeNoCleanup}</p>}
        </div>
        <button type="button" className="remova-home-link" onClick={onHistory}>{L.history}</button>
      </section>
      <section className="remova-home-record" aria-labelledby="task-home-pending">
        <div>
          <h2 id="task-home-pending">{L.homePending}</h2>
          <p>{L.homePendingHint}</p>
        </div>
        <button type="button" className="remova-home-link" onClick={onPending}>{L.homeOpenPending}</button>
      </section>
    </div>
  );
}
