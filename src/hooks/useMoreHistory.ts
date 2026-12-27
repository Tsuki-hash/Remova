import { diagnostic, publishDiagnostic, useDiagnostic } from "./useDiagnostic";
import { useReadFailure } from "./useReadFailure";
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { api } from "../lib/api";
import { readHistoryList } from "../lib/activityReads";
import { requestConfirm } from "../lib/confirm";
import { toast } from "../lib/toast";
import { t } from "../i18n";
import {
  getHistoryRevision,
  notifyHistoryChanged,
  subscribeHistoryRevision,
} from "../lib/historyRevision";
import { historyIndex, historyRecordDetail, visibleHistory } from "../lib/historyRecord";
import type { HistoryEntry, HistoryRead } from "../types";

function historyResult(result: HistoryEntry[] | HistoryRead): HistoryRead {
  return Array.isArray(result) ? { entries: result, corrupt_rows: 0 } : result;
}

// A native history write outlives the toolbox that initiated it.
let pendingWrite: Promise<void> | null = null;
let exporting = false;
const isExporting = () => exporting;
function setExporting(value: boolean) {
  exporting = value;
  listeners.forEach(notify => notify());
}
const listeners = new Set<() => void>();
const isWriting = () => pendingWrite !== null;
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
};

export function useHistoryRevision() {
  return useSyncExternalStore(subscribeHistoryRevision, getHistoryRevision);
}

function beginWrite() {
  let release!: () => void;
  pendingWrite = new Promise<void>(resolve => { release = resolve; });
  listeners.forEach(notify => notify());
  return () => {
    pendingWrite = null;
    release();
    listeners.forEach(notify => notify());
  };
}

export function useMoreHistory(onError: (msg: string) => void, ignoredNames?: readonly string[] | null) {
  const [records, setHistory] = useState<HistoryEntry[]>([]);
  const hiddenLabel=ignoredNames===null ? t().rvUnknown : t().backendAppIgnored;
  const history=useMemo(()=>records.map(row=>visibleHistory(row,ignoredNames,hiddenLabel)),
    [records,ignoredNames,hiddenLabel]);
  const [historyCorruptRows, setHistoryCorruptRows] = useState(0);
  const [histQ, setHistQ] = useState("");
  const [openHistory, setOpenHistory] = useState(false);
  const [historyLoading, setHistoryLoading] = useState(false);
  const reportRead = useReadFailure(onError);
  const [historyLoadError, setHistoryLoadError] = useDiagnostic();
  /** True while a delete/clear is in flight; the list controls stay disabled. */
  const historyMutating = useSyncExternalStore(subscribe, isWriting);
  const historyExporting = useSyncExternalStore(subscribe, isExporting);
  const loadSequence = useRef(0);
  /**
   * True from the first read of an opening until the panel is closed. A read
   * that is still in flight has not opened the panel yet, but a record
   * appended in the meantime must still reach it.
   */
  const viewing = useRef(false);
  const announcing = useRef(false);
  const announceChange = useCallback(() => {
    announcing.current = true;
    try { notifyHistoryChanged(); }
    finally { announcing.current = false; }
  }, []);
  useEffect(() => () => { ++loadSequence.current; }, []);

  /**
   * The one reader behind the panel. With `clear` it is a fresh load — the
   * rows leave while it runs — and without it a refresh that leaves the rows
   * on screen until the new list arrives. Either way a newer read or write
   * makes this one's answer obsolete.
   */
  const projection = useMemo(() => JSON.stringify(ignoredNames), [ignoredNames]);
  const readHistory = useCallback(async (clear: boolean, reuse = false) => {
    const sequence = ++loadSequence.current;
    if (clear) {
      setHistory([]);
      setHistoryCorruptRows(0);
    }
    setHistoryLoading(true);
    setHistoryLoadError(null);
    try {
      while (pendingWrite) {
        await pendingWrite;
        if (sequence !== loadSequence.current) return;
      }
      const h = historyResult(await readHistoryList(JSON.stringify([getHistoryRevision(), projection]), !reuse));
      if (sequence !== loadSequence.current) return;
      reportRead(null);
      setHistory(h.entries);
      setHistoryCorruptRows(h.corrupt_rows);
      setOpenHistory(true);
    } catch (e) {
      if (sequence !== loadSequence.current) return;
      const message = diagnostic(e);
      // Rows left from before a failed read are not the current list.
      if (!clear) {
        setHistory([]);
        setHistoryCorruptRows(0);
      }
      setHistoryLoadError(message);
      reportRead(message);
    } finally {
      if (sequence === loadSequence.current) setHistoryLoading(false);
    }
  }, [reportRead, projection, setHistoryLoadError]);

  const loadHistory = useCallback(async (reuse = false) => {
    viewing.current = true;
    await readHistory(true, reuse);
  }, [readHistory]);

  // A cleanup that finished elsewhere appended a record. A panel that is open,
  // or still loading, re-reads in place; the search text is untouched. The
  // decision is taken inside the notification, because a write announces its
  // own change while it still holds the lock — by the time a render-derived
  // effect ran, the lock would be gone and the write would be read twice.
  useEffect(() => {
    let seen = getHistoryRevision();
    return subscribeHistoryRevision(() => {
      const revision = getHistoryRevision();
      if (revision === seen) return;
      seen = revision;
      // Ignore our own broadcast only. External changes invalidate even a
      // post-delete read. The newest read waits for the writer to release.
      if (!viewing.current || announcing.current) return;
      void readHistory(false);
    });
  }, [readHistory]);

  const deleteHistory = useCallback(
    async (selection: string | string[]) => {
      if (isWriting()) return;
      const L = t();
      const ids = Array.isArray(selection) ? [...new Set(selection)] : [selection];
      if (!ids.length) return;
      const byId = new Map(history.map(row => [row.id, row]));
      const rows = ids.flatMap(id => byId.get(id) ?? []);
      if (Array.isArray(selection) && rows.length !== ids.length) return;
      const row = rows[0];
      const index = historyIndex(history, L);
      const detail = row ? historyRecordDetail(row, history, L, index) : "";
      const ok = await requestConfirm({
        title: L.deleteHistory,
        message: ids.length > 1 ? L.historyIndependent : L.deleteHistoryConfirm(row?.app_name ?? ids[0]!, detail),
        targetsLabel: ids.length > 1 ? L.historyRemoveSelected(ids.length) : undefined,
        targets: ids.length > 1 ? rows.map(item =>
          [item.app_name, historyRecordDetail(item, history, L, index)].join(" · ")) : undefined,
        confirmLabel: L.deleteHistory,
        danger: true,
      });
      if (!ok || isWriting()) return;
      const finish = beginWrite();
      // A mutation invalidates every in-flight read before it starts, and its
      // own refresh only publishes if no newer mutation has begun. Without
      // this, a slow delete refresh could overwrite a later "clear all".
      const sequence = ++loadSequence.current;
      setHistoryLoading(false);
      setHistoryLoadError(null);
      try {
        let removed: number;
        try {
          removed = await api.deleteHistory(ids);
        } catch (e) {
          // The write was refused: the list still describes the file.
          publishDiagnostic(onError, diagnostic(e));
          return;
        }
        // A newer view owns its rows, but the user still needs the exact
        // outcome of the write they confirmed in the previous view.
        const reportRemoval = () => {
          if (removed > 0 && removed < ids.length) toast.info(L.historyPartialRemoval(removed, ids.length));
          else if (removed > 0) toast.success(L.historyDeleted);
          else toast.info(L.historyDeleteNoMatch);
        };
        if (removed > 0) announceChange();
        if (sequence !== loadSequence.current) return reportRemoval();
        try {
          const h = historyResult(await api.history(true));
          if (sequence !== loadSequence.current) return reportRemoval();
          reportRead(null);
          setHistory(h.entries);
          setHistoryCorruptRows(h.corrupt_rows);
        } catch (e) {
          // The record is gone and the list cannot say what remains. Keeping
          // the old rows would offer the deleted record for deletion again.
          if (sequence !== loadSequence.current) return reportRemoval();
          const message = diagnostic(e);
          setHistory([]);
          setHistoryCorruptRows(0);
          setHistoryLoadError(message);
          reportRead(message);
          return;
        }
        reportRemoval();
      } finally {
        finish();
      }
    },
    [history, onError, reportRead, announceChange, setHistoryLoadError],
  );

  const clearHistory = useCallback(async () => {
    if (isWriting()) return;
    const L = t();
    const ok = await requestConfirm({
      title: L.clearHistory,
      message: L.clearHistoryConfirm,
      confirmLabel: L.clearHistory,
      danger: true,
    });
    if (!ok || isWriting()) return;
    const finish = beginWrite();
    // Same generation rule as delete: the newest mutation owns the list.
    const sequence = ++loadSequence.current;
    setHistoryLoading(false);
    setHistoryLoadError(null);
    try {
      await api.clearHistory();
      announceChange();
      toast.success(L.historyCleared);
      if (sequence !== loadSequence.current) return;
      setHistory([]);
      setHistoryCorruptRows(0);
    } catch (e) {
      publishDiagnostic(onError, diagnostic(e));
    } finally {
      finish();
    }
  }, [onError, announceChange, setHistoryLoadError]);

  const exportCsv = useCallback(async () => {
    if (isWriting() || isExporting()) return;
    setExporting(true);
    const L = t();
    try {
      const csv = await api.exportHistoryCsv();
      const blob = new Blob([csv], { type: "text/csv;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = "remova-history.csv";
      document.body.appendChild(a);
      try { a.click(); }
      finally {
        a.remove();
        URL.revokeObjectURL(url);
      }
      const partial = csv.match(/\n# skipped_unreadable_rows,(\d+)\n?$/);
      if (partial) toast.info(L.historyPartial(Number(partial[1])));
      else toast.success(L.exportCsv);
    } catch (e) {
      publishDiagnostic(onError, diagnostic(e));
    } finally {
      setExporting(false);
    }
  }, [onError]);

  const closeHistory = useCallback(() => {
    viewing.current = false;
    ++loadSequence.current;
    reportRead(null);
    setOpenHistory(false);
    setHistoryLoadError(null);
    setHistoryLoading(false);
  }, [reportRead, setHistoryLoadError]);

  return {
    history,
    historyCorruptRows,
    historyLoading,
    historyLoadError,
    historyMutating,
    historyExporting,
    histQ,
    setHistQ,
    openHistory,
    loadHistory,
    exportCsv,
    deleteHistory,
    clearHistory,
    closeHistory,
  };
}
