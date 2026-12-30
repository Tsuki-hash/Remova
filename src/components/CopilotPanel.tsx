import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { CloseGlyph, Deco } from "./ui/Glyph";
import { appKey } from "../lib/appKey";
import { filterInventory } from "../lib/ignoreApps";
import { api } from "../lib/api";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import { formatError } from "../lib/format";
import { toast } from "../lib/toast";
import { parseInstallDate, recentRange } from "../lib/decision";
import { useRequestSeq } from "../hooks/useRequestSeq";
import type { InstalledApp, NlIntent } from "../types";

function applyFilter(apps: InstalledApp[], filter: NlIntent["filter"]): InstalledApp[] {
  let list = apps;
  const name = (filter.name_like || "").trim().toLowerCase();
  if (name) {
    list = list.filter((a) => a.name.toLowerCase().includes(name));
  }
  const pub = (filter.publisher || "").trim().toLowerCase();
  if (pub) {
    list = list.filter((a) => (a.publisher || "").toLowerCase().includes(pub));
  }
  if (filter.size_gt_kb && filter.size_gt_kb > 0) {
    list = list.filter((a) => a.estimated_size_kb >= filter.size_gt_kb!);
  }
  const after = (filter.installed_after || "").trim();
  if (after) {
    // a string compare silently dropped every non-ISO registry date
    // (`2024/01/15`, `20240115`). `parseInstallDate` handles every shape.
    const cutoff = parseInstallDate(after);
    // An unparseable cutoff cannot be satisfied by any row — fail closed rather
    // than silently matching everything.
    list = cutoff
      ? list.filter((a) => {
          const parsed = parseInstallDate(a.install_date);
          return !!parsed && parsed >= cutoff;
        })
      : [];
  }
  return list;
}

class UnsupportedLocalFilter extends Error {}

/** Offline keyword fallback when no model is configured ( Copilot always usable). */
export function ruleParseFilter(apps: InstalledApp[], text: string): {
  list: InstalledApp[];
  intent: NlIntent;
} {
  const raw = text.trim();
  const lower = raw.toLowerCase();
  const words = lower
    .split(/[\s,，、]+/)
    .map((w) => w.trim())
    .filter((w) => w.length >= 2 && !/^(的|软件|找出|查找|卸载|清理|残留|相关|and|the|apps?)$/i.test(w));

  let list = apps;
  const nameLike = words.find((w) => apps.some((a) => a.name.toLowerCase().includes(w)));
  if (nameLike) {
    list = list.filter((a) => a.name.toLowerCase().includes(nameLike));
  }
  const pubLike = words.find((w) =>
    list.some((a) => (a.publisher || "").toLowerCase().includes(w)),
  );
  if (pubLike) {
    list = list.filter((a) => (a.publisher || "").toLowerCase().includes(pubLike));
  }

  let sizeGtKb: number | null = null;
  const gb = lower.match(/(\d+(?:\.\d+)?)\s*g\s*b?/);
  const mb = lower.match(/(\d+(?:\.\d+)?)\s*m\s*b?/);
  if (gb) sizeGtKb = Math.round(Number(gb[1]) * 1024 * 1024);
  else if (mb) sizeGtKb = Math.round(Number(mb[1]) * 1024);
  if (sizeGtKb && sizeGtKb > 0) {
    list = list.filter((a) => a.estimated_size_kb >= sizeGtKb);
  }

  const action: NlIntent["action"] = /分析|analyze/i.test(raw) ? "analyze" : "list";

  let installedAfter: string | null = null;
  if (/最近(?:30天)?安装|recently installed|installed in the last 30 days/i.test(raw)) {
    const dateKey = (date: Date) => `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
    const range = recentRange();
    installedAfter = dateKey(range.first);
    list = list.filter(a => range.includes(a.install_date) !== null);
  }
  if (/启动项|startup|可能.*残留|possible.*leftover/i.test(raw) ||
    (!nameLike && !pubLike && !sizeGtKb && !installedAfter && !/^(所有软件|全部软件|all apps)$/i.test(raw))) {
    throw new UnsupportedLocalFilter(t().copilotOfflineUnsupported);
  }

  return {
    list,
    intent: {
      action,
      filter: {
        name_like: nameLike || null,
        publisher: pubLike || null,
        size_gt_kb: sizeGtKb,
        installed_after: installedAfter,
      },
      include_leftovers: /残留|leftover/i.test(raw),
      note: raw,
    },
  };
}

export function CopilotPanel({
  apps,
  recipient, sampleApps = apps, onLocal,
  inventory = apps,
  aiEnabled: useModel,
  onApplyFilter,
  onAnalyze,
}: {
  apps: InstalledApp[];
  inventory?: InstalledApp[];
  recipient?: import("../lib/modelTarget").ModelTarget | null;
  sampleApps?: InstalledApp[];
  onLocal?: () => void;
  aiEnabled: boolean;
  onApplyFilter: (list: InstalledApp[], intent: NlIntent) => void;
  onAnalyze: (app: InstalledApp) => void;
}) {
  const L = t();
  const aiEnabled = useModel && !!recipient;
  const [q, setQ] = useState("");
  const [busy, setBusy] = useState(false);
  const [unsupported, setUnsupported] = useState(false);
  const [intent, setIntent] = useState<NlIntent | null>(null);
  const [matches, setMatches] = useState<InstalledApp[]>([]);
  const { next: nextRequest, isCurrent: isCurrentRequest, invalidate: invalidateRequest } = useRequestSeq();
  const busyRef = useRef(false);
  const changeQuery = (value: string) => {
    invalidateRequest();
    busyRef.current = false;
    setBusy(false);
    setIntent(null);
    setMatches([]);
    setUnsupported(false);
    setQ(value);
  };
  // Estimation can rebuild the list without changing any eligible row.
  // Preserve the result only when identities, order and eligibility agree.
  const sampleIdentity = useMemo(() => JSON.stringify(
    sampleApps.map(app => [appKey(app), app.sampleBlocked]),
  ), [sampleApps]);
  useLayoutEffect(() => {
    invalidateRequest();
    busyRef.current = false;
    setBusy(false);
    setIntent(null);
    setMatches([]);
    return invalidateRequest;
  }, [apps, inventory, aiEnabled, recipient, sampleIdentity, invalidateRequest]);

  const priorHidden = useRef(new Set<string>());
  const parse = async () => {
    const text = q.trim();
    if (!text || busyRef.current) return;
    busyRef.current = true;
    const seq = nextRequest();
    setBusy(true);
    setIntent(null);
    setMatches([]);
    try {
      const rules = await api.loadIgnore();
      if (!isCurrentRequest(seq)) return;
      const visible = filterInventory(apps, rules.publishers, rules.names, rules.paths);
      if (!aiEnabled) {
        const { list, intent: ruleIntent } = ruleParseFilter(visible, text);
        setIntent(ruleIntent);
        setMatches(list);
        if (list.length === 0) toast.info(t().copilotNoMatch);
        else toast.info(t().conclusionSourceRule);
        return;
      }
      const allowed = new Set(visible);
      // A publisher rule can hide one installation before the panel receives the visible subset.
      const hidden = new Set(inventory.filter(a => !allowed.has(a)).map(a => a.name.trim().toLowerCase()));
      // Older list responses lack eligibility flags. Retain known conflicts
      // across a filtered refresh while their rule is still in force.
      if (!rules.names.length && !rules.publishers.length && !rules.paths?.length) priorHidden.current.clear();
      for (const name of hidden) priorHidden.current.add(name);
      const sample = sampleApps.filter(a => allowed.has(a) && !a.sampleBlocked && !hidden.has(a.name.trim().toLowerCase()) &&
        (a.sampleBlocked === false || !priorHidden.current.has(a.name.trim().toLowerCase()))).slice(0, 40);
      const names = sample.map(a => a.name);
      const parsed = await api.aiParseIntent(text, names, recipient);
      if (!isCurrentRequest(seq)) return;
      const hit = applyFilter(visible, parsed.filter || {});
      setIntent({ ...parsed, action: parsed.action === "analyze" ? "analyze" : "list" });
      setMatches(hit);
      if (hit.length === 0) toast.info(t().copilotNoMatch);
    } catch (e) {
      if (!isCurrentRequest(seq)) return;
      if (!aiEnabled && e instanceof UnsupportedLocalFilter) {
        setUnsupported(true);
      } else toast.error(formatError(e));
    } finally {
      if (isCurrentRequest(seq)) { busyRef.current = false; setBusy(false); }
    }
  };

  const actionLabel = (a: string) =>
    a === "analyze"
      ? L.copilotActionAnalyze
      : L.copilotActionList;

  return (
    <div style={{ marginBottom: 10, flexShrink: 0 }}>
      <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
        <span
          style={{
            fontSize: 11,
            fontWeight: 650,
            color: "var(--muted)",
            letterSpacing: 0.2,
            flexShrink: 0,
          }}
        >
          {aiEnabled ? <><Deco ch="✦" /> {L.smartFilter}</> : L.localFilterTitle}
        </span>
        <input
          style={{ ...css.input, flex: "1 1 220px", height: 32, minWidth: 180 }}
          placeholder={aiEnabled ? L.copilotInlinePlaceholder : L.localFilterHint}
          value={q}
          onChange={(e) => changeQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== "Enter" || e.defaultPrevented || e.repeat ||
                e.nativeEvent.isComposing || e.nativeEvent.keyCode === 229) return;
            e.preventDefault();
            void parse();
          }}
          aria-label={L.smartFilter}
        />
        <button
          style={{ ...css.btnSm, height: 32 }}
          disabled={busy || !q.trim()}
          onClick={() => void parse()}
        >
          {busy ? L.copilotParsing : aiEnabled ? L.copilotParse : L.localFilterRun}
        </button>
        {intent && (
          <button
            type="button"
            style={{ ...css.btnSm, height: 32 }}
            aria-label={L.panelClose}
            onClick={() => {
              changeQuery(q);
            }}
          >
            <CloseGlyph />
          </button>
        )}
      </div>
      {aiEnabled && recipient && <div className="filter-disclosure">
        <span role="status">{L.filterDisclosure(new URL(recipient.base_url).origin, Math.min(40, sampleApps.length))}</span>
        <button type="button" style={css.btnGhost} onClick={onLocal}>{L.filterLocal}</button>
      </div>}
      <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginTop: 8, alignItems: "center" }}>
        <span style={{ ...css.muted, fontSize: 11.5 }}>{L.smartFilterExamplesTitle}</span>
        {[
          L.smartFilterExample1,
          L.smartFilterExample2,
          ...(aiEnabled ? [L.smartFilterExample3, L.smartFilterExample4] : []),
        ].map((ex) => (
          <button
            key={ex}
            type="button"
            style={{
              ...css.chip,
              fontFamily: "inherit",
              cursor: "pointer",
              background: "var(--surface)",
            }}
            onClick={() => changeQuery(ex)}
          >
            {ex}
          </button>
        ))}
      </div>
      {unsupported && <p style={css.muted} role="status">{L.copilotOfflineUnsupported}</p>}
      {intent && (
        <div
          style={{
            border: "1px solid var(--border)",
            borderRadius: 10,
            padding: "10px 12px",
            background: "var(--surface-2)",
            fontSize: 13,
            lineHeight: 1.5,
            marginTop: 8,
          }}
        >
          <div style={{ fontWeight: 700, marginBottom: 4, display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
            <span>
              {L.copilotPlan} · {actionLabel(intent.action)}
            </span>
            <span
              style={{
                fontSize: 10.5,
                fontWeight: 650,
                color: aiEnabled ? "var(--accent-text)" : "var(--muted)",
                background: aiEnabled ? "var(--accent-soft)" : "var(--surface)",
                border: "1px solid var(--border)",
                borderRadius: 999,
                padding: "1px 7px",
              }}
            >
              {aiEnabled ? L.conclusionSourceAi : L.conclusionSourceRule}
            </span>
          </div>
          <div style={{ color: "var(--muted)" }}>{intent.note || "—"}</div>
          <div style={{ color: "var(--muted)", marginTop: 4 }}>
            {L.colName}: {matches.length} / {apps.length}
            {matches.length > 0 && (
              <span style={{ marginLeft: 8 }}>
                {matches
                  .slice(0, 4)
                  .map((m) => m.name)
                  .join(" · ")}
                {matches.length > 4 ? " …" : ""}
              </span>
            )}
          </div>
          <div
            style={{
              display: "flex",
              gap: 8,
              flexWrap: "wrap",
              marginTop: 10,
            }}
          >
            <button
              style={css.btnSm}
              disabled={matches.length === 0}
              onClick={() => onApplyFilter(matches, intent)}
            >
              {L.copilotApply}
            </button>
            {intent.action === "analyze" && matches[0] && (
              <button style={css.btnSm} onClick={() => onAnalyze(matches[0]!)}>
                {L.copilotRunAnalyze}
              </button>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
