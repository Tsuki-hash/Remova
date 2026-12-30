/** Only for display preferences whose authoritative state lives in this session.
 * Access to the storage object itself can fail, independently of reads and writes.
 */
type Preference = "remova_cat" | "remova_lang" | "remova_disk_drive";

export function readPreference(key: Preference): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function rememberPreference(key: Preference, value: string): void {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Keep the session choice when the profile is read-only or out of space.
  }
}

/** Operation settings are consumed outside the settings view as well. A
 * rejected write must not silently revert a choice on the next native call. */
export function operationPreference<T extends boolean | string | null>(
  key: string, fallback: T, decode: (stored: string | null) => T,
) {
  const listeners = new Set<() => void>();
  let current = fallback;
  let sessionOnly = false;
  function load() {
    if (!sessionOnly) {
      try {
        current = decode(localStorage.getItem(key));
      } catch {
        // The current session still has the last known setting.
      }
    }
    return current;
  }
  function save(value: T) {
    current = value;
    try {
      if (value === null) localStorage.removeItem(key);
      else localStorage.setItem(key, typeof value === "boolean" ? (value ? "1" : "0") : String(value));
      sessionOnly = false;
    } catch {
      sessionOnly = true;
    }
    for (const listener of listeners) listener();
  }
  function subscribe(listener: () => void) {
    listeners.add(listener);
    return () => { listeners.delete(listener); };
  }
  return { load, save, subscribe };
}
