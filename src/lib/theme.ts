/**
 * Remova design tokens — modern Windows tool (not SaaS dashboard).
 *
 * SUBJECT  deep uninstall utility
 * COLOR    90% neutral gray/white, 5% brand blue for interaction, 5% status
 * TYPE     Segoe UI / YaHei UI chrome; Cascadia for data
 * SIGNATURE quiet nav, high-density list, restrained radius/shadow
 */

export type Theme = "light" | "dark";

/** The stored preference; "system" resolves against the OS theme at apply time. */
export type ThemePreference = "light" | "dark" | "system";

const V2_KEY = "remova_theme_v2";
const V3_KEY = "remova_theme_v3";
const LEGACY_KEY = "remova_theme";

export function loadThemePreference(): ThemePreference {
  try {
    const v3 = localStorage.getItem(V3_KEY);
    if (v3 === "light" || v3 === "dark" || v3 === "system") return v3;
    // v2 was written by the old two-state toggle: it is an explicit choice, not a default.
    const v2 = localStorage.getItem(V2_KEY);
    if (v2 === "light" || v2 === "dark") return v2;
  } catch {
    // Storage disabled — boot on a readable theme instead of throwing during startup.
    return "light";
  }
  return "system";
}

function systemTheme(): Theme {
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }
  return "light";
}

export function resolveTheme(pref: ThemePreference): Theme {
  return pref === "system" ? systemTheme() : pref;
}

export type NavId = "home" | "software" | "startup" | "services" | "tasks" | "space" | "records" | "orphans" | "more" | "settings";
export type LaunchPage = Extract<NavId, "home" | "software">;
const LAUNCH_PAGE_KEY = "remova_launch_page";

export function loadNav(): LaunchPage {
  try {
    const saved = localStorage.getItem(LAUNCH_PAGE_KEY);
    return saved === null || saved === "software" ? "software" : "home";
  }
  catch { return "home"; }
}

export function saveLaunchPage(page: LaunchPage): boolean {
  try {
    localStorage.setItem(LAUNCH_PAGE_KEY, page);
    return true;
  } catch { return false; }
}

export function applyTheme(pref: ThemePreference) {
  const theme = resolveTheme(pref);
  const root = document.documentElement;
  root.dataset.theme = theme;
  root.style.colorScheme = theme;
  if (theme === "dark") {
    root.style.setProperty("--bg", "#101824");
    root.style.setProperty("--fg", "#ECF3FF");
    root.style.setProperty("--muted", "#A6B9D1");
    root.style.setProperty("--surface", "#192536");
    root.style.setProperty("--surface-2", "#203148");
    root.style.setProperty("--border", "#31435C");
    root.style.setProperty("--border-strong", "#516A87");
    root.style.setProperty("--accent", "#86BDFF");
    root.style.setProperty("--accent-ink", "#0D2039");
    root.style.setProperty("--accent-soft", "#233F65");
    root.style.setProperty("--danger", "#F87171");
    root.style.setProperty("--danger-soft", "rgba(248,113,113,.12)");
    root.style.setProperty("--warn", "#FBBF24");
    root.style.setProperty("--ok", "#4ADE80");
 // Text-grade tokens: small-size text needs >=4.5:1 on light panels.
    root.style.setProperty("--warn-ink", "#FFC36F");
    root.style.setProperty("--ok-ink", "#66DEC1");
    root.style.setProperty("--accent-text", "#9ACBFF");
    root.style.setProperty("--danger-text", "#FF9A9A");
    root.style.setProperty("--th-bg", "#203046");
    root.style.setProperty("--row-hover", "#22354E");
    root.style.setProperty("--row-selected", "#243F63");
    root.style.setProperty("--shadow", "0 2px 5px #0002");
    // Floating layers only (dialogs, menus, overlays): one elevation step above
    // the flat panels, heavier in dark where the canvas is already near-black.
    root.style.setProperty("--shadow-float", "0 16px 48px rgba(0,0,0,.55)");
    root.style.setProperty("--surface-elevated", "#203148");
    root.style.setProperty("--mono", "'Cascadia Code', 'SF Mono', Consolas, 'Courier New', monospace");
  } else {
 // Neutral gray canvas + white panels (docs §2 / §11)
    root.style.setProperty("--bg", "#F2F6FB");
    root.style.setProperty("--fg", "#152A47");
    root.style.setProperty("--muted", "#516680");
    root.style.setProperty("--surface", "#FFFFFF");
    root.style.setProperty("--surface-2", "#F5F8FC");
    root.style.setProperty("--border", "#DAE3F0");
    root.style.setProperty("--border-strong", "#B9C9E0");
    root.style.setProperty("--accent", "#155BD4");
    root.style.setProperty("--accent-ink", "#FFFFFF");
    root.style.setProperty("--accent-soft", "#E8F1FF");
    root.style.setProperty("--danger", "#DC2626");
    root.style.setProperty("--danger-soft", "rgba(220,38,38,.08)");
    root.style.setProperty("--warn", "#D97706");
    root.style.setProperty("--ok", "#16A34A");
    root.style.setProperty("--warn-ink", "#94500A");
    root.style.setProperty("--ok-ink", "#076D5A");
    root.style.setProperty("--accent-text", "#114FB8");
    root.style.setProperty("--danger-text", "#BC293B");
    root.style.setProperty("--th-bg", "#F4F7FC");
    root.style.setProperty("--row-hover", "#F2F7FF");
    root.style.setProperty("--row-selected", "#E7F1FF");
    root.style.setProperty("--shadow", "0 2px 5px #193e7007, 0 5px 20px #254b8004");
    root.style.setProperty("--shadow-float", "0 16px 48px rgba(0,0,0,.18)");
    root.style.setProperty("--surface-elevated", "#FFFFFF");
    root.style.setProperty("--mono", "'Cascadia Code', 'SF Mono', Consolas, 'Courier New', monospace");
  }
  try {
    localStorage.setItem(V3_KEY, pref);
    localStorage.removeItem(V2_KEY);
    localStorage.removeItem(LEGACY_KEY);
  } catch {
    // Storage unavailable — the tokens above still apply for this session.
  }
}
