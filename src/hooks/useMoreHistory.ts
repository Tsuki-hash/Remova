import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { api } from "../lib/api";
import { formatError } from "../lib/format";
import { requestConfirm } from "../lib/confirm";
import { toast } from "../lib/toast";
import { t } from "../i18n";
import type { HistoryEntry, HistoryRead } from "../types";

function historyResult(result: HistoryEntry[] | HistoryRead): HistoryRead {
  return Array.isArray(result) ? { entries: result, corrupt_rows: 0 } : result;
}

// A native history write outlives the toolbox that initiated it.
let pendingWrite: Promise<void> | null = null;
let historyRevision = 0;
const listeners = new Set<() => void>();
const isWriting = () => pendingWrite !== null;
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
};
const getHistoryRevision = () => historyRevision;

export function useHistoryRevision() {
  return useSyncExternalStore(subscribe, getHistoryRevision);
}

function notifyHistoryChanged() {
  ++historyRevision;
  listeners.forEach(notify => notify());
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

export function useMoreHistory(onError: (msg: string) => void) {
  const [history, setHistory] = useState<HistoryEntry[]>([]);
  const [historyCorruptRows, setHistoryCorruptRows] = useState(0);
  const [histQ, setHistQ] = useState("");
  const [openHistory, setOpenHistory] = useState(false);
  const [historyLoading, setHistoryLoading] = useState(false);
  const [historyLoadError, setHistoryLoadError] = useState<string | null>(null);
  /** True while a delete/clear is in flight; the list controls stay disabled. */
  const historyMutating = useSyncExternalStore(subscribe, isWriting);
  const loadSequence = useRef(0);
  useEffect(() => () => { ++loadSequence.current; }, []);

  const loadHistory = useCallback(async () => {
    const sequence = ++loadSequence.current;
    setHistory([]);
    setHistoryCorruptRows(0);
    setHistoryLoading(true);
    setHistoryLoadError(null);
    try {
      while (pendingWrite) {
        await pendingWrite;
        if (sequence !== loadSequence.current) return;
      }
      const h = historyResult(await api.history(true));
      if (sequence !== loadSequence.current) return;
      setHistory(h.entries);
      setHistoryCorruptRows(h.corrupt_rows);
      setOpenHistory(true);
    } catch (e) {
      if (sequence !== loadSequence.current) return;
      const message = formatError(e);
      setHistoryLoadError(message);
      onError(message);
    } finally {
      if (sequence === loadSequence.current) setHistoryLoading(false);
    }
  }, [onError]);

  const deleteHistory = useCallback(
    async (id: string) => {
      if (isWriting()) return;
      const L = t();
      const row = history.find((h) => h.id === id);
      const label = row?.app_name ?? id;
      const ok = await requestConfirm({
        title: L.deleteHistory,
        message: L.deleteHistoryConfirm(label),
        confirmLabel: L.deleteHistory,
        danger: true,
      });
      if (!ok || isWriting()) return;
      const finish = beginWrite();
      // A mutation invalidates every in-flight read before it starts, and its
      // own refresh only publishes if no newer mutation has begun. Without
      // this, a slow delete refresh could overwrite a later "clear all".
      const sequence = ++loadSequence.current;
      try {
        const removed = await api.deleteHistory([id]);
        if (removed > 0) notifyHistoryChanged();
        if (sequence !== loadSequence.current) return;
        const h = historyResult(await api.history(true));
        if (sequence !== loadSequence.current) return;
        setHistory(h.entries);
        setHistoryCorruptRows(h.corrupt_rows);
        if (removed > 0) toast.success(L.historyDeleted);
        else toast.info(L.historyDeleteNoMatch);
      } catch (e) {
        onError(formatError(e));
      } finally {
        finish();
      }
    },
    [history, onError],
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
    try {
      await api.clearHistory();
      notifyHistoryChanged();
      if (sequence !== loadSequence.current) return;
      setHistory([]);
      setHistoryCorruptRows(0);
      toast.success(L.historyCleared);
    } catch (e) {
      onError(formatError(e));
    } finally {
      finish();
    }
  }, [onError]);

  const exportCsv = useCallback(async () => {
    if (isWriting()) return;
    const L = t();
    try {
      const csv = await api.exportHistoryCsv();
      const blob = new Blob([csv], { type: "text/csv;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = "remova-history.csv";
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(url);
      const partial = csv.match(/\n# skipped_unreadable_rows,(\d+)\n?$/);
      if (partial) toast.info(L.historyPartial(Number(partial[1])));
      else toast.success(L.exportCsv);
    } catch (e) {
      onError(formatError(e));
    }
  }, [onError]);

  const closeHistory = useCallback(() => {
    ++loadSequence.current;
    setOpenHistory(false);
    setHistoryLoading(false);
  }, []);

  return {
    history,
    historyCorruptRows,
    historyLoading,
    historyLoadError,
    historyMutating,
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
