import { useCallback, useMemo, useReducer, useRef } from "react";
import { appKey } from "../lib/appKey";
import type { CleanupItem, IgnoreSuggestion, InstalledApp } from "../types";
import type { UninstallReview } from "../lib/uninstallReview";
import { initialResidualState, residualReducer } from "./reducers/residual";


/** Residual / ignore / monitor state + actions (domain reducer). */
export function useResidualState() {
  const [state, dispatch] = useReducer(residualReducer, undefined, initialResidualState);

  const togglePath = useCallback((path: string) => {
    dispatch({ type: "selection/toggle", path });
  }, []);

  /** True React functional updates. */
  const setSelectedPaths = useCallback(
    (updater: Set<string> | ((s: Set<string>) => Set<string>)) => {
      if (typeof updater === "function") {
        dispatch({ type: "selection/update", updater });
      } else {
        dispatch({ type: "selection/set", paths: updater });
      }
    },
    [],
  );
  const selectDefaultItems = useCallback((items: CleanupItem[]) => {
    dispatch({ type: "selection/defaultItems", items });
  }, []);
  const clearSelection = useCallback(() => dispatch({ type: "selection/clear" }), []);
  const clearIgnoreSuggestions = useCallback((expected?: IgnoreSuggestion[]) => dispatch({ type: "ignore/clear", expected }), []);
  const clearResidualScan = useCallback(() => dispatch({ type: "scanChrome/clear" }), []);
  const setEvidence = useCallback((value: string | null) => {
    dispatch({ type: "evidence/set", value });
  }, []);
  const setIgnoreSuggestions = useCallback((value: IgnoreSuggestion[]) => {
    dispatch({ type: "ignore/set", value });
  }, []);
  const setMonitoring = useCallback((value: boolean) => {
    dispatch({ type: "monitoring/set", value });
  }, []);
  const setMonitorDiff = useCallback(
    (
      value: {
        added_files: string[];
        added_reg_values: string[];
        items?: import("../types").CleanupItem[];
      } | null,
    ) => {
      dispatch({ type: "monitorDiff/set", value });
    },
    [],
  );
  // Official-only and combined operations publish to the same queue slot.
  // A later operation for that slot supersedes only its own predecessor.
  const vendors = useRef(new Map<string, symbol>());
  const claimVendor = useCallback((app: InstalledApp) => {
    const key = appKey(app);
    const token = Symbol();
    vendors.current.set(key, token);
    return () => vendors.current.get(key) === token;
  }, []);
  const setUninstallReview = useCallback((value: UninstallReview) => {
    dispatch({ type: "uninstallReview/set", value });
  }, []);
  const updateUninstallRescan = useCallback((value: UninstallReview) => {
    dispatch({ type: "uninstallReview/rescan", value });
  }, []);

  const actions = useMemo(
    () => ({
      togglePath,
      selectDefaultItems,
      clearSelection,
      clearIgnoreSuggestions,
      clearResidualScan,
      setEvidence,
      setIgnoreSuggestions,
      setMonitoring,
      setMonitorDiff,
      claimVendor,
      setUninstallReview,
      updateUninstallRescan,
    }),
    [
      togglePath,
      selectDefaultItems,
      clearSelection,
      clearIgnoreSuggestions,
      clearResidualScan,
      setEvidence,
      setIgnoreSuggestions,
      setMonitoring,
      setMonitorDiff,
      claimVendor,
      setUninstallReview,
      updateUninstallRescan,
    ],
  );

  return useMemo(
    () => ({
      selectedPaths: state.selectedPaths,
      setSelectedPaths,
      evidence: state.evidence,
      setEvidence,
      ignoreSuggestions: state.ignoreSuggestions,
      setIgnoreSuggestions,
      monitoring: state.monitoring,
      setMonitoring,
      monitorDiff: state.monitorDiff,
      setMonitorDiff,
      uninstallReviews: state.uninstallReviews,
      actions,
    }),
    [
      state,
      setSelectedPaths,
      setEvidence,
      setIgnoreSuggestions,
      setMonitoring,
      setMonitorDiff,
      actions,
    ],
  );
}
