import { ToolPageHeader } from "./ToolPage";
import { BackButton } from "./ui/BackButton";
import { useEffect, useState, type CSSProperties, type ReactNode } from "react";
import { api } from "../lib/api";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import { formatError } from "../lib/format";
import { toast } from "../lib/toast";
import type { AiConfigView } from "../types";

const empty: AiConfigView = {
  enabled: false,
  provider: "openai",
  base_url: "https://api.openai.com/v1",
  model: "gpt-4o-mini",
  allow_cloud_paths: false,
  has_api_key: false,
};

type Preset = {
  id: string;
  labelKey: "aiProviderOpenAI" | "aiProviderAnthropic" | "aiProviderOllama";
  base: string;
  model: string;
  needsKey: boolean;
};

const PRESETS: Preset[] = [
  {
    id: "openai",
    labelKey: "aiProviderOpenAI",
    base: "https://api.openai.com/v1",
    model: "gpt-4o-mini",
    needsKey: true,
  },
  {
    id: "anthropic",
    labelKey: "aiProviderAnthropic",
    base: "https://api.anthropic.com/v1",
    model: "claude-sonnet-4-5",
    needsKey: true,
  },
  {
    id: "ollama",
    labelKey: "aiProviderOllama",
    base: "http://127.0.0.1:11434/v1",
    model: "llama3.2",
    needsKey: false,
  },
];

function credentialSource(provider: string, raw: string) {
  const value = raw.trim() || (PRESETS.find(p => p.id === provider) ?? PRESETS[0]!).base;
  try {
    const url = new URL(value);
    const authority = value.split("://")[1]?.split(/[/?#]/, 1)[0];
    const hasControl = Array.from(value).some(c => c.charCodeAt(0) < 32 || c.charCodeAt(0) === 127);
    if (!/^https?:\/\//i.test(value) || value.includes("\\") || hasControl ||
        url.username || url.password || authority?.includes("@")) return null;
    const loopback = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
    if (url.protocol !== "https:" && !(url.protocol === "http:" && loopback)) return null;
    return provider.trim().toLowerCase() + "|" + url.origin;
  } catch { return null; }
}

function Label({
  children,
  hint,
  htmlFor,
}: {
  children: string;
  hint?: ReactNode;
  htmlFor?: string;
}) {
  const textProps = { style: { fontSize: 12, fontWeight: 650, color: "var(--fg)" } };
  return (
    <div style={{ marginBottom: 6, display: "flex", alignItems: "baseline", gap: 8 }}>
      {htmlFor ? (
        <label htmlFor={htmlFor} {...textProps}>
          {children}
        </label>
      ) : (
        <span {...textProps}>{children}</span>
      )}
      {hint && <span style={{ fontSize: 11.5, color: "var(--muted)" }}>{hint}</span>}
    </div>
  );
}

const inputStyle: CSSProperties = {
  ...css.input,
  height: 36,
  width: "100%",
  maxWidth: "none",
};

export function AiSettingsPanel({ onClose, onEnabledChange }: {
  onClose: () => void;
  onEnabledChange?: (enabled: boolean) => void;
}) {
  const L = t();
  const [cfg, setCfg] = useState<AiConfigView>(empty);
  const [storedKeySource, setStoredKeySource] = useState<string | null>(null);
  const draftSource = credentialSource(cfg.provider, cfg.base_url);
  const hasStoredKey = storedKeySource !== null && draftSource === storedKeySource;
  const [apiKey, setApiKey] = useState("");
  const [clearKey, setClearKey] = useState(false);
  const [busy, setBusy] = useState(false);
  const [dirtyPreset, setDirtyPreset] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [loadAttempt, setLoadAttempt] = useState(0);

  useEffect(() => {
    let cancelled = false;
    void api.getAiConfig()
      .then((config) => {
        if (cancelled) return;
        setCfg(config);
        setStoredKeySource(config.has_api_key ? credentialSource(config.provider, config.base_url) : null);
        setLoaded(true);
        setLoadError(null);
      })
      .catch((e) => { if (!cancelled) setLoadError(formatError(e)); });
    return () => { cancelled = true; };
  }, [loadAttempt]);

  const applyPreset = (p: Preset) => {
    setApiKey("");
    setClearKey(false);
    setCfg((c) => ({
      ...c,
      provider: p.id,
      base_url: p.base,
      model: p.model,
    }));
    setDirtyPreset(false);
  };

  const save = async () => {
    if (!loaded || busy) return;
    setBusy(true);
    try {
      const next = await api.saveAiConfig({
        enabled: cfg.enabled,
        provider: cfg.provider,
        baseUrl: cfg.base_url,
        model: cfg.model,
        allowCloudPaths: cfg.allow_cloud_paths,
        apiKey: clearKey ? "" : apiKey.trim() || null,
      });
      setCfg(next);
      setStoredKeySource(next.has_api_key ? credentialSource(next.provider, next.base_url) : null);
      onEnabledChange?.(next.ready ?? next.enabled);
      setApiKey("");
      setClearKey(false);
      toast.success(L.aiSaved);
    } catch (e) {
      toast.error(formatError(e));
    } finally {
      setBusy(false);
    }
  };

  const activePreset = PRESETS.find((p) => p.id === cfg.provider) ?? PRESETS[0]!;

  return (
    <div
      style={{
        ...css.card,
        padding: 0,
        overflow: "hidden",
      }}
    >
      <ToolPageHeader tool="ai" title={L.aiSettings}
        headline={L.introModel}
        hint={L.introModelHint} art="model"
        back={<BackButton onClick={onClose} />} />

      {!loaded && <div style={{ padding: "14px 16px" }} role={loadError ? "alert" : "status"}>
        {loadError ?? L.loadingGeneric}
        {loadError && <button style={css.btnSm} onClick={() => {
          setLoadError(null); setLoadAttempt(n => n + 1);
        }}>{L.aiConfigRetry}</button>}
      </div>}
      <fieldset className="model-settings" disabled={!loaded || busy} style={{ margin: 0, minWidth: 0, border: 0,
        padding: "16px 18px 18px", display: "flex", flexDirection: "column", gap: 16 }}>
        <div
          style={{
            display: "flex",
            alignItems: "center",
            gap: 10,
            padding: "10px 12px",
            borderRadius: 10,
            background: cfg.enabled ? "var(--accent-soft)" : "var(--surface-2)",
            border: "1px solid var(--border)",
          }}
        >
          <input
            type="checkbox"
            checked={cfg.enabled}
            onChange={(e) => setCfg((c) => ({ ...c, enabled: e.target.checked }))}
            aria-label={L.aiEnable}
            style={{ accentColor: "var(--accent)", width: 16, height: 16 }}
          />
          <div style={{ flex: 1, minWidth: 0 }}>
            <div style={{ fontWeight: 650, fontSize: 13 }}>{L.aiEnable}</div>
            <div style={{ ...css.muted, fontSize: 12 }}>{L.aiNeverDelete}</div>
          </div>
          <span
            style={{
              ...css.chip,
              color: cfg.enabled ? "var(--accent)" : "var(--muted)",
              background: cfg.enabled ? "var(--surface)" : "var(--surface-2)",
            }}
          >
            {cfg.enabled ? L.aiStateOn : L.aiStateOff}
          </span>
        </div>

        <div>
          <Label hint={L.aiPresetHint}>{L.aiProvider}</Label>
          <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
            {PRESETS.map((p) => {
              const active = cfg.provider === p.id;
              return (
                <button
                  key={p.id}
                  type="button"
                  onClick={() => applyPreset(p)}
                  style={{
                    ...css.btnSm,
                    height: 34,
                    borderRadius: 8,
                    fontWeight: active ? 650 : 500,
                    borderColor: active ? "var(--accent)" : "var(--border)",
                    color: active ? "var(--accent)" : "var(--fg)",
                    background: active ? "var(--accent-soft)" : "var(--surface)",
                  }}
                >
                  {t()[p.labelKey]}
                </button>
              );
            })}
          </div>
        </div>

        <div className="model-fields">
          <div style={{ minWidth: 0 }}>
            <Label htmlFor="ai-base-url">{L.aiBaseUrl}</Label>
            <input
              id="ai-base-url"
              style={inputStyle}
              value={cfg.base_url}
              onChange={(e) => {
                setDirtyPreset(true);
                const value = e.target.value;
                if (draftSource === null || credentialSource(cfg.provider, value) !== draftSource) {
                  setApiKey("");
                  setClearKey(false);
                }
                setCfg((c) => ({ ...c, base_url: value }));
              }}
              spellCheck={false}
              autoComplete="off"
            />
          </div>
          <div style={{ minWidth: 0 }}>
            <Label htmlFor="ai-model" hint={dirtyPreset ? L.aiCustomPreset : undefined}>
              {L.aiModel}
            </Label>
            <input
              id="ai-model"
              style={inputStyle}
              value={cfg.model}
              onChange={(e) => {
                setDirtyPreset(true);
                setCfg((c) => ({ ...c, model: e.target.value }));
              }}
              spellCheck={false}
              autoComplete="off"
            />
          </div>
        </div>

        <div>
          <Label
            htmlFor="ai-api-key"
            hint={
              hasStoredKey ? (
                <span style={{ color: "var(--ok-ink)" }}>{L.aiApiKeySet}</span>
              ) : activePreset.needsKey ? (
                <span style={{ color: "var(--warn-ink)" }}>{L.aiApiKeyMissing}</span>
              ) : undefined
            }
          >
            {L.aiApiKey}
          </Label>
          <input
            id="ai-api-key"
            style={inputStyle}
            type="password"
            placeholder={hasStoredKey ? L.aiApiKeyKeep : activePreset.needsKey ? "sk-…" : "—"}
            value={apiKey}
            onChange={(e) => { setApiKey(e.target.value); setClearKey(false); }}
            autoComplete="new-password"
            disabled={!activePreset.needsKey || clearKey}
          />
          {hasStoredKey && <label style={{ display: "flex", gap: 8, marginTop: 8 }}>
            <input type="checkbox" checked={clearKey} onChange={(e) => {
              setClearKey(e.target.checked);
              setApiKey("");
            }} />
            {L.aiApiKeyClear}
          </label>}
        </div>

        <label className="model-privacy"
          style={{
            display: "flex",
            gap: 10,
            alignItems: "flex-start",
            fontSize: 13,
            color: "var(--muted)",
            lineHeight: 1.45,
            cursor: "pointer",
          }}
        >
          <input
            type="checkbox"
            checked={cfg.allow_cloud_paths}
            onChange={(e) => setCfg((c) => ({ ...c, allow_cloud_paths: e.target.checked }))}
            style={{ marginTop: 2, accentColor: "var(--accent)" }}
          />
          <span>
            <span style={{ color: "var(--fg)", fontWeight: 600 }}>{L.aiAllowPaths}</span>
            <br />
            {L.aiPrivacyNote}
          </span>
        </label>

        <div style={{ display: "flex", gap: 8, alignItems: "center", justifyContent: "space-between" }}>
          <span style={{ ...css.muted, overflowWrap: "anywhere" }}>
            {L.introPrivacy} · {draftSource?.split("|").at(-1) ?? L.rvUnknown} · {cfg.model || "—"}
          </span>
          <button style={css.btn} disabled={!loaded || busy} onClick={() => void save()}>
            {busy ? "…" : L.aiSave}
          </button>
        </div>
      </fieldset>
    </div>
  );
}
