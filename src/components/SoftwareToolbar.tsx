import { useEffect, useRef, useState, type Ref } from "react";
import { PageActions } from "./PageActions";
import { SearchBox } from "./ui/SearchBox";
import { ToolGlyph } from "./ToolIcons";
import "./SoftwareToolbar.css";
import { Deco } from "./ui/Glyph";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import type { CategoryId, SortCol, SortSoftware } from "../lib/categories";

export type { CategoryId };

/** Search, saved filters and explicit batch mode share the same inventory. */
export function SoftwareToolbar({
  searchRef, batchRef,
  compact, batchMode, stats, onClearFilter, onShowOverview, onToggleBatch, onOpenMonitor, onInspectFolder, onOpenRadar,
  q,
  category,
  sortCol,
  sortDesc,
  sortBy,
  estimating,
  scanning,
  aiEnabled,
  smartFilterOpen,
  filterId,
  filterRef,
  onShowInspector,
  onShowInventory,
  onQuery,
  onCategory,
  onStopEstimate,
  onOpenAi,
  onToggleSmartFilter,
}: {
  searchRef?: Ref<HTMLInputElement>;
  batchRef?: Ref<HTMLButtonElement>;
  compact?: boolean;
  onClearFilter?: () => void;
  onShowOverview?: () => void;
  batchMode?: boolean;
  stats?: { total: number; recent: number; large: number };
  onToggleBatch?: () => void;
  onOpenMonitor?: () => void;
  onInspectFolder?: () => void;
  onOpenRadar?: () => void;
  q: string;
  category: CategoryId;
  sortCol: SortCol;
  sortDesc: boolean;
  sortBy: SortSoftware;
  estimating: boolean;
  scanning: boolean;
  aiEnabled: boolean;
  smartFilterOpen: boolean;
  filterId?:string;
  filterRef?:Ref<HTMLButtonElement>;
  onShowInspector?: () => void;
  onShowInventory?: () => void;
  onQuery: (v: string) => void;
  onCategory: (id: CategoryId) => void;
  onStopEstimate: () => void;
  onOpenAi: () => void;
  onToggleSmartFilter: () => void;
}) {
  const L = t();
  const sortOptions = [
    [null, false, L.softwareSortDefault],
    ["name", false, L.softwareSortName],
    ["name", true, L.softwareSortNameReverse],
    ["size", true, L.softwareSortSize],
    ["size", false, L.softwareSortSizeReverse],
    ["date", true, L.softwareSortDate],
    ["date", false, L.softwareSortDateReverse],
  ] as const;
  const currentSort = sortOptions.findIndex(([column, descending]) => column === sortCol && descending === sortDesc);
  const menu = useRef<HTMLDetailsElement>(null);
  const [guideOpen, setGuideOpen] = useState(false);
  const guideButton = useRef<HTMLButtonElement>(null);
  const dismissGuide = () => {
    setGuideOpen(false);
    guideButton.current?.focus({ preventScroll: true });
  };
  const guideRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const close = (event: Event) => {
      const root = menu.current;
      if (root?.open && event.target instanceof Node && !root.contains(event.target)) root.open = false;
    };
    document.addEventListener("pointerdown", close);
    document.addEventListener("focusin", close);
    return () => {
      document.removeEventListener("pointerdown", close);
      document.removeEventListener("focusin", close);
    };
  }, []);
  useEffect(() => {
    if (!guideOpen) return;
    const onDown = (e: MouseEvent) => {
      if (guideRef.current && !guideRef.current.contains(e.target as Node)) {
        setGuideOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (guideRef.current?.contains(document.activeElement)) dismissGuide();
        else setGuideOpen(false);
      }
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [guideOpen]);

  return (
    <div className="software-toolbar">
      <PageActions>
        <div className="page-search">
          <SearchBox ref={searchRef} placeholder={L.search} value={q} onChange={e => onQuery(e.target.value)}
            aria-label={L.search} />
          {onShowInspector && <button type="button" onClick={onShowInspector} title={L.windowIdentify} aria-label={L.windowIdentify}>
            <ToolGlyph name="target" />
          </button>}
        </div>
        {onToggleBatch && <button ref={batchRef} type="button" className="page-action" aria-pressed={batchMode} onClick={onToggleBatch}>
          {batchMode ? L.batchExit : L.batchMode}
        </button>}
        <details className="software-more" ref={menu} onKeyDown={event => {
          if (event.key === "Escape" && event.currentTarget.open) {
            event.currentTarget.open = false;
            event.currentTarget.querySelector("summary")?.focus();
            event.stopPropagation();
          }
        }}>
          <summary aria-label={L.moreBrowseTools} title={L.moreBrowseTools}>•••</summary>
          <div onClickCapture={event => {
            const root = menu.current;
            if (!root || !(event.target instanceof Element) || !event.target.closest("button")) return;
            root.querySelector("summary")?.focus({ preventScroll: true });
            root.open = false;
          }}>
            {onShowOverview && <button type="button" onClick={onShowOverview}><ToolGlyph name="apps" />{L.checkupTitle}</button>}
            {onShowInventory && <button type="button" onClick={onShowInventory}><ToolGlyph name="compare" />{L.inventoryTitle}</button>}
            {onOpenMonitor && <button type="button" onClick={onOpenMonitor}><ToolGlyph name="monitor" />{L.monitorInstall}</button>}
            {onInspectFolder && <button type="button" onClick={onInspectFolder}><ToolGlyph name="folder" />{L.spaceFiles}</button>}
            {onOpenRadar && <button type="button" onClick={onOpenRadar}><ToolGlyph name="disk" />{L.diskRadarShortcut}</button>}
            <button type="button" onClick={onOpenAi} aria-description={aiEnabled ? L.aiEnabledChip : L.aiDisabledChip} title={aiEnabled ? L.aiEnabledChip : L.aiDisabledChip}>
              <ToolGlyph name="ai" />{L.aiSettings}
            </button>
          </div>
        </details>
      </PageActions>
      {!compact && <div className="remova-software-categories" role="group" aria-label={L.softwareCategories}>
        {([["all", L.catAll, "apps", stats?.total], ["recent", L.catRecent, "history", stats?.recent],
          ["large", L.catLarge, "drive", stats?.large]] as const).map(([id, label, icon, count]) =>
          <button key={id} type="button" data-filter={id} aria-pressed={!onClearFilter && category === id} onClick={() => onCategory(id)}>
            <span><ToolGlyph name={icon} size={19} /></span>{label}<strong>{count ?? "—"}</strong>
          </button>)}
      </div>}
      <div className="software-filters">
      {onClearFilter && <button type="button" className="filter-reset" onClick={onClearFilter}>{L.clearSoftwareSearch} ×</button>}
      <button
        type="button"
        ref={filterRef}
        aria-controls={smartFilterOpen ? filterId : undefined}
        onClick={onToggleSmartFilter}
        title={L.smartFilterHint}
        aria-expanded={smartFilterOpen}
      >
        <ToolGlyph name="filter" />
        {smartFilterOpen ? L.smartFilterOpen : L.smartFilter}
      </button>
        <select
          aria-label={L.softwareSort}
          style={{ ...css.input, minWidth: 0, maxWidth: "100%", height: 34, flex: "0 1 auto" }}
          value={Math.max(0, currentSort)}
          onChange={event => {
            const choice = sortOptions[Number(event.currentTarget.value)];
            if (choice) sortBy(choice[0], choice[1]);
          }}
        >
          {sortOptions.map(([, , label], index) => <option key={label} value={index}>{label}</option>)}
        </select>
        <div ref={guideRef} style={{ position: "relative", flexShrink: 0 }}>
          <button
            type="button"
            ref={guideButton}
            aria-label={L.guided}
            aria-expanded={guideOpen}
            title={L.guided}
            onClick={() => setGuideOpen((v) => !v)}
            style={{
              width: 22,
              height: 22,
              borderRadius: 999,
              border: "1px solid var(--border)",
              background: guideOpen ? "var(--accent-soft)" : "transparent",
              color: guideOpen ? "var(--accent)" : "var(--muted)",
              display: "grid",
              placeItems: "center",
              cursor: "pointer",
              fontSize: 12,
              lineHeight: 1,
              padding: 0,
            }}
          >
            <Deco ch="ⓘ" />
          </button>
          {guideOpen && (
            <div
              role="note"
              aria-label={L.guided}
              style={{
                position: "absolute",
                top: 28,
                right: 0,
                zIndex: 40,
                width: 280,
                padding: "10px 12px",
                borderRadius: 10,
                border: "1px solid var(--border)",
                background: "var(--surface)",
                boxShadow: "0 8px 24px rgba(0,0,0,.12)",
                fontSize: 13,
                lineHeight: 1.55,
                color: "var(--fg)",
              }}
            >
              <div style={{ marginBottom: 8, fontWeight: 600 }}>{L.guided}</div>
              {/* real onboarding steps instead of an empty popover. */}
              <ol style={{ margin: "0 0 10px", paddingLeft: 18, display: "grid", gap: 6 }}>
                <li>{L.guideStep1}</li>
                <li>{L.guideStep2}</li>
                <li>{L.guideStep3}</li>
              </ol>
              <p style={{ margin: "0 0 10px", color: "var(--muted)" }}>{L.guideTools}</p>
              <button
                type="button"
                style={{ ...css.btnSm, height: 26, width: "100%" }}
                onClick={dismissGuide}
              >
                {L.closeGuide}
              </button>
            </div>
          )}
        </div>
        {estimating && (
          <button style={{ ...css.btnSm, height: 32 }} title={L.stopEstimateHint} onClick={onStopEstimate}>
            {L.stopEstimate}
          </button>
        )}
        {scanning && <span style={{ ...css.muted, flexShrink: 0 }}>{L.analyzing}</span>}
      </div>
    </div>
  );
}
