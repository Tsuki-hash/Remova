import { forwardRef, type ComponentPropsWithoutRef } from "react";
import { ToolGlyph, type ToolIconName } from "./ToolIcons";

export type ToolId =
  | "software" | "inspector" | "inventory" | "inspect" | "pending" | "batch" | "filter"
  | "startup" | "services" | "tasks" | "settings" | "regen"
  | "history"
  | "restore"
  | "force"
  | "orphan"
  | "monitor"
  | "ignore"
  | "shell"
  | "releases"
  | "open-releases"
  | "discussions"
  | "feedback"
  | "csv"
  | "report"
  | "ai"
  | "installers"
  | "diskradar"
  | "toolcache"
  | "broken"
  | "firewall"
  | "onboarding"
  | "diskoverview"
  | "cliglobals"
  | "migrate"
  | "traces"
  | "vectors"
  | "msi"
  | "toolaudit";

export type ToolItem = {
  id: ToolId;
  title: string;
  desc: string;
  action: () => void;
  badge?: string;
  disabled?: boolean;
  directAction?: boolean;
  pendingText?: string;
};

const icons = {
  software: "apps", inspector: "target", inventory: "compare", inspect: "folder", pending: "inbox",
  batch: "task-multiple", filter: "ai", startup: "startup", services: "services", tasks: "tasks",
  settings: "settings", regen: "refresh",
  history: "history", restore: "restore", force: "force", orphan: "orphan", monitor: "target",
  ignore: "whitelist", shell: "task-command", releases: "update", "open-releases": "installers",
  discussions: "feedback", feedback: "feedback", csv: "file", report: "report", ai: "ai", installers: "installers",
  diskradar: "disk", toolcache: "cleanup", broken: "broken-link", firewall: "shield",
  onboarding: "report", diskoverview: "drive", cliglobals: "task-command", migrate: "migrate",
  traces: "trail", vectors: "layers", msi: "package", toolaudit: "services",
} satisfies Record<ToolId, ToolIconName>;

function ToolIcon({ tool, large }: { tool: ToolId; large?: boolean }) {
  return (
    <span className="remova-tool-icon" data-tool={tool} aria-hidden>
      <ToolGlyph name={icons[tool]} size={large ? 25 : 19} />
    </span>
  );
}

export const ToolTitle = forwardRef<HTMLHeadingElement, ComponentPropsWithoutRef<"h2"> & { tool: ToolId }>(
  function ToolTitle({ tool, children, ...props }, ref) {
    return <h2 {...props} ref={ref} className="remova-tool-title"><ToolIcon tool={tool} large />{children}</h2>;
  },
);

export function ToolEmpty({ children }: { children: string }) {
  return <div className="remova-tool-empty"><ToolGlyph name="inbox" size={30} />{children}</div>;
}

export function ToolCard({
  item,
  active,
  quick = false,
  primary = false,
}: {
  item: ToolItem;
  active: boolean;
  quick?: boolean;
  primary?: boolean;
}) {
  const description = item.pendingText ?? item.desc;
  return (
    <button
      disabled={item.disabled}
      className="remova-tool-card"
      data-quick={quick || undefined}
      data-primary={primary || undefined}
      type="button"
      title={quick ? undefined : description}
      aria-label={item.title}
      aria-description={item.badge ? `${description} · ${item.badge}` : description}
      aria-expanded={item.directAction ? undefined : active}
      aria-controls={active ? "remova-more-tool-panel" : undefined}
      aria-disabled={!!item.pendingText || undefined}
      aria-busy={!!item.pendingText || undefined}
      onClick={item.pendingText ? undefined : item.action}
    >
      <ToolIcon tool={item.id} large={quick} />
      <span className="remova-tool-label">
        <span className="remova-tool-name">
          <strong>{item.title}</strong>
          {item.badge && (
            <span
              style={{
                fontSize: 10.5,
                fontWeight: 650,
                letterSpacing: 0.2,
                color: "var(--accent-text)",
                background: "var(--accent-soft)",
                borderRadius: 999,
                padding: "1px 7px",
              }}
            >
              {item.badge}
            </span>
          )}
        </span>
        {quick && <span className="remova-tool-description">{description}</span>}
      </span>
      <ToolGlyph name="arrow" size={16} />
    </button>
  );
}
