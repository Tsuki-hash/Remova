import { useEffect, useRef, useState, type Ref } from "react";
import { SearchBox } from "./ui/SearchBox";
import { ToolGlyph } from "./ToolIcons";
import "./SoftwareToolbar.css";
import { Deco } from "./ui/Glyph";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import type { CategoryId, SortCol, SortSoftware } from "../lib/categories";

export type { CategoryId };

/** Beginner toolbar: search + 3 plain filters (store/desktop live in meta only). */
export function SoftwareToolbar({
  searchRef,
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
  ] as const;
  const currentSort = sortOptions.findIndex(([column, descending]) => column === sortCol && descending === sortDesc);
  const [guideOpen, setGuideOpen] = useState(false);
  const guideRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!guideOpen) return;
    const onDown = (e: MouseEvent) => {
      if (guideRef.current && !guideRef.current.contains(e.target as Node)) {
        setGuideOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setGuideOpen(false);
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
      <SearchBox
        ref={searchRef}
        placeholder={L.search}
        value={q}
        onChange={(e) => onQuery(e.target.value)}
        aria-label={L.search}
      />
      {onShowInspector && <button className="software-identify" type="button" onClick={onShowInspector}>
        <ToolGlyph name="target" />{L.windowIdentify}
      </button>}
      {onShowInventory && <button type="button" onClick={onShowInventory}>
        <ToolGlyph name="compare" />{L.inventoryTitle}
      </button>}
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
      <button
        type="button"
        onClick={onOpenAi}
        aria-label={aiEnabled ? L.aiEnabledChip : L.aiDisabledChip}
        title={aiEnabled ? L.aiEnabledChip : L.aiDisabledChip}
        data-enabled={aiEnabled || undefined}
      >
        <ToolGlyph name="ai" />
      </button>
      <div className="software-filters">
        <div className="remova-software-categories remova-segmented" role="group" aria-label={L.softwareCategories}>
          {(
            [
              ["all", L.catAll],
              ["large", L.catLarge],
              ["recent", L.catRecent],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              aria-pressed={category === id}
              onClick={() => onCategory(id)}
            >
              {label}
            </button>
          ))}
        </div>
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
                onClick={() => setGuideOpen(false)}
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
