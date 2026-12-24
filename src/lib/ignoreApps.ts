import type { InstalledApp } from "../types";

export function isAppIgnored(app: InstalledApp, publishers: readonly string[], names: readonly string[]) {
  const publisher = (app.publisher || "").trim().toLowerCase();
  const name = (app.name || "").trim().toLowerCase();
  return publishers.some(rule => !!rule && publisher === rule.toLowerCase()) ||
    names.some(rule => !!rule && name === rule.toLowerCase());
}

export function filterInventory(apps: InstalledApp[], publishers: readonly string[], names: readonly string[], paths: readonly string[] = []) {
  const normalize = (s: string) => s.replaceAll("/", "\\").replace(/\\+$/, "").toLowerCase();
  const roots = paths.filter(Boolean).map(normalize);
  return apps.filter(app => {
    if (isAppIgnored(app, publishers, names)) return false;
    const path = normalize(app.install_location || "");
    return !roots.some(root => path === root || path.startsWith(root + "\\"));
  });
}
