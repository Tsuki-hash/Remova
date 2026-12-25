import type { InstalledApp } from "../types";

const normalize = (s: string) => s.trim().replaceAll("/", "\\").replace(/\\+$/, "").toLowerCase();
export function ignoredPath(path:string, paths:readonly string[]) {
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
