import { useCallback, useLayoutEffect, useRef, useSyncExternalStore } from "react";

// Only a live view can turn a permission check into a write. Once dispatched,
// the operation owns its slot until the native response, even across remounts.
export function panelWrites<Progress = never>() {
  const listeners = new Set<() => void>();
  let state = { busy: false, revision: 0, progress: null as Progress | null };
  const notify = () => listeners.forEach(listener => listener());
  return {
    subscribe: (listener: () => void) => {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    snapshot: () => state,
    revision: () => state.revision,
    begin(onBusy?: (busy: boolean) => void) {
      if (state.busy) return null;
      const controller = new AbortController();
      let sent = false;
      let closed = false;
      const finish = () => {
        if (closed) return;
        closed = true;
        state = { busy: false, revision: state.revision + Number(sent), progress: null };
        onBusy?.(false);
        notify();
      };
      state = { ...state, busy: true };
      onBusy?.(true);
      notify();
      const describe = (progress: Progress) => {
        if (closed) return;
        state = { ...state, progress };
        notify();
      };
      return {
        signal: controller.signal,
        describe,
        dispatch(progress?: Progress) {
          if (closed || sent || controller.signal.aborted) return false;
          sent = true;
          if (progress !== undefined) describe(progress);
          return true;
        },
        leave() {
          controller.abort();
          if (!sent) finish();
        },
        finish,
      };
    },
  };
}

export function usePanelWrites<Progress>(store: ReturnType<typeof panelWrites<Progress>>, scope: string) {
  const state = useSyncExternalStore(store.subscribe, store.snapshot);
  const active = useRef<ReturnType<typeof store.begin>>(null);
  const retire = useCallback(() => {
    active.current?.leave();
    active.current = null;
  }, []);
  useLayoutEffect(() => retire, [store, scope, retire]);
  return {
    ...state,
    retire,
    begin(onBusy?: (busy: boolean) => void) {
      const action = store.begin(onBusy);
      if (action) active.current = action;
      return action;
    },
  };
}
