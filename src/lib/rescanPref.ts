import { operationPreference } from "./optionalPreferences";

/** Rescan after official uninstall. Default ON; user can turn off. */
const KEY = "remova_rescan_after_uninstall";

const setting = operationPreference<boolean>(KEY, true, value => value !== "0");
export const loadRescanAfterUninstall = setting.load;
export const saveRescanAfterUninstall = setting.save;
export const subscribeRescan = setting.subscribe;
