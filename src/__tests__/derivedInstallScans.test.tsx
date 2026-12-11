// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { BrokenInstallsPanel } from "../components/BrokenInstallsPanel";
import { IdleRadarPanel } from "../components/IdleRadarPanel";
import { VectorsPanel } from "../components/AuditPanels";
import { setLang, t } from "../i18n";

const native = vi.hoisted(() => ({
  brokenInstalls: vi.fn(),
  rankIdleApps: vi.fn(),
  installVectors: vi.fn(),
  beginAssociationScan: vi.fn(async () => 1),
  cancelAssociationScan: vi.fn(async () => false),
  associationScanProgress: vi.fn(async () => null),
}));
vi.mock("../lib/api", () => ({ api: native }));
afterEach(() => { cleanup(); vi.clearAllMocks(); setLang("zh"); });

const noop = () => {};
const cases = [
  ["idle", () => <IdleRadarPanel onClose={noop} onGoSoftware={noop} onError={noop} />, native.rankIdleApps, () => t().idleEmpty],
  ["broken installs", () => <BrokenInstallsPanel onClose={noop} onError={noop} />, native.brokenInstalls, () => t().brokenInstallsEmpty],
  ["install sources", () => <VectorsPanel onClose={noop} />, native.installVectors, () => t().vectorsEmpty],
] as const;

it("only mounts vector rows after a family is opened", async () => {
  native.installVectors.mockResolvedValue({
    items: [
      { family: "alpha", vectors: [{ vector_id: "HKLM64|a", source: "HKLM64", name: "Alpha", version: "1", install_location: "C:\\Alpha", registry_key: "a", estimated_size_kb: 10, per_user: false }] },
      { family: "beta", vectors: [{ vector_id: "HKCU|b", source: "HKCU", name: "Beta", version: "2", install_location: "C:\\Beta", registry_key: "b", estimated_size_kb: 20, per_user: true }] },
    ],
    completeness: { status: "complete", roots_scanned: 4, failed_roots: [] },
  });
  render(<VectorsPanel onClose={noop} />);
  expect(await screen.findByText("alpha")).toBeTruthy();
  expect(screen.getByText("beta")).toBeTruthy();
  expect(screen.queryByText("C:\\Alpha")).toBeNull();
  expect(screen.queryByText("C:\\Beta")).toBeNull();
  const alpha = screen.getByText("alpha").closest("details")!;
  alpha.open = true;
  fireEvent(alpha, new Event("toggle"));
  expect(screen.getByText("C:\\Alpha")).toBeTruthy();
  expect(screen.queryByText("C:\\Beta")).toBeNull();
  alpha.open = false;
  fireEvent(alpha, new Event("toggle"));
  expect(screen.queryByText("C:\\Alpha")).toBeNull();
  expect(native.installVectors).toHaveBeenCalledTimes(1);
});

it.each(["zh", "en"] as const)("paginates large family lists without rescanning (%s)", async language => {
  setLang(language);
  const L = t();
  native.installVectors.mockResolvedValue({
    items: Array.from({ length: 500 }, (_, i) => ({ family: `Product ${i + 1}`, vectors: [] })),
    completeness: { status: "complete", roots_scanned: 4, failed_roots: [] },
  });
  const { container } = render(<VectorsPanel onClose={noop} />);
  expect(await screen.findByText(L.vectorsPage(1, 5))).toBeTruthy();
  expect(container.querySelectorAll("summary")).toHaveLength(100);
  const next = screen.getByRole("button", { name: L.vectorsNextPage });
  next.focus();
  for (let i = 0; i < 4; i++) fireEvent.click(next);
  expect(screen.getByText(L.vectorsPage(5, 5))).toBeTruthy();
  expect(screen.getByText("Product 500")).toBeTruthy();
  expect(screen.queryByText("Product 1")).toBeNull();
  expect(document.activeElement).toBe(next);
  expect(next.getAttribute("aria-disabled")).toBe("true");
  fireEvent.click(next);
  expect(screen.getByText(L.vectorsPage(5, 5))).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: L.vectorsPreviousPage }));
  expect(screen.getByText(L.vectorsPage(4, 5))).toBeTruthy();
  expect(native.installVectors).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button", { name: L.manageReload }));
  expect(await screen.findByText(L.vectorsPage(1, 5))).toBeTruthy();
  expect(native.installVectors).toHaveBeenCalledTimes(2);
});


it.each(cases)("reports failed and partial inventory before a confirmed empty result for %s", async (_name, Panel, scan, empty) => {
  const L = t();
  scan.mockResolvedValueOnce({ items: [], omitted: 0, completeness: { status: "failed", roots_scanned: 0, failed_roots: ["HKLM64"] } })
    .mockResolvedValueOnce({ items: [], omitted: 0, completeness: { status: "partial", roots_scanned: 2, failed_roots: ["HKCU"] } })
    .mockResolvedValueOnce({ items: [], omitted: 0, completeness: { status: "complete", roots_scanned: 4, failed_roots: [] } });
  render(<Panel />);
  expect(await screen.findByText(L.scanCompletenessFailed)).toBeTruthy();
  expect(screen.queryByText(empty())).toBeNull();
  expect(screen.getByText("HKLM64")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: L.manageReload }));
  expect(await screen.findByText(L.scanCompletenessPartial)).toBeTruthy();
  expect(screen.queryByText(empty())).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: L.manageReload }));
  expect(await screen.findByText(empty())).toBeTruthy();
  expect(screen.queryByRole("note")).toBeNull();
  expect(scan).toHaveBeenCalledTimes(3);
});
