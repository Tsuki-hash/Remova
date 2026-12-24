// @vitest-environment jsdom
import { act, fireEvent, render, screen } from "@testing-library/react";
import { it, expect, vi } from "vitest";
import { ConfirmHost } from "../components/ui/ConfirmHost";
import { api, type VendorReview } from "../lib/api";
import { confirmVendor, vendorCopy } from "../lib/vendorReview";
import { t } from "../i18n";
import type { InstalledApp } from "../types";

const app = { name: "Fixture", version: "2.5", source: "HKCU", install_location: "C:\\Apps\\Second",
  uninstall_string: "hidden.exe --account Secret" } as InstalledApp;
const review: VendorReview = {
  id: "one-use", reasons: ["keys", "database", "external"], locations: ["C:\\Apps\\Second"],
  siblings: ["Fixture · 1.2 · HKLM64 · C:\\Apps\\First"],
};

it("shows both installations without commands and never implies a database is a message", () => {
  const text = vendorCopy(app, review, true);
  expect(text).toContain(review.siblings[0]);
  expect(text).toContain(app.version);
  expect(text).toContain(t().reviewDatabase);
  expect(text).toContain(t().reviewVendorBackup);
  expect(text).not.toContain(t().reviewMessages);
  expect(text).not.toContain("Secret");
  expect(vendorCopy(app, { ...review, reasons: [], siblings: [] }, false)).toContain(t().reviewVendorNoBackup);
});

it("opens a verified location, focuses keep and releases no permission on escape", async () => {
  const L = t();
  const open = vi.spyOn(api, "openPath").mockResolvedValue(undefined);
  const read = async () => review;
  render(<ConfirmHost />);
  let job!: Promise<string | undefined>;
  await act(async () => { job = confirmVendor(app, false, read); });
  expect(document.activeElement).toBe(screen.getByText(L.reviewVendorCancel));
  fireEvent.click(screen.getByText(L.openLocation + " · " + review.locations[0]));
  expect(open).toHaveBeenCalledWith(review.locations[0]);
  fireEvent.keyDown(document, { key: "Escape" });
  expect(await job).toBeUndefined();
  await act(async () => { job = confirmVendor(app, false, read); });
  fireEvent.click(screen.getByText(L.reviewVendorProceed));
  expect(await job).toBe("one-use");
  open.mockRestore();
});
