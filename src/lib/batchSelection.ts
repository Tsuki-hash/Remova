import type { InstalledApp } from "../types";
import { appKey } from "./appKey";

export class BeforeDispatch extends Error {}

export function installIdentity(app: InstalledApp) {
  return JSON.stringify([app.registry_key, app.source, app.name, app.version, app.publisher,
    app.install_location, app.install_date, app.uninstall_string, app.quiet_uninstall_string]);
}

/** Scope uses the entire filtered inventory, never the rendered viewport. */
export function selectedApps(apps: InstalledApp[], filtered: InstalledApp[], multi: Set<string>) {
  const included = new Set(filtered.map(appKey));
  const all = apps.filter(app => multi.has(appKey(app)));
  const current = all.filter(app => included.has(appKey(app)));
  return { all, current, included, outside: all.length - current.length };
}
