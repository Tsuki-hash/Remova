// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { BatchActionBar } from "../components/BatchActionBar";
import { appKey } from "../lib/appKey";
import { t } from "../i18n";
import type { InstalledApp } from "../types";

afterEach(cleanup);
it("keeps hidden selections inspectable and requires an explicit scope change even with no visible matches", () => {
  const apps = ["Alpha","Beta"].map(name => ({ name, registry_key:name, source:"HKCU", version:"1" } as InstalledApp));
  const props = { apps, multi:new Set(apps.map(appKey)), batching:false, blocked:false,
    onCancelOrClear:vi.fn(), onRemove:vi.fn(), onStart:vi.fn() };
  const L = t();
  const view = render(<BatchActionBar {...props} filtered={[apps[1]!]} />);
  fireEvent.click(screen.getByRole("button", { name:L.batchUninstall + " (1)" }));
  expect(props.onStart).toHaveBeenLastCalledWith(false);
  fireEvent.click(screen.getByText(L.batchSelected(2,1)));
  fireEvent.click(screen.getByRole("button", { name:L.batchRemove + " Alpha 1" }));
  expect(props.onRemove).toHaveBeenCalledWith(appKey(apps[0]!));
  fireEvent.change(screen.getByRole("combobox"), { target: { value:"all" } });
  fireEvent.click(screen.getByRole("button", { name:L.batchUninstall + " (2)" }));
  expect(props.onStart).toHaveBeenLastCalledWith(true);
  view.rerender(<BatchActionBar {...props} filtered={[]} />);
  expect(screen.getByRole<HTMLButtonElement>("button", {name:L.batchUninstall + " (0)"}).disabled).toBe(true);
  expect(props.multi.size).toBe(2);
});
