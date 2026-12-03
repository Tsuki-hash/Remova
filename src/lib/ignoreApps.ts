import type { InstalledApp } from "../types";

export function isAppIgnored(app: InstalledApp, publishers: readonly string[], names: readonly string[]) {
  const publisher = (app.publisher || "").trim().toLowerCase();
  const name = (app.name || "").trim().toLowerCase();
  return publishers.some(rule => !!rule && publisher === rule.toLowerCase()) ||
    names.some(rule => !!rule && name === rule.toLowerCase());
}
