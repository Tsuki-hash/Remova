import { useState } from "react";
import { t } from "../i18n";
import { api } from "../lib/api";
import { toast } from "../lib/toast";
import type { WindowTarget } from "../types";

declare const __APP_VERSION__: string;

/** Compose only from fixed categories. Window labels, paths and diagnostics stay local. */
export function WindowFeedback({ state }: { state: WindowTarget["state"] }) {
  const L = t();
  const categories = [L.wfVersion, L.winHost, L.wfStartup, L.wfReason];
  const [category, setCategory] = useState(state === "host_only" ? 1 : state === "matched" ? 0 : 3);
  const [body, setBody] = useState("Remova " + __APP_VERSION__ + "\n" + L.windowIdentify + " · " + state);
  const open = () => {
    const query = new URLSearchParams({ title: L.windowIdentify + " · " + categories[category], body });
    void api.openPath("https://github.com/Tsuki-hash/Remova/issues/new?" + query.toString())
      .catch(() => toast.error(t().wfFailed));
  };
  return <details className="window-feedback">
    <summary>{L.wfAction}</summary>
    <p>{L.wfHint}</p>
    <select aria-label={L.wfType} value={category} onChange={e => setCategory(Number(e.target.value))}>
      {categories.map((label,i) => <option key={i} value={i}>{label}</option>)}
    </select>
    <textarea aria-label={L.wfPreview} value={body} onChange={e => setBody(e.target.value)} rows={3} maxLength={400}/>
    <button type="button" onClick={open}>{L.wfOpen}</button>
  </details>;
}
