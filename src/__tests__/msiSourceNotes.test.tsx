// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { MsiPanel } from "../components/AuditPanels";
import { api } from "../lib/api";
import { currentLang, setLang, t, type Lang } from "../i18n";
import type { MsiConsistencyReport } from "../types";
import fixtures from "./fixtures/msi-source-notes.json";

vi.mock("../lib/api", () => ({ api: { msiConsistency: vi.fn() } }));

const originalLang = currentLang();
afterEach(() => {
  cleanup();
  vi.mocked(api.msiConsistency).mockReset();
  setLang(originalLang);
});

function productCode(index: number): string {
  return `{593674B6-8B0D-4E23-8413-${String(index).padStart(12, "0")}}`;
}

it.each(["zh","en"] as const)("distinguishes an unavailable visibility check from hidden and unnamed MSI products in %s",async lang=>{
  setLang(lang);
  const L=t();
  const hidden=diagnosis(1);
  const masked={...hidden,products:[{...hidden.products[0]!,hidden:true,display_name:""}]};
  const missing={...hidden,products:[{...hidden.products[0]!,display_name:""}]};
  const failed={...masked,rules_unavailable:true};
  vi.mocked(api.msiConsistency).mockResolvedValueOnce(failed).mockResolvedValueOnce(masked)
    .mockResolvedValueOnce(missing).mockResolvedValueOnce(hidden);
  render(<MsiPanel onClose={()=>{}}/>);
  expect(await screen.findByText(L.inventoryRules)).toBeTruthy();
  expect(screen.queryByText(L.msiUnnamed)).toBeNull();
  expect(screen.queryByText(L.backendAppIgnored)).toBeNull();
  for(const label of [L.backendAppIgnored,L.msiUnnamed,"Product 0"]){
    const refresh=screen.getByRole("button",{name:L.manageReload});
    refresh.focus();
    fireEvent.click(refresh);
    expect(document.activeElement?.textContent).toBe(L.msiTitle);
    expect(await screen.findByText(label)).toBeTruthy();
    expect(screen.queryByText(L.inventoryRules)).toBeNull();
  }
});

/** `count` products of one class; a complete three-view scan. */
function diagnosis(count: number, cls: string = "consistent"): MsiConsistencyReport {
  return {
    notes: ["uninstall_ok", "installer_keys_ok", "msi_db_ok"],
    completeness: { status: "complete", roots_scanned: 3, failed_roots: [] },
    products: Array.from({ length: count }, (_, index) => ({
      product_code: productCode(index),
      display_name: `Product ${index}`,
      install_location: "",
      location_exists: null,
      has_uninstall_record: true,
      has_installer_key: true,
      in_msi_db: true,
      class: cls,
    })),
  };
}

for (const lang of ["zh", "en"] satisfies Lang[]) {
  describe(`MSI diagnosis list (${lang})`, () => {
    it.each([150, 500, 2000])("mounts one page of %i products and pages through the rest", async count => {
      setLang(lang);
      const L = t();
      vi.mocked(api.msiConsistency).mockResolvedValue(diagnosis(count));
      render(<MsiPanel onClose={vi.fn()} />);
      const rows = () => within(screen.getByRole("list", { name: L.msiTitle })).getAllByRole("listitem");
      await screen.findByText("Product 0");
      expect(rows()).toHaveLength(100);
      expect(screen.getByText(L.msiProducts(count))).toBeTruthy();
      expect(screen.queryByText("Product 100")).toBeNull();
      // Each row still carries its product code.
      expect(rows()[0]!.textContent).toContain(productCode(0));
      expect(rows()[99]!.textContent).toContain(productCode(99));
      const next = screen.getByRole("button", { name: L.vectorsNextPage });
      next.focus();
      fireEvent.click(next);
      expect(screen.getByText("Product 100")).toBeTruthy();
      expect(screen.queryByText("Product 0")).toBeNull();
      expect(document.activeElement).toBe(next);
      expect(rows()).toHaveLength(Math.min(100, count - 100));
      // The last page carries what is left of the inventory.
      const pages = Math.ceil(count / 100);
      for (let page = 2; page < pages; page++) fireEvent.click(next);
      expect(rows()).toHaveLength(count - (pages - 1) * 100);
      expect(screen.getByText(`Product ${count - 1}`)).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: L.vectorsPreviousPage }));
      expect(screen.getByText(`Product ${(pages - 1) * 100 - 1}`)).toBeTruthy();
      expect(screen.queryByText(`Product ${count - 1}`)).toBeNull();
    });

    it("returns to the first page when a refresh brings fewer rows", async () => {
      setLang(lang);
      const L = t();
      vi.mocked(api.msiConsistency).mockResolvedValueOnce(diagnosis(250));
      render(<MsiPanel onClose={vi.fn()} />);
      await screen.findByText("Product 0");
      fireEvent.click(screen.getByRole("button", { name: L.vectorsNextPage }));
      fireEvent.click(screen.getByRole("button", { name: L.vectorsNextPage }));
      expect(screen.getByText("Product 200")).toBeTruthy();
      vi.mocked(api.msiConsistency).mockResolvedValueOnce(diagnosis(20));
      fireEvent.click(screen.getByRole("button", { name: L.manageReload }));
      await screen.findByText("Product 19");
      expect(screen.queryByText("Product 200")).toBeNull();
      expect(screen.queryByRole("button", { name: L.vectorsNextPage })).toBeNull();
      expect(screen.getByText(L.msiProducts(20))).toBeTruthy();
    });

    it("waits on a plain loading line, with no marker of a scan that has not run", async () => {
      setLang(lang);
      const L = t();
      let finish!: (value: MsiConsistencyReport) => void;
      vi.mocked(api.msiConsistency).mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
      render(<MsiPanel onClose={vi.fn()} />);
      expect(screen.getByRole("status").textContent).toBe(L.loadingGeneric);
      expect(screen.queryByRole("note")).toBeNull();
      for (const text of ["not_scanned", "legacy_payload", L.scanCompletenessUnknown, L.msiEmpty]) {
        expect(document.body.textContent).not.toContain(text);
      }
      await act(async () => { finish({ ...diagnosis(0), notes: [] }); });
      expect(screen.getByText(L.msiEmpty)).toBeTruthy();
      expect(screen.queryByRole("status")).toBeNull();
    });

    it("a failed refresh removes the previous conclusion instead of keeping it", async () => {
      setLang(lang);
      const L = t();
      vi.mocked(api.msiConsistency).mockResolvedValueOnce(diagnosis(1));
      render(<MsiPanel onClose={vi.fn()} />);
      await screen.findByText("Product 0");
      expect(screen.getByText(L.msiClassConsistent)).toBeTruthy();
      expect(screen.getByText(L.msiDbOk)).toBeTruthy();
      vi.mocked(api.msiConsistency).mockRejectedValueOnce(new Error("database unavailable"));
      fireEvent.click(screen.getByRole("button", { name: L.manageReload }));
      const alert = await screen.findByRole("alert");
      expect(alert.textContent).toContain(L.msiRefreshFailed);
      // Neither the old rows nor the old successful sources stay on screen.
      expect(screen.queryByText("Product 0")).toBeNull();
      expect(screen.queryByText(L.msiClassConsistent)).toBeNull();
      expect(screen.queryByText(L.msiDbOk)).toBeNull();
      vi.mocked(api.msiConsistency).mockResolvedValueOnce(diagnosis(1));
      fireEvent.click(screen.getByRole("button", { name: L.manageReload }));
      await screen.findByText("Product 0");
      expect(screen.queryByRole("alert")).toBeNull();
      expect(screen.getByText(L.msiClassConsistent)).toBeTruthy();
    });

    it.each(["partial", "cancelled", "failed", "unknown"] as const)(
      "does not call an incomplete scan with no rows empty (%s)", async status => {
      setLang(lang);
      const L = t();
      vi.mocked(api.msiConsistency).mockResolvedValueOnce({
        ...diagnosis(0), notes: [],
        completeness: { status, roots_scanned: 1, failed_roots: ["uninstall"] },
      });
      render(<MsiPanel onClose={vi.fn()} />);
      expect(await screen.findByText(L.msiEmptyIncomplete)).toBeTruthy();
      expect(screen.queryByText(L.msiEmpty)).toBeNull();
      const completenessText = {
        partial: L.scanCompletenessPartial, cancelled: L.scanCompletenessCancelled,
        failed: L.scanCompletenessFailed, unknown: L.scanCompletenessUnknown,
      }[status];
      expect(screen.getAllByRole("note").map(node => node.textContent).join("\n")).toContain(completenessText);
    });

    it("lists the rows an incomplete scan did read, next to its notice", async () => {
      setLang(lang);
      const L = t();
      vi.mocked(api.msiConsistency).mockResolvedValueOnce({
        ...diagnosis(2),
        completeness: { status: "partial", roots_scanned: 2, failed_roots: ["uninstall"] },
      });
      render(<MsiPanel onClose={vi.fn()} />);
      await screen.findByText("Product 1");
      expect(screen.getByText("Product 0")).toBeTruthy();
      expect(screen.queryByText(L.msiEmptyIncomplete)).toBeNull();
      expect(screen.getAllByRole("note").map(node => node.textContent).join("\n")).toContain(L.scanCompletenessPartial);
    });

    it.each([
      ["consistent", "msiClassConsistent"], ["missing_location", "msiClassMissingLocation"],
      ["record_only", "msiClassRecordOnly"], ["key_only", "msiClassKeyOnly"],
      ["db_only", "msiClassDbOnly"], ["db_missing", "msiClassDbMissing"],
      ["inconclusive", "msiClassInconclusive"],
    ] as const)("names the native class %s in the user's language", async (cls, label) => {
      setLang(lang);
      const L = t();
      vi.mocked(api.msiConsistency).mockResolvedValueOnce(diagnosis(1, cls));
      render(<MsiPanel onClose={vi.fn()} />);
      await screen.findByText("Product 0");
      const shown: string = L[label];
      expect(screen.getByText(shown)).toBeTruthy();
      // Where the translation differs from the native code, the code is gone.
      if (shown !== cls) expect(screen.queryByText(cls)).toBeNull();
      // Being only in the database and being absent from it are different findings.
      expect(L.msiClassDbOnly).not.toBe(L.msiClassDbMissing);
    });

    it("keeps a class it does not know neutral instead of stating it", async () => {
      setLang(lang);
      const L = t();
      vi.mocked(api.msiConsistency).mockResolvedValueOnce(diagnosis(1, "future_class"));
      render(<MsiPanel onClose={vi.fn()} />);
      await screen.findByText("Product 0");
      expect(screen.getByText(L.msiClassUnknown("future_class"))).toBeTruthy();
    });
  });
}

function report(name: string): MsiConsistencyReport {
  const fixture = fixtures.find(row => row.name === name)!;
  return {
    notes: fixture.notes,
    completeness: {
      status: fixture.status as "complete" | "partial",
      roots_scanned: fixture.roots_scanned,
      failed_roots: fixture.failed_roots,
    },
    products: [{
      product_code: "{593674B6-8B0D-4E23-8413-6B0E0DA19552}",
      display_name: "Fixture product",
      install_location: "",
      location_exists: null,
      has_uninstall_record: name !== "inventory_unknown",
      has_installer_key: name !== "installer_failed",
      in_msi_db: name !== "database_failed",
      class: fixture.class,
    }],
  };
}

for (const lang of ["zh", "en"] satisfies Lang[]) {
  describe(`MSI source notes (${lang})`, () => {
    it.each(fixtures.map(row => row.name))("renders each actual source in %s", async name => {
      setLang(lang);
      const L = t();
      vi.mocked(api.msiConsistency).mockResolvedValue(report(name));
      render(<MsiPanel onClose={vi.fn()} />);
      await screen.findByText("Fixture product");
      const expected: string[] = {
        complete: [L.msiUninstallOk, L.msiInstallerKeysOk, L.msiDbOk],
        inventory_unknown: [L.msiUninstallUnknown, L.msiInstallerKeysOk, L.msiDbOk],
        installer_failed: [L.msiUninstallOk, L.msiInstallerKeysUnavailable, L.msiDbOk],
        database_failed: [L.msiUninstallOk, L.msiInstallerKeysOk, L.msiDbUnavailable],
      }[name]!;
      for (const text of new Set(expected)) expect(screen.getAllByText(text).length).toBeGreaterThan(0);
      for (const text of [
        L.msiUninstallOk, L.msiUninstallUnknown, L.msiUninstallUnavailable,
        L.msiInstallerKeysOk, L.msiInstallerKeysUnavailable, L.msiDbOk,
        L.msiDbUnavailable, L.msiSourceUnknown,
      ]) {
        if (!expected.includes(text)) expect(screen.queryByText(text)).toBeNull();
      }
      if (name === "complete") {
        expect(screen.queryByRole("note")).toBeNull();
        expect(screen.getByText(L.msiClassConsistent)).toBeTruthy();
      } else {
        expect(screen.getByRole("note").textContent).toContain(L.scanCompletenessPartial);
        expect(screen.getByText(L.msiClassInconclusive)).toBeTruthy();
        expect(screen.queryByText("inconclusive")).toBeNull();
      }
      // Database success describes only its own source, never three-view completion.
      expect(L.msiDbOk).not.toMatch(/三方对照完整|all three views answered/);
    });

    it("does not blame the database for inventory errors or unknown notes", async () => {
      setLang(lang);
      const L = t();
      const payload = report("inventory_unknown");
      payload.notes = [
        "uninstall_unavailable:fixture inventory denied",
        "installer_keys_unreadable:legacy root",
        "future_source_ok",
        "msi_db_ok",
      ];
      vi.mocked(api.msiConsistency).mockResolvedValue(payload);
      render(<MsiPanel onClose={vi.fn()} />);
      await screen.findByText(L.msiUninstallUnavailable);
      expect(screen.getByText(L.msiInstallerKeysUnavailable)).toBeTruthy();
      expect(screen.getByText(L.msiSourceUnknown)).toBeTruthy();
      expect(screen.getByText(L.msiDbOk)).toBeTruthy();
      expect(screen.queryByText(L.msiDbUnavailable)).toBeNull();
    });
  });
}
