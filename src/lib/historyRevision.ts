/**
 * Shared invalidation counter for the native cleanup history file.
 *
 * Kept in its own module so the IPC layer and the history hook can both reach
 * it without importing each other: every cleanup entry point goes through one
 * native command that appends the record before it answers, and whoever awaits
 * that command announces the write here. A page left open during a cleanup
 * then re-reads and shows the new record instead of the previous one.
 */
let historyRevision = 0;
const listeners = new Set<() => void>();

export const subscribeHistoryRevision = (listener: () => void) => {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
};

export const getHistoryRevision = () => historyRevision;

/** Announce that the native history file changed. */
export function notifyHistoryChanged() {
  ++historyRevision;
  listeners.forEach(notify => notify());
}
