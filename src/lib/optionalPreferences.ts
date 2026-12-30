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
