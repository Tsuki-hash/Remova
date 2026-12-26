import { useEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { api } from "../lib/api";
import { useHistoryRevision } from "../hooks/useMoreHistory";

export type ActiveReport = { id: string; open: () => void };

export function ReportLink({ active, entryId, disabled }: {
  active?: ActiveReport;
  entryId?: string;
  disabled?: boolean;
}) {
  const L = t();
  const revision = useHistoryRevision();
  const id = active?.id;
  const [match, setMatch] = useState<{id:string; history:string | null; revision:number}>();
  const [checking, setChecking] = useState(false);
  const sequence = useRef(0);
  useEffect(() => {
    const counter = sequence;
    const ticket = ++counter.current;
    setChecking(false);
    if (id) void api.activeReportHistoryId(id).catch(() => null).then(history => {
      if (ticket === counter.current) setMatch({id, history, revision});
    });
    return () => { ++counter.current; };
  }, [id, revision, entryId]);

  if (active && (match?.id !== active.id || match.revision !== revision)) return null;
  if (!active || !match?.history || (entryId !== undefined && entryId !== match.history)) {
    return <p>{L.savedReportOnly}</p>;
  }

  const open = async () => {
    const ticket = ++sequence.current;
    setChecking(true);
    const result = await api.activeReportHistoryId(active.id).catch(() => null);
    if (ticket !== sequence.current) return;
    setChecking(false);
    if (result && result === match.history) active.open();
    else setMatch({...match, history:null});
  };
  return <button type="button" className="remova-home-link" disabled={disabled || checking}
    onClick={() => void open()}>{L.resumeReport}</button>;
}
