import { useLayoutEffect, useRef, type RefObject } from "react";

export const dialogLayer = {
  popup: 8000,
  overview: 8500,
  confirm: 8600,
  closeChoice: 8700,
  update: 10000,
};

const FOCUSABLE =
  'button, [href], input:not([type="hidden"]), select, textarea, summary, [tabindex]';

type Dialog = {
  element: HTMLElement;
  layer: number;
  previousFocus: HTMLElement | null;
  escape: () => void;
};

const dialogs: Dialog[] = [];
const popupMenus = new Map<HTMLElement, HTMLElement | null>();
let pageFocus: HTMLElement | (() => void) | null = null;

/** A control replaced behind a dialog must wait for the last dialog to close. */
export function replaceDialogOpener(opener: HTMLElement, restore: () => void) {
  if (pageFocus === opener) pageFocus = restore;
}

/** A page transition takes focus from the closing dialog. Other dialogs
 * must still restore their own opener. */
export function releaseDialogOpener(element: HTMLElement | null, fallback?: () => void) {
  if (dialogs.length !== 1 || dialogs[0]?.element !== element) return;
  const opener = pageFocus;
  pageFocus = null;
  if (typeof opener === "function") return opener;
  if (opener || fallback) return () => {
    if (opener?.isConnected) opener.focus();
    if (!opener || document.activeElement !== opener) fallback?.();
  };
}

function topDialog() {
  return dialogs.reduce<Dialog | undefined>((top, dialog) =>
    !top || dialog.layer >= top.layer ? dialog : top, undefined);
}

function firstSummary(details: Element | null) {
  return details?.matches("details") ? details.querySelector(":scope > summary") : null;
}

function focusableItems(element: HTMLElement) {
  const hasLayout = element.getClientRects().length > 0;
  return Array.from(element.querySelectorAll<HTMLElement>(FOCUSABLE)).filter((item) => {
    const nativeSummary = !item.hasAttribute("tabindex") && firstSummary(item.parentElement) === item;
    if ((!nativeSummary && item.tabIndex < 0) || item.matches(":disabled") ||
      item.closest('[hidden], [inert], [aria-hidden="true"]')) return false;
    if (hasLayout && (!item.getClientRects().length || getComputedStyle(item).visibility !== "visible")) return false;
    for (let details = item.closest("details:not([open])"); details;
      details = details.parentElement?.closest("details:not([open])") ?? null) {
      if (!firstSummary(details)?.contains(item)) return false;
    }
    return true;
  });
}

function focusDialog(dialog: Dialog, preferred?: HTMLElement | null) {
  const items = focusableItems(dialog.element);
  const target = preferred && items.includes(preferred) ? preferred : items.find(item => item.hasAttribute("data-initial-focus")) ?? items[0] ?? dialog.element;
  target.focus();
}

function handleKeyDown(event: KeyboardEvent) {
  const top = topDialog();
  if (!top) return;
  if (event.key === "Escape") {
    // A non-empty search inside the top dialog owns its first Escape.
    if (event.isComposing || (event.target instanceof HTMLInputElement && event.target.dataset.escapeClear &&
        event.target.value && top.element.contains(event.target))) return;
    event.preventDefault();
    event.stopPropagation();
    if (!event.repeat) top.escape();
    return;
  }
  if (event.key !== "Tab") return;
  const items = focusableItems(top.element);
  const index = items.findIndex((item) => item === document.activeElement);
  const active = document.activeElement;
  // Programmatic focus on a result heading should enter its own controls.
  if (index < 0 && active && top.element.contains(active) && active !== top.element) {
    const direction = event.shiftKey ? Node.DOCUMENT_POSITION_PRECEDING : Node.DOCUMENT_POSITION_FOLLOWING;
    for (const item of event.shiftKey ? [...items].reverse() : items) {
      if (!(active.compareDocumentPosition(item) & direction)) continue;
      event.preventDefault();
      item.focus();
      if (document.activeElement === item) return;
    }
  }
  if (index < 0 || (event.shiftKey ? index === 0 : index === items.length - 1)) {
    event.preventDefault();
    const target = event.shiftKey ? items.at(-1) : items[0];
    (target ?? top.element).focus();
  }
}

function containFocus(event: FocusEvent) {
  const top = topDialog();
  if (top && event.target instanceof Node && !top.element.contains(event.target)) {
    focusDialog(top);
  }
}

function setCovered(element: HTMLElement, covered: boolean) {
  element.toggleAttribute("inert", covered);
  if (covered) element.setAttribute("aria-hidden", "true");
  else element.removeAttribute("aria-hidden");
}

function updatePopupMenus() {
  const top = topDialog();
  for (const [menu, trigger] of popupMenus) {
    setCovered(menu, Boolean(top && !top.element.contains(menu) && !top.element.contains(trigger)));
  }
}

export function registerPopupMenu(menu: HTMLElement, trigger: HTMLElement | null) {
  popupMenus.set(menu, trigger);
  updatePopupMenus();
  return () => {
    popupMenus.delete(menu);
    setCovered(menu, false);
  };
}

export function useDialogFocus(
  open: boolean,
  containerRef: RefObject<HTMLElement | null>,
  layer: number,
  onEscape?: () => void,
  restoreOpener?: () => void,
) {
  const escape = useRef(onEscape);
  const opener = useRef(restoreOpener);
  useLayoutEffect(() => {
    escape.current = onEscape;
    opener.current = restoreOpener;
  }, [onEscape, restoreOpener]);

  useLayoutEffect(() => {
    const element = containerRef.current;
    if (!open || !element) return;
    const previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const previous = topDialog();
    if (!previous) {
      // Capture once on open, even if the child consumes the return hint.
      pageFocus = opener.current ?? previousFocus;
      window.addEventListener("keydown", handleKeyDown, true);
      document.addEventListener("focusin", containFocus);
    }
    const dialog = { element, layer, previousFocus, escape: () => escape.current?.() };
    dialogs.push(dialog);
    if (topDialog() === dialog) {
      focusDialog(dialog);
      if (previous) setCovered(previous.element, true);
    } else {
      setCovered(dialog.element, true);
    }
    updatePopupMenus();

    return () => {
      const wasTop = topDialog() === dialog;
      dialogs.splice(dialogs.indexOf(dialog), 1);
      setCovered(dialog.element, false);
      if (!wasTop) return;
      const next = topDialog();
      updatePopupMenus();
      if (next) {
        setCovered(next.element, false);
        focusDialog(next, dialog.previousFocus);
      } else {
        window.removeEventListener("keydown", handleKeyDown, true);
        document.removeEventListener("focusin", containFocus);
        const restore = pageFocus;
        pageFocus = null;
        if (typeof restore === "function") restore();
        else if (restore?.isConnected) restore.focus();
      }
    };
  }, [open, containerRef, layer]);
}
