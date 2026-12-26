import type { AiConfigView } from "../types";

export type ModelTarget = Pick<AiConfigView, "provider" | "base_url" | "model">;

export function credentialSource(provider: string, raw: string) {
  const value = raw.trim();
  try {
    const url = new URL(value);
    const authority = value.split("://")[1]?.split(/[/?#]/, 1)[0];
    const hasControl = Array.from(value).some(c => c.charCodeAt(0) < 32 || c.charCodeAt(0) === 127);
    if (!/^https?:\/\//i.test(value) || value.includes("\\") || hasControl ||
        value.includes("?") || value.includes("#") || url.username || url.password || authority?.includes("@")) return null;
    const loopback = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
    if (url.protocol !== "https:" && !(url.protocol === "http:" && loopback)) return null;
    return provider.trim().toLowerCase() + "|" + url.origin;
  } catch { return null; }
}


export type NarrativeTarget = ModelTarget & Pick<AiConfigView, "allow_cloud_paths">;

export function narrativeTarget(cfg: AiConfigView): NarrativeTarget | null {
  const target = filterTarget(cfg);
  return target && { ...target, allow_cloud_paths: cfg.allow_cloud_paths === true };
}

export function filterTarget(cfg: AiConfigView): ModelTarget | null {
  if (!cfg.enabled || !cfg.ready || !cfg.model?.trim() || !credentialSource(cfg.provider, cfg.base_url)) return null;
  return { provider: cfg.provider, base_url: cfg.base_url, model: cfg.model };
}
