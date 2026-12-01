import type { PortableCandidate } from "../types";

const KEY = "remova_portable_catalog_v1";
export const PORTABLE_CATALOG_LIMIT = 100;

export function portableCatalogKey(path: string): string {
  return path.replaceAll("/", "\\").toLowerCase();
}

function isCatalogEntry(entry: unknown): entry is PortableCandidate {
  if (!entry || typeof entry !== "object" || !("exe_path" in entry) || !("rule_name" in entry)) return false;
  const { exe_path, rule_name } = entry;
  return typeof exe_path === "string" && exe_path.length <= 32767
    && /^[a-z]:[\\/][^<>:"|?*]+\.exe$/i.test(exe_path)
    && !Array.from(exe_path).some(character => character < " ")
    && exe_path.slice(3).split(/[\\/]/).every(segment => segment && !/[. ]$/.test(segment))
    && typeof rule_name === "string" && rule_name.length <= 512;
}

export function loadPortableCatalog(): PortableCandidate[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    if (!Array.isArray(value)) return [];
    const unique = new Map<string, PortableCandidate>();
    for (const entry of value.slice(0, PORTABLE_CATALOG_LIMIT)) {
      if (isCatalogEntry(entry)) unique.set(portableCatalogKey(entry.exe_path), entry);
    }
    return [...unique.values()];
  } catch {
    return [];
  }
}

export function savePortableCatalog(entries: PortableCandidate[]): boolean {
  if (entries.length > PORTABLE_CATALOG_LIMIT || !entries.every(isCatalogEntry)) return false;
  try {
    localStorage.setItem(KEY, JSON.stringify(entries));
    return true;
  } catch {
    return false;
  }
}
