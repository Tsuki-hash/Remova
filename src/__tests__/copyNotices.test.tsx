// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { ToastHost } from "../components/ui/ToastHost";
import { dismissToast, getToasts, toast } from "../lib/toast";
import { setLang, t } from "../i18n";

afterEach(() => { cleanup(); toast.clear(); setLang("zh"); });

it.each(["zh", "en"] as const)("folds independent export receipts and preserves each action in %s", lang => {
  setLang(lang);
  const L = t();
  const open = vi.fn();
  const add = (n: number, label = String(n)) => toast.success("saved " + label, {
    sticky: true, copy: true, channel: String(n), detail: "keys.xml",
    action: { label: L.copyOpen, run: () => open(label) },
  });
  const ids = Array.from({ length: 100 }, (_, n) => add(n));
  expect(getToasts()).toHaveLength(1);
  toast.error("recovery", { sticky: true, channel: "recover" });
  render(<ToastHost />);
  expect(screen.getAllByText("keys.xml")).toHaveLength(1);
  const toggle = screen.getByRole("button", { name: L.copyReceipts(100) });
  toggle.focus();
  fireEvent.click(toggle);
  const previous = screen.getByRole("button", { name: L.memberPrevious });
  fireEvent.click(previous);
  expect(screen.getByText("saved 98")).toBeTruthy();
  act(() => { add(100); });
  fireEvent.click(screen.getByRole("button", { name: L.copyOpen }));
  expect(open).toHaveBeenCalledExactlyOnceWith("98");
  fireEvent.keyDown(previous, { key: "Escape" });
  expect(document.activeElement).toBe(toggle);
  expect(toggle.getAttribute("aria-expanded")).toBe("false");
  expect(screen.getByText("saved 100")).toBeTruthy();
  act(() => { dismissToast(ids[0]!); add(100, "new"); });
  expect(screen.getByRole("button", { name: L.copyReceipts(100) })).toBe(toggle);
  fireEvent.click(screen.getByRole("button", { name: L.copyOpen }));
  expect(open).toHaveBeenLastCalledWith("new");
  fireEvent.click(toggle);
  fireEvent.click(screen.getByRole("button", { name: L.memberPrevious }));
  fireEvent.click(screen.getByRole("button", { name: L.memberNext }));
  expect(screen.getByText("saved new")).toBeTruthy();
  const current = screen.getByText("saved new").parentElement!.parentElement!;
  fireEvent.click(current.querySelector<HTMLButtonElement>('button[aria-label]')!);
  expect(screen.queryByText("saved new")).toBeNull();
  expect(screen.getByRole("button", { name: L.copyReceipts(99) })).toBeTruthy();
  expect(screen.getByText("recovery")).toBeTruthy();
  act(() => { toast.clear(); });
  expect(getToasts()).toHaveLength(0);
});

it("replaces only the same operation and retires the old action", () => {
  const stale = vi.fn();
  let id = 0;
  for (let i = 0; i < 100; i++) id = toast.info("result " + i, {
    sticky: true, copy: true, channel: "same", action: i < 99 ? { label: "old", run: stale } : undefined,
  });
  render(<ToastHost />);
  expect(screen.queryByText("old")).toBeNull();
  expect(screen.getByText("result 99")).toBeTruthy();
  expect(screen.queryByRole("button", { expanded: false })).toBeNull();
  act(() => dismissToast(id));
  expect(getToasts()).toHaveLength(0);
  expect(stale).not.toHaveBeenCalled();
});
