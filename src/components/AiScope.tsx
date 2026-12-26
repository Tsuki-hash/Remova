import { t } from "../i18n";
import type { NarrativeTarget } from "../lib/modelTarget";
import { cssStyles as css } from "../styles";

export type NarrativeView = {
  aiRecipient?: NarrativeTarget | null;
  aiExplainCount?: number;
  aiReportAvailable?: boolean;
  aiReportError?: string | null;
};

/** The same validated destination and preference travel with the command. */
export function AiScope({ recipient, scan }: {
  recipient: NarrativeTarget;
  scan?: { risk: number; explain: number };
}) {
  const L = t();
  const url = new URL(recipient.base_url);
  const local = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  return <details style={{ ...css.muted, marginBlock: 6, overflowWrap:"anywhere" }}>
    <summary style={{ cursor:"pointer" }}>
      <span>{L.aiScopeReceiver(local, url.origin)}</span> ·{" "}
      <span>{recipient.allow_cloud_paths ? L.aiScopeMasked : L.aiScopeNoPaths}</span>
    </summary>
    <div>{recipient.provider} · {recipient.model}</div>
    {scan ? <>
      <div>{L.aiScopeRisk(scan.risk)}</div>
      <div>{L.aiScopeExplain(scan.explain)}</div>
    </> : <div>{L.aiScopeReport}</div>}
  </details>;
}
