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
export function ignoredPath(path:string, paths:readonly string[]) {
  if (!paths.length || !path) return false;
  const key = normalize(path);
  return paths.some(p => {
    const root = normalize(p);
    return root && (key === root || key.startsWith(root + "\\"));
  });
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
