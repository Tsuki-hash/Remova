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
