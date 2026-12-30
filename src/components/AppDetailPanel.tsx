import { AppCachePanel } from "./AppCachePanel";
import { SpaceReview } from "./SpaceReview";
import { formatInstallDate } from "../lib/decision";
import { DetailComparison } from "./InstallComparison";
import { installIdentity } from "../lib/batchSelection";
import { useRef, useState } from "react";
import { usePopupMenu } from "../hooks/usePopupMenu";
import { Deco } from "./ui/Glyph";
import { BackButton } from "./ui/BackButton";
import { InstallTrialHistory } from "./InstallTrialHistory";
import type { InstalledApp, ScanResult } from "../types";
import { t, formatSize } from "../i18n";
import { cssStyles as css } from "../styles";
import { InstalledAppIcon } from "./AppIcon";
import { prettyAppName, sourceLabel } from "../lib/format";
import { buildLinkedBuckets, linkedBucketIcon } from "../lib/linkedItems";
import { appKey, scanMatchesApp } from "../lib/appKey";
import { cleanupItemKey } from "../lib/cleanupPlan";
import { bucketItem, isKeepItem, leftoverReasonLine } from "../lib/decision";
import { evidenceText } from "../lib/evidenceText";
import { ToolGlyph } from "./ToolIcons";
import type { LinkedBucketId } from "../lib/linkedItems";
import "./SoftwareDetails.css";

export type UninstallMode = "official" | "deep" | "force";

type Props = {
  labels?: ReturnType<typeof t>;
  app: InstalledApp;
  sizeText: string;
  uninstalling: boolean;
  scan?: ScanResult | null;
  onClose?: () => void;
  onDeepUninstall: (app: InstalledApp) => void;
  onAnalyze: (app: InstalledApp) => void;
  onOfficialOnly?: (app: InstalledApp) => void;
  onForceClean?: (app: InstalledApp) => void;
  onOpenPath?: (path: string) => void;
  onDrillDown?: (bucket: LinkedBucketId) => void;
};

/** Fixed right-hand detail column (not a modal drawer). */
export function AppDetailPanel({
  labels: L = t(),
  app,
  sizeText,
  uninstalling,
  scan,
  onClose,
  onDeepUninstall,
  onAnalyze,
  onOfficialOnly,
  onForceClean,
  onOpenPath,
  onDrillDown,
}: Props) {
  const [menuOpen, setMenuOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const menuBtnRef = useRef<HTMLButtonElement | null>(null);
  const name = prettyAppName(app.name, app.source);
  const hasCmd = Boolean((app.quiet_uninstall_string || app.uninstall_string || "").trim());
  const matchingScan = scan && scanMatchesApp(scan, app) ? scan : null;
  const buckets = matchingScan ? buildLinkedBuckets(matchingScan.items, app) : [];
  const priorityItems = matchingScan ? [
    ...matchingScan.items.filter(isKeepItem),
    ...matchingScan.items.filter(item => bucketItem(item) === "suggest"),
  ].slice(0, 2) : [];
  const hasPriority = priorityItems.length > 0;
  const source = sourceLabel(app.source, L);
  const subtitle = [app.publisher || "—", app.version || "—", ...(hasPriority ? [source] : [])].join(" · ");
  const measured = matchingScan?.items.find(item => item.kind === "dir" &&
    item.evidence?.some(evidence => evidence.code === "install_location") && item.size_kb != null);
  const measuredSize = measured?.size_kb != null
    ? measured.size_capped ? L.detailSizeFloor(formatSize(measured.size_kb)) : formatSize(measured.size_kb)
    : app.estimated_size_kb <= 0 && sizeText !== "—" ? sizeText : null;
  const measuredPath = measuredSize ? measured?.path || app.install_location : "";
  const registeredSize = app.estimated_size_kb > 0 ? formatSize(app.estimated_size_kb) : "—";

  const closeMenu = (restoreFocus: boolean) => {
    setMenuOpen(false);
    if (restoreFocus) menuBtnRef.current?.focus();
  };

 // shared popup-menu behavior (open → first item, arrow/Home/End
 // roam, Escape with focus return, outside close) — same source as AppRow.
  usePopupMenu({
    open: menuOpen,
    menuRef,
    triggerRef: menuBtnRef,
    onClose: closeMenu,
  });

  const runDeep = () => onDeepUninstall(app);

  const infoRows: { label: string; value: string; mono?: boolean; action?: boolean }[] = [
    { label: L.detailPath, value: app.install_location || "—", mono: true, action: true },
    { label: L.detailDate, value: formatInstallDate(app.install_date) || "—" },
  ];

  const menuItems: { label: string; onClick: () => void; danger?: boolean }[] = [
    ...(onOfficialOnly ? [{ label: L.drawerOfficial, onClick: () => onOfficialOnly(app) }] : []),
    ...(onForceClean ? [{ label: L.rowForceClean, onClick: () => onForceClean(app), danger: true }] : []),
  ];

  return (
    <aside style={{ ...css.panelShell, overflow: "hidden auto", width: "var(--detail-width, clamp(340px, 30vw, 440px))", borderRadius: 14 }} className="software-detail" aria-label={name}
      data-priority={hasPriority || undefined}>
      <div className="software-detail-identity" data-long={name.length > 30 && onClose ? true : undefined} style={{ ...css.panelHeader, ...(name.length > 30 && onClose ? {display:"grid",gridTemplateColumns:"46px minmax(0, 1fr)",gap:8}:{}), padding: hasPriority ? "6px 14px" : "20px 18px" }}>
        <span className="software-badge"><InstalledAppIcon app={app} /></span>
        <div style={{ flex: 1, minWidth: 0 }}>
          <div style={{ fontWeight: 650, fontSize: 16, lineHeight: 1.4, overflowWrap: "anywhere" }}>{name}</div>
          <div className="software-detail-subtitle" style={{ ...css.muted, marginTop: hasPriority ? 2 : 5, fontSize: 11.5 }} title={subtitle}>
            {subtitle}
          </div>
        </div>
        {onClose && <BackButton className="software-detail-back" onClick={onClose} label={scan ? L.navBack : L.returnSoftwareList} />}
      </div>

      <div style={{ ...css.panelBody, flex: "0 0 auto", overflow: "visible", padding: hasPriority ? "8px 14px" : "18px" }}>
        <SpaceReview path={app.install_location}/>
        <div className="software-detail-capacity">
          <div className="software-detail-metrics">
            <span className="software-detail-caption">{measuredSize ? L.detailMeasuredSize : L.detailRegisteredSize}</span>
            <strong className="software-detail-size">{measuredSize ?? registeredSize}</strong>
            <span className="software-detail-caption">
              {measuredSize ? L.detailRegisteredSize : L.detailMeasuredSize} {measuredSize ? registeredSize : L.detailUnmeasured}
            </span>
            {measuredPath && <details className="software-detail-scope">
              <summary>{L.detailMeasurementScope}</summary>
              <code className="software-detail-path">{measuredPath}</code>
            </details>}
          </div>
          {!hasPriority && <span className="software-detail-source" title={`${L.detailSource}: ${source}`}>{source}</span>}
        </div>
        {hasPriority && <section className="software-detail-priority" aria-label={L.detailPriorityItems}>
          <h3 className="software-detail-section">{L.detailPriorityItems}</h3>
          {priorityItems.map(item => (
            <details key={cleanupItemKey(item)}>
              <summary>
                <span>{item.path.replace(/[\\/]+$/, "").split(/[\\/]/).at(-1) || item.path}</span>
                <span className="software-detail-priority-reason">{leftoverReasonLine(item, L)}</span>
              </summary>
              <code className="software-detail-path">{item.path}</code>
              {item.evidence.length > 0 && <ul>
                {item.evidence.map((raw, index) => {
                  const evidence = evidenceText(raw);
                  return <li key={`${raw.code}-${index}`}>{evidence.label}{evidence.detail && ` · ${evidence.detail}`}</li>;
                })}
              </ul>}
            </details>
          ))}
        </section>}
        <div className="software-detail-actions">
          <button
            style={{
              ...css.btn,
              flex: "1 1 auto",
              height: 38,
              background: "var(--accent)",
              color: "var(--accent-ink)",
              opacity: uninstalling ? 0.5 : 1,
            }}
            disabled={uninstalling}
            onClick={() => onAnalyze(app)}
          >
            {L.detailInspect}
          </button>
          <button
            style={{ ...css.btnGhost, height: 38 }}
            disabled={!hasCmd || uninstalling}
            onClick={runDeep}
          >
            {uninstalling ? L.uninstalling : L.detailUninstall}
          </button>
          {menuItems.length > 0 && <div style={{ position: "relative" }}>
            <button
              ref={menuBtnRef}
              style={{ ...css.btnGhost, height: 38, width: 32, padding: 0 }}
              aria-label={L.rowMore}
              aria-haspopup="menu"
              aria-expanded={menuOpen}
              disabled={uninstalling}
              onClick={() => setMenuOpen((v) => !v)}
            >
              <Deco ch="⋯" />
            </button>
            {menuOpen && (
              <div
                ref={menuRef}
                role="menu"
                style={{
                  position: "absolute",
                  right: 0,
                  top: 40,
                  zIndex: 20,
                  minWidth: 148,
                  background: "var(--surface-elevated)",
                  border: "1px solid var(--border)",
                  borderRadius: 8,
                  boxShadow: "var(--shadow-float)",
                  padding: 4,
                }}
              >
                {menuItems.map((m) => (
                  <button
                    key={m.label}
                    role="menuitem"
                    style={{
                      display: "block",
                      width: "100%",
                      textAlign: "left",
                      border: "none",
                      background: "transparent",
                      padding: "8px 10px",
                      borderRadius: 6,
                      cursor: "pointer",
                      fontSize: 13,
                      color: m.danger ? "var(--danger)" : "var(--fg)",
                    }}
                    onClick={() => {
                      closeMenu(true);
                      m.onClick();
                    }}
                  >
                    {m.label}
                  </button>
                ))}
              </div>
            )}
          </div>}
        </div>
        <div
          style={{
            marginBottom: 12,
            fontSize: 12,
            color: "var(--muted)",
            lineHeight: 1.45,
          }}
        >
          {hasCmd ? L.deepUninstallExpect : L.detailNoUninstall}
        </div>
        <details className="software-detail-choices">
          <summary>{L.uninstallChoices}</summary>
          <dl>
            <dt>{L.detailUninstall}</dt><dd>{L.deepUninstallEffect}</dd>
            <dt>{L.drawerOfficial}</dt><dd>{L.officialUninstallEffect}</dd>
            <dt>{L.rowForceClean}</dt><dd>{L.forceCleanEffect}</dd>
          </dl>
        </details>

        <AppCachePanel key={"cache-"+installIdentity(app)} app={app} disabled={uninstalling}/>
        <DetailComparison key={installIdentity(app)} rowKey={appKey(app)} />
        <details className="software-detail-info">
        <summary className="software-detail-section">{L.basicInfo}</summary>
        <div style={{ padding: "4px 0" }}>
          {infoRows.map((r) => (
            <div key={r.label} style={css.detailRow}>
              <span style={{ ...css.muted, width: 64, flexShrink: 0 }}>{r.label}</span>
              <span
                  className={r.mono ? "software-detail-path" : undefined}
                style={{
                  flex: 1,
                  minWidth: 0,
                  fontFamily: r.mono ? "var(--mono)" : undefined,
                  fontSize: 13,
                }}
                title={r.value}
              >
                {r.value}
              </span>
              {r.action && app.install_location && (
                <button
                  style={{ ...css.btnGhost, height: 24, padding: "0 8px", fontSize: 11 }}
                  aria-label={L.openLocation}
                  onClick={() => onOpenPath?.(app.install_location)}
                >
                  <span aria-hidden>⧉</span>
                </button>
              )}
            </div>
          ))}
        </div>
        </details>

        <div className="software-detail-section">{L.linkedItems}</div>
        {buckets.length === 0 ? (
          <div style={{ ...css.muted, marginBottom: 12, fontSize: 12, lineHeight: 1.5 }}>
            {matchingScan ? L.leftoversNone : L.linkedNotScanned}
          </div>
        ) : (
          <div className="software-detail-linked">
            {buckets.map((b) => {
              const label =
                b.id === "programFiles"
                  ? L.linkedProgramFiles
                  : b.id === "configFiles"
                    ? L.linkedConfigFiles
                    : b.id === "registry"
                      ? L.linkedRegistry
                      : b.id === "shortcuts"
                        ? L.linkedShortcuts
                        : b.id === "startup"
                          ? L.linkedStartup
                          : L.linkedOther;
              const icon = linkedBucketIcon(b.id);
              return (
                <button
                  key={b.id}
                  type="button"
                  className="software-detail-linked-row"
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 10,
                    width: "100%",
                    padding: "12px 0",
                    border: "none",
                    fontSize: 13,
                    background: "transparent",
                    cursor: onDrillDown ? "pointer" : "default",
                    textAlign: "left",
                    color: "var(--fg)",
                  }}
                  onClick={() => onDrillDown?.(b.id)}
                >
                  <span style={{ width: 18, flexShrink: 0, display: "flex" }} aria-hidden>
                    <ToolGlyph name={icon} />
                  </span>
                  <span style={{ flex: 1 }}>{label}</span>
                  <span style={{ fontFamily: "var(--mono)", color: "var(--muted)" }}>
                    {L.itemCount(b.count)}
                  </span>
                  <span style={{ color: "var(--muted)" }}>›</span>
                </button>
              );
            })}
          </div>
        )}

        {(app.registry_key || app.install_location) && <InstallTrialHistory key={appKey(app)} app={app} />}
      </div>
    </aside>
  );
}
