import type { InstalledApp } from "../types";
import { appKey } from "./appKey";

export class BeforeDispatch extends Error {}

export function installIdentity(app: InstalledApp) {
  return JSON.stringify([app.registry_key, app.source, app.name, app.version, app.publisher,
    app.install_location, app.install_date, app.uninstall_string, app.quiet_uninstall_string]);
}

/** A row key identifies a list position. Ambiguous registrations cannot
 * represent an installation selected for a destructive action. */
export function uniqueInstallations(rows: readonly InstalledApp[]) {
  const byKey = new Map<string, InstalledApp | null>();
  for (const app of rows) {
    const key = appKey(app);
    byKey.set(key, byKey.has(key) ? null : app);
  }
  return byKey;
}

/** Scope uses the entire filtered inventory, never the rendered viewport. */
export function selectedApps(apps: InstalledApp[], filtered: InstalledApp[], multi: Set<string>) {
  const visible = uniqueInstallations(filtered);
  const inventory = uniqueInstallations(apps);
  const included = new Set<string>();
  for (const [key, app] of visible) {
    const live = inventory.get(key);
    if (app && live && (app === live || installIdentity(app) === installIdentity(live))) included.add(key);
  }
  const all = apps.filter(app => multi.has(appKey(app)) && inventory.get(appKey(app)) === app);
  const current = all.filter(app => included.has(appKey(app)));
  return { all, current, included, outside: all.length - current.length };
}
