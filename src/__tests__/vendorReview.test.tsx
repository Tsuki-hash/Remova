// @vitest-environment jsdom
import { act, fireEvent, render, screen } from "@testing-library/react";
import { it, expect, vi } from "vitest";
import { ConfirmHost } from "../components/ui/ConfirmHost";
import { api, type VendorReview } from "../lib/api";
import { confirmVendor, vendorOptions } from "../lib/vendorReview";
import { setLang, t } from "../i18n";
import type { InstalledApp } from "../types";

const app = { name: "Fixture", version: "2.5", source: "HKCU", install_location: "C:\\Apps\\Second",
  uninstall_string: "hidden.exe --account Secret" } as InstalledApp;
const review: VendorReview = {
  id: "one-use", reasons: ["keys", "database", "external"], locations: ["C:\\Apps\\Second"],
  siblings: [{ name: "Fixture", version: "1.2", source: "HKLM64", registration: "v1", location: "C:\\Apps\\First" }],
};

it("shows both installations without commands and never implies a database is a message", () => {
  const options = vendorOptions(app, review, true);
  const text = [options.message, ...options.sections!.map(s => s.text)].join("\n");
  expect(text).toContain(review.siblings[0]!.location);
  expect(text).toContain(t().sourceHklm64);
  expect(text).toContain(t().reviewExternal);
  expect(text).toContain(app.version);
  expect(text).toContain(t().reviewDatabase);
  expect(text).toContain(t().reviewVendorBackup);
  expect(text).not.toContain(t().reviewMessages);
  expect(text).not.toContain("Secret");
  expect(JSON.stringify(vendorOptions(app, { ...review, reasons: [], siblings: [] }, false))).toContain(t().reviewVendorNoBackup);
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
  fireEvent.click(screen.getByText(L.reviewVendorProceed + " · " + app.version));
  expect(await job).toBe("one-use");
  open.mockRestore();
});

it.each(["zh","en"] as const)("distinguishes equal installs and explains automatic joint cleanup in %s", lang => {
  setLang(lang);
  for (const [chosen,kept] of [["{A}","{B}"],["{B}","{A}"]] as const) {
    for (const backup of [true,false]) {
      const opt = vendorOptions({...app,registry_key:"HKCU\\Uninstall\\"+chosen},
        {...review,siblings:[{...review.siblings[0]!,source:app.source,version:app.version,
          location:app.install_location,registration:kept}]},backup,2);
      expect(opt.message).toContain(chosen);
      expect(opt.message).not.toContain(kept);
      expect(opt.sections![0]!.text).toContain(kept);
      expect(opt.sections!.map(s=>s.text)).toContain(t().reviewJointScope(2,backup));
      expect(opt.sections!.map(s=>s.text)).not.toContain(t().reviewVendorNoBackup);
    }
  }
});
