import type { InstalledApp } from "../types";

// Mirror native path comparisons without exposing environment values.
// Variable-dependent matches are resolved on the next native inventory read.
export const needsNativePath = (path: string) => /%[^%]+%|~/.test(path);

function normalize(raw: string) {
  const path = raw.trim().replace(/^"+|"+$/g, "").trim().replaceAll("/", "\\")
    .replace(/^(?:\\\\[?.]\\|\\\?\?\\)/,"").toLowerCase();
  const unc = path.startsWith("\\\\") || path.startsWith("unc\\");
  const floor = unc ? 2 : path[1] === ":" ? 1 : 0;
  const parts: string[] = [];
  for (const part of path.replace(/^unc\\/,"").split("\\")) {
    if (!part || part === ".") continue;
    if (part === "..") {
      if (parts.length > floor && parts.at(-1) !== "..") { parts.pop(); continue; }
      if (floor) continue;
    }
    const value = part === ".." ? part : part.replace(/[. ]+$/,"");
    if (value) parts.push(value);
  }
  return (unc && parts.length ? "\\\\" : "") + parts.join("\\");
}
// A frozen projection belongs to one exact rules/receipt query. Index
// each root once. Caller-owned editable arrays are never cached.
const rootsByRules = new WeakMap<readonly string[], ReadonlySet<string>>();
export function ignoredPath(path:string, paths:readonly string[]) {
  if (!paths.length || !path) return false;
  let key = normalize(path);
  if (Object.isFrozen(paths)) {
    let roots = rootsByRules.get(paths);
    if (!roots) {
      roots = new Set(paths.map(normalize).filter(Boolean));
      rootsByRules.set(paths, roots);
    }
    while (key) {
      if (roots.has(key)) return true;
      const boundary = key.lastIndexOf("\\");
      if (boundary < 0) break;
      key = key.slice(0,boundary);
    }
    return false;
  }
  return paths.some(p => {
    const root = normalize(p);
    return root && (key === root || key.startsWith(root + "\\"));
  });
}

// The native file lock ends before each IPC reply. Only one change may
// be in flight: ordering just the responses can still lose a real edit.
// The settings reader joins this queue so it cannot republish an older
// snapshot. A failed request must not prevent later edits.
let lastRuleChange: Promise<unknown> | undefined;
export function orderedIgnoreRequest<T>(request: () => Promise<T>): Promise<T> {
  const result = lastRuleChange ? lastRuleChange.then(request,request) : request();
  lastRuleChange = result;
  const release = () => { if (lastRuleChange === result) lastRuleChange = undefined; };
  void result.then(release,release);
  return result;
}

export function isAppIgnored(app: InstalledApp, publishers: readonly string[], names: readonly string[], paths: readonly string[] = []) {
  const publisher = (app.publisher || "").trim().toLowerCase();
  const name = (app.name || "").trim().toLowerCase();
  return ignoredPath(app.install_location || "",paths) || publishers.some(rule => !!rule.trim() && publisher === rule.trim().toLowerCase()) ||
    names.some(rule => !!rule.trim() && name === rule.trim().toLowerCase());
}

export function filterInventory(apps: InstalledApp[], publishers: readonly string[], names: readonly string[], paths: readonly string[] = []) {
  return apps.filter(app => !isAppIgnored(app,publishers,names,paths));
}
