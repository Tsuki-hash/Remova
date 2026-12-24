import { ToolGlyph } from "./ToolIcons";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";

const KEY = "remova_onboarded_v1";

/** Whether the first-run safety card was already dismissed. */
export function loadOnboarded(): boolean {
  try {
    return localStorage.getItem(KEY) === "seen";
  } catch {
    // Storage disabled — treat as seen so the card never pesters a broken setup.
    return true;
  }
}

export function markOnboarded() {
  try {
    localStorage.setItem(KEY, "seen");
  } catch {
    // Session-only dismissal is fine; the card just reappears next launch.
  }
}

/**
 * One-time, non-blocking safety-model card above the software list. Three
 * principles only; the full story lives in the features themselves. Reopenable
 * from Settings & help without clearing the persisted flag.
 */
export function OnboardingCard({ onClose, onStart, onReturn, guide }: {
  onClose: () => void;
  onStart?: () => void;
  onReturn?: () => void;
  guide?: {
    active: boolean;
    onSoftware: boolean;
    busy: boolean;
    selected: boolean;
    scanned: boolean;
    report: { dry_run: boolean } | null;
  };
}) {
  const L = t();
  const step = guide?.active
    ? guide.report && !guide.report.dry_run ? "result"
      : guide.scanned || guide.report?.dry_run ? "confirm"
      : guide.selected ? "inspect" : "choose"
    : undefined;
  const steps = {
    choose: L.guideChoose,
    inspect: L.guideInspect,
    confirm: L.guideConfirm,
    result: L.guideResult,
  };
  return (
    <section
      aria-label={L.onboardingTitle}
      style={{ ...css.card, padding: 16, marginBottom: 10 }}
    >
      <strong className="remova-guide-title"><ToolGlyph name="shield" size={21} />{step ? L.guideTitle : L.onboardingTitle}</strong>
      <p style={{ ...css.muted, margin: "6px 0 6px" }} role={step ? "status" : undefined}>
        {step ? steps[step] : L.onboardingIntro}
      </p>
      {!step && <ul style={{ margin: 0, paddingLeft: 18, display: "grid", gap: 4 }}>
        <li>{L.onboardingPoint1}</li>
        <li>{L.onboardingPoint2}</li>
        <li>{L.onboardingPoint3}</li>
      </ul>}
      <div style={{ display: "flex", justifyContent: "flex-end", flexWrap: "wrap", gap: 8, marginTop: 10 }}>
        {!step && onStart && <button type="button" style={css.btn} onClick={onStart} disabled={guide?.busy}>{L.guideStart}</button>}
        {step && !guide?.onSoftware && onReturn && <button type="button" style={css.btn} onClick={onReturn}>{L.guideReturn}</button>}
        <button
          type="button"
          style={css.btnGhost}
          onClick={onClose}
        >
          {step === "result" ? L.guideFinish : step ? L.guideStop : L.onboardingDismiss}
        </button>
      </div>
    </section>
  );
}
