import type { IgnoreLists } from "../../lib/api";
import type {
  CleanupReport,
  FullCleanupReport,
  InstalledApp,
  ScanResult,
} from "../../types";
import { appKey, scanMatchesApp } from "../../lib/appKey";
import { installIdentity, uniqueInstallations } from "../../lib/batchSelection";
import { ignoredPath, isAppIgnored } from "../../lib/ignoreApps";

export type AppCoreState = {
  apps: InstalledApp[];
  loading: boolean;
  error: string | (() => string) | null;
  errorOwner?: symbol;
  selected: InstalledApp | null;
  multi: Set<string>;
  scan: ScanResult | null;
  scanTarget: InstalledApp | null;
  /** A restriction creates a new scope within the original analysis. */
  scanScope: { generation: number; narrowed: boolean };
  scanReviewReceipt?: number;
  scanning: boolean;
  report: CleanupReport | FullCleanupReport | null;
  /**
   * Last completed *full* cleanup. Derived from `report` by the reducer so the two can
   * never describe different apps. Kept across `preview/close` on purpose: the More page can still
   * export/report the cleanup the user just performed.
   */
  lastReport: FullCleanupReport | null;
  useOfficial: boolean;
  admin: boolean | null;
  disk: string;
  uninstallingKey: string | null;
  ignorePub: string[];
  ignoreName: string[];
  ignorePaths: string[];
};

export type AppCoreAction =
  | { type: "apps/set"; value: InstalledApp[] }
  | { type: "loading/set"; value: boolean }
  | { type: "error/set"; value: AppCoreState["error"]; owner?: symbol }
  | { type: "error/retire"; owner: symbol }
  | { type: "selected/set"; value: InstalledApp | null }
  | { type: "multi/toggle"; key: string }
  | { type: "multi/set"; value: Set<string> }
  | { type: "multi/update"; updater: (m: Set<string>) => Set<string> }
  | { type: "scan/set"; value: ScanResult | null; target?: InstalledApp; reviewReceipt?: number }
  | { type: "scan/filter"; original: ScanResult; value: ScanResult | null }
  | { type: "scanning/set"; value: boolean }
  | { type: "preview/retire" }
  | { type: "report/set"; expected?: FullCleanupReport; value: CleanupReport | FullCleanupReport | null }
  | { type: "useOfficial/set"; value: boolean }
  | { type: "admin/set"; value: boolean | null }
  | { type: "disk/set"; value: string }
  | { type: "uninstallingKey/set"; value: string | null }
  | { type: "ignore/set"; value: IgnoreLists }
  | { type: "preview/close" };

export function initialAppCoreState(): AppCoreState {
  return {
    apps: [],
    loading: true,
    error: null,
    selected: null,
    multi: new Set(),
    scan: null,
    scanTarget: null,
    scanScope: { generation: 0, narrowed: false },
    scanning: false,
    report: null,
    lastReport: null,
    useOfficial: true,
    admin: null,
    disk: "",
    uninstallingKey: null,
    ignorePub: [],
    ignoreName: [],
    ignorePaths: [],
  };
}

function isCompletedFullReport(
  value: CleanupReport | FullCleanupReport,
): value is FullCleanupReport {
  return "deleted" in value && !value.dry_run && !value.aborted;
}

function hidden(state:AppCoreState, app:InstalledApp) {
  return isAppIgnored(app,state.ignorePub,state.ignoreName,state.ignorePaths);
}
function visibleScan(state:AppCoreState,scan:ScanResult | null,target:InstalledApp | null) {
  if (!scan || (target && hidden(state,target))) return null;
  if (!state.ignorePaths.length) return scan;
  const items=scan.items.filter(it=>!ignoredPath(it.path,state.ignorePaths));
  return items.length===scan.items.length ? scan : {...scan,items};
}

/** Direct rules and native checks withdraw exactly the same evidence. */
function restrictScan(state: AppCoreState, scan: ScanResult | null): AppCoreState {
  if (scan === state.scan) return state;
  return {
    ...state, scan,
    scanScope: { generation: state.scanScope.generation, narrowed: true },
    scanTarget: scan ? state.scanTarget : null,
    scanReviewReceipt: scan ? state.scanReviewReceipt : undefined,
    report: state.report?.dry_run ? null : state.report,
  };
}

export function appCoreReducer(state: AppCoreState, action: AppCoreAction): AppCoreState {
  switch (action.type) {
    case "apps/set": {
      const apps = action.value;
      const previous = uniqueInstallations(state.apps);
      const live = uniqueInstallations(apps);
      const unchanged = (key: string, original = previous.get(key)) => {
        const current = live.get(key);
        return current && original && installIdentity(original) === installIdentity(current)
          ? current : null;
      };
      const multi = new Set([...state.multi].filter(key => unchanged(key)));
      const selected = state.selected ? unchanged(appKey(state.selected), state.selected) : null;
      return { ...state, apps, multi, selected };
    }
    case "loading/set":
      return { ...state, loading: action.value };
    case "error/set":
      return { ...state, error: action.value, errorOwner: action.owner };
    case "error/retire":
      return state.errorOwner === action.owner ? { ...state, error: null, errorOwner: undefined } : state;
    case "selected/set":
      return { ...state, selected: action.value && !hidden(state,action.value) ? action.value : null };
    case "multi/toggle": {
      const n = new Set(state.multi);
      if (n.has(action.key)) n.delete(action.key);
      else n.add(action.key);
      return { ...state, multi: n };
    }
    case "multi/set":
      return { ...state, multi: action.value };
    case "multi/update":
      return { ...state, multi: action.updater(state.multi) };
    case "scan/set": {
      const target = action.target ?? state.selected;
      const scan = visibleScan(state,action.value,target);
      return {
        ...state,
        scan,
        scanScope: { generation: state.scanScope.generation + 1, narrowed: scan !== action.value },
        useOfficial: !scan?.forceOnly,
        scanTarget: scan && target ? { ...target } : null,
        scanReviewReceipt: scan ? action.reviewReceipt : undefined,
      };
    }
    case "scan/filter": {
      // Withdrawing evidence is not a new analysis. It must never grant a
      // different action, reassign the app, or reuse an earlier preview.
      if (action.original !== state.scan) return state;
      return restrictScan(state, action.value);
    }
    case "scanning/set":
      return { ...state, scanning: action.value };
    case "preview/retire":
      return state.report?.dry_run ? { ...state, report: null } : state;
    case "report/set": {
      // A late vendor exit cannot reopen or replace a newer report.
      if (action.expected && action.expected !== state.report) return state;
      const value = action.value;
 // `lastReport` is derived here and nowhere else — one writer, no drift.
      const isFull = value !== null && isCompletedFullReport(value);
      return {
        ...state,
        report: value,
        lastReport: isFull ? value : state.lastReport,
      };
    }
    case "useOfficial/set":
      return { ...state, useOfficial: !state.scan?.forceOnly && action.value };
    case "admin/set":
      return { ...state, admin: action.value };
    case "disk/set":
      return { ...state, disk: action.value };
    case "uninstallingKey/set":
      return { ...state, uninstallingKey: action.value };
    case "ignore/set": {
      // Replace one snapshot atomically. Intermediate combinations can
      // permanently remove rows even when the final rules don't hide them.
      const stable = (before: string[], after: string[]) =>
        before.length === after.length && before.every((rule,i) => rule === after[i]) ? before : after;
      const ignorePaths = stable(state.ignorePaths,action.value.paths ?? []);
      const ignorePub = stable(state.ignorePub,action.value.publishers ?? state.ignorePub);
      const ignoreName = stable(state.ignoreName,action.value.names ?? state.ignoreName);
      if (ignorePaths === state.ignorePaths && ignorePub === state.ignorePub && ignoreName === state.ignoreName) return state;
      const multi = new Set(state.multi);
      if (multi.size) {
        for (const app of state.apps) {
          if (isAppIgnored(app, ignorePub, ignoreName,ignorePaths)) multi.delete(appKey(app));
        }
      }
      const next={ ...state, ignorePub, ignoreName, ignorePaths, multi };
      const selected=state.selected && !hidden(next,state.selected) ? state.selected : null;
      const scan=visibleScan(next,state.scan,state.scanTarget ?? state.selected);
      const stalePreview=state.report?.dry_run && state.selected && !selected && scanMatchesApp(state.report,state.selected);
      return restrictScan({...next,selected,report:stalePreview?null:state.report},scan);
    }
    case "preview/close":
      return {
        ...state,
        useOfficial: true,
        scan: null,
        scanTarget: null,
        scanReviewReceipt: undefined,
        report: null,
        error: null,
        errorOwner: undefined,
      };
    default:
      return state;
  }
}
