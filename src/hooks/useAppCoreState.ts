import { useCallback, useMemo, useReducer } from "react";
import type { Diagnostic } from "./useDiagnostic";
import type {
  CleanupReport,
  FullCleanupReport,
  InstalledApp,
  ScanResult,
} from "../types";
import { appCoreReducer, initialAppCoreState } from "./reducers/appCore";


/** App core domain state via shared appCore reducer (single source). */
export function useAppCoreState() {
  const [state, dispatch] = useReducer(appCoreReducer, undefined, initialAppCoreState);

  const setApps = useCallback((value: InstalledApp[]) => dispatch({ type: "apps/set", value }), []);
  const setLoading = useCallback((value: boolean) => dispatch({ type: "loading/set", value }), []);
  const setError = useCallback((value: string | null, render?: Diagnostic) => {
    const owner = Symbol();
    dispatch({ type: "error/set", value: value === null ? null : render ?? value, owner });
    return () => dispatch({ type: "error/retire", owner });
  }, []);
  const setSelected = useCallback(
    (value: InstalledApp | null) => dispatch({ type: "selected/set", value }),
    [],
  );
  const toggleMulti = useCallback((key: string) => dispatch({ type: "multi/toggle", key }), []);
  /** Supports React functional updaters inside the reducer. */
  const setMulti = useCallback(
    (updater: Set<string> | ((m: Set<string>) => Set<string>)) => {
      if (typeof updater === "function") {
        dispatch({ type: "multi/update", updater });
      } else {
        dispatch({ type: "multi/set", value: updater });
      }
    },
    [],
  );
  const setScan = useCallback(
    (value: ScanResult | null, target?: InstalledApp, reviewReceipt?: number) =>
      dispatch({ type: "scan/set", value, target, reviewReceipt }),
    [],
  );
  const filterScan = useCallback((original: ScanResult, value: ScanResult | null) =>
    dispatch({type:"scan/filter",original,value}), []);
  const setScanning = useCallback((value: boolean) => dispatch({ type: "scanning/set", value }), []);
  const retirePreview = useCallback(() => dispatch({ type: "preview/retire" }), []);
  const setReport = useCallback(
    (value: CleanupReport | FullCleanupReport | null, expected?: FullCleanupReport) =>
      dispatch({ type: "report/set", value, expected }),
    [],
  );
  const setUseOfficial = useCallback(
    (value: boolean) => dispatch({ type: "useOfficial/set", value }),
    [],
  );
  const setAdmin = useCallback((value: boolean | null) => dispatch({ type: "admin/set", value }), []);
  const setDisk = useCallback((value: string) => dispatch({ type: "disk/set", value }), []);
  const setUninstallingKey = useCallback(
    (value: string | null) => dispatch({ type: "uninstallingKey/set", value }),
    [],
  );
  const setIgnoreLists = useCallback((value: import("../lib/api").IgnoreLists) =>
    dispatch({ type: "ignore/set", value }), []);
  const closePreviewCore = useCallback(() => dispatch({ type: "preview/close" }), []);

  const error = typeof state.error === "function" ? state.error() : state.error;
  return useMemo(
    () => ({
      ...state,
      error,
      setApps,
      setLoading,
      setError,
      setSelected,
      toggleMulti,
      setMulti,
      setScan,
      filterScan,
      setScanning,
      setReport,
      retirePreview,
      setUseOfficial,
      setAdmin,
      setDisk,
      setUninstallingKey,
      setIgnoreLists,
      closePreviewCore,
    }),
    [
      state,
      error,
      setApps,
      setLoading,
      setError,
      setSelected,
      toggleMulti,
      setMulti,
      setScan,
      filterScan,
      setScanning,
      setReport,
      retirePreview,
      setUseOfficial,
      setAdmin,
      setDisk,
      setUninstallingKey,
      setIgnoreLists,
      closePreviewCore,
    ],
  );
}
