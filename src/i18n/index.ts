import { readPreference, rememberPreference } from "../lib/optionalPreferences";
/** Shared zh/en dictionary runtime for Remova UI. */
import { dict as zh } from "./zh";
import { dict as en } from "./en";

export type Lang = "zh" | "en";

const dict = { zh, en } as const;

let lang: Lang = "zh";

function applyDocumentLang(l: Lang) {
  if (typeof document !== "undefined") {
    document.documentElement.lang = l === "zh" ? "zh-CN" : "en";
  }
}

export function loadLang() {
  const v = readPreference("remova_lang");
  if (v === "en" || v === "zh") {
    lang = v;
  } else if (typeof navigator !== "undefined") {
    // No saved choice: follow the OS/browser language instead of forcing zh.
    lang = navigator.language.toLowerCase().startsWith("zh") ? "zh" : "en";
  }
  applyDocumentLang(lang);
  return lang;
}

export function setLang(l: Lang) {
  lang = l;
  rememberPreference("remova_lang", l);
  applyDocumentLang(l);
}

export function currentLang() {
  return lang;
}

export type Strings = (typeof zh);

// Compile-time: zh/en must expose the same keys.
type MissingInEn = Exclude<keyof typeof zh, keyof typeof en>;
type MissingInZh = Exclude<keyof typeof en, keyof typeof zh>;
const _i18nKeysMatch: [MissingInEn, MissingInZh] extends [never, never] ? true : never = true;
void _i18nKeysMatch;

export { formatSize } from "../lib/format";

export function t(): Strings {
  return dict[lang] as Strings;
}

export { dict };
