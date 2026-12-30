import { useLayoutEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";

/** Keep the pager mounted at the boundaries. Each page owns its scroll
 * container so that keyboard scrolling in flight stays on the old page. */
export function useResultPages(total: number, size: number, filter?: string) {
  const L = t();
  const [requested, setPage] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const focused = useRef<HTMLElement | null>(null);
  const track = {
    onFocus: (event: React.FocusEvent<HTMLElement>) => { focused.current = event.target; },
    onBlur: (event: React.FocusEvent<HTMLElement>) => {
      if (event.relatedTarget || event.target.isConnected) focused.current = null;
    },
  };
  const pages = Math.ceil(total / size);
  const current = Math.min(requested, Math.max(0, pages - 1));
  useLayoutEffect(() => {
    if (current !== requested) setPage(current);
  }, [current, requested]);
  useLayoutEffect(() => {
    // A refresh can remove the focused page button or a row. Do not
    // override a user who has already moved to a different control.
    const previous = focused.current;
    if (!previous || previous.isConnected) return;
    focused.current = null;
    const doc = previous.ownerDocument;
    if (doc.activeElement === doc.body && !doc.querySelector('dialog[open], [aria-modal="true"]')) {
      list.current?.focus();
    }
  });
  const step = (direction: number, label: string) => {
    const target = current + direction;
    const disabled = target < 0 || target >= pages;
    return <button {...track} type="button" style={{ ...css.btnGhost, opacity: disabled ? 0.5 : 1 }}
      aria-disabled={disabled} onClick={() => { if (!disabled) setPage(target); }}>{label}</button>;
  };
  const controls = pages > 1 && <>
    {step(-1, L.vectorsPreviousPage)}
    <span role="status">{L.vectorsPage(current + 1, pages)}</span>
    {step(1, L.vectorsNextPage)}
  </>;
  return { list: { ref: list, ...track }, pageKey: (filter ?? "") + current, controls, start: current * size, reset: () => setPage(0) };
}
