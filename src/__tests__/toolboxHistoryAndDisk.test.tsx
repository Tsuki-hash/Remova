// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { api } from "../lib/api";
import { MorePage } from "../components/MorePage";
import { Shell } from "../components/Shell";
import { useMoreRestore } from "../hooks/useMoreRestore";
import { setLang, t } from "../i18n";

vi.mock("../lib/api", () => ({ api: {
  rebootGateStatus: vi.fn(async () => "clear"),
  exportHistoryCsv: vi.fn(async () => "app_name,deleted\nUX-Probe,1\n# skipped_unreadable_rows,1\n"),
  history: vi.fn(async () => ({
    entries: [{ id: "demo", app_name: "UX-Probe", created_at: "1700000000", deleted: 1, failed: 0 }],
    corrupt_rows: 1,
  })),
  listLocalDrives: vi.fn(async () => [{ letter: "D", free_gb: 40, total_gb: 50, is_system: true }]),
  junctionLedger: vi.fn(async () => ({ entries: [], omitted: 0, degraded_roots: [] })),
  spaceTriage: vi.fn(async () => ({ entries: [], omitted: 0 })),
  regenerableLayouts: vi.fn(async () => ({ items: [], omitted: 0 })),
}}));

const noop = () => {};
function Toolbox(props: Partial<React.ComponentProps<typeof MorePage>> = {}) {
  const restore = useMoreRestore(noop);
  return <MorePage restore={restore} selected={null} monitoring={false} monitorDiff={null}
    lastReport={null} closeMode={null} onCloseModeChange={noop} onIgnorePublisher={async () => undefined}
    onToggleMonitor={noop} onMonitorToCleanup={noop} onDismissMonitor={noop} onExportReport={noop}
    onError={noop} onCheckUpdate={noop} onGoSoftware={noop} {...props} />;
}
afterEach(() => { cleanup(); setLang("zh"); });

it.each(["zh", "en"] as const)("only the active tool owns the title and scan scope when switching from migration in %s", async lang => {
  setLang(lang);
  const L = t();
  const path = "D:\\Trial";
  vi.mocked(api.spaceTriage).mockResolvedValueOnce({
    entries: [{ path, class: "migrate_candidate", reason: "program_body", size_kb: 20, size_capped: false }],
    truncated: false,
  });
  render(<Shell nav="more" onNav={noop} title={L.navMore}><Toolbox /></Shell>);
  const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
  click(L.toolGroupSpace);
  click(L.diskOverviewTitle);
  fireEvent.click(await screen.findByRole("tab", { name: L.diskOverviewTabCleanup }));
  fireEvent.click(await screen.findByRole("button", { name: L.triageActionMigrate + ": " + path }));
  const heading = () => document.querySelector(".shell-child-title")!;
  expect(heading().querySelectorAll("h2")).toHaveLength(1);
  expect(heading().textContent).toContain(L.toolboxMigrate);
  expect(screen.getByDisplayValue(path)).toBeTruthy();
  fireEvent.click(screen.getByText(L.moreBrowseTools, { selector: "summary" }));
  click(L.spaceRegen);
  expect(heading().textContent).toContain(L.spaceRegen);
  expect(screen.queryByRole("tab", { name: L.diskOverviewTabCleanup })).toBeNull();
  expect(screen.queryByDisplayValue(path)).toBeNull();
  fireEvent.click(heading().querySelector("button")!);
  expect(heading().childElementCount).toBe(0);
  expect(screen.getByRole("button", { name: L.spaceRegen })).toBeTruthy();
});

it.each(["zh", "en"] as const)("keeps current reports and batch actions separate from stored history in %s", async lang => {
  setLang(lang);
  const L = t();
  const exportReport = vi.fn();
  const shortcut = vi.fn();
  const renderRecords = () => <Toolbox area="records" onShortcut={shortcut} onExportReport={exportReport}
    pendingContent={<section aria-label="Reminders" />} />;
  const page = render(renderRecords());
  await screen.findByText("UX-Probe");
  const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
  expect(screen.queryByRole("button", { name: L.sessionReport })).toBeNull();
  click(L.homePending);
  expect(screen.getByRole("region", { name: "Reminders" })).toBeTruthy();
  expect(screen.queryByRole("dialog")).toBeNull();
  click(L.batchHistory);
  expect(shortcut).not.toHaveBeenCalled();
  click(L.batchSelectApps);
  expect(shortcut).toHaveBeenCalledWith("batch");
  page.rerender(<Toolbox area="records" batchCount={1} onExportReport={exportReport}
    batchContent={close => <button onClick={close}>Close batch</button>}
    lastReport={{ app_name: "Current", dry_run: false, backup_dir: "", uninstall_ok: false, uninstall_message: "",
      deleted: 5, failed: 2, skipped: 0, aborted: false, restore_point_ok: false, restore_point_msg: "",
      errors: [], item_details: [] }} />);
  click("Close batch");
  await screen.findByText("UX-Probe");
  click(L.sessionReport);
  expect(screen.getByRole("group", { name: L.cleanupResultCounts }).textContent).toContain("5");
  expect(screen.queryByText("UX-Probe")).toBeNull();
  expect(exportReport).not.toHaveBeenCalled();
  click(L.exportReport);
  expect(exportReport).toHaveBeenCalledTimes(1);
});

it.each(["zh", "en"] as const)("offers related settings and starts the real guide only on request in %s", lang => {
  setLang(lang);
  const L = t();
  const openRecord = vi.fn();
  const startGuide = vi.fn();
  const shortcut = vi.fn();
  render(<Toolbox settingsOnly onOpenRecord={openRecord} onStartGuide={startGuide} onShortcut={shortcut} />);
  const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));
  click(L.groupPolicies);
  expect(screen.getAllByRole("switch")).toHaveLength(2);
  expect(screen.getByRole("button", { name: L.appWhitelist })).toBeTruthy();
  expect(screen.queryByRole("button", { name: L.sessionReport })).toBeNull();
  click(L.restore);
  click(L.homePending);
  expect(openRecord.mock.calls).toEqual([["restore"], ["pending"]]);
  click(L.viewGuide);
  expect(startGuide).not.toHaveBeenCalled();
  click(L.windowIdentify);
  click(L.inventoryTitle);
  click(L.navOrphans);
  expect(shortcut.mock.calls).toEqual([["inspector"], ["inventory"], ["orphans"]]);
  click(L.guideStart);
  expect(startGuide).toHaveBeenCalledOnce();
  expect(openRecord).toHaveBeenCalledTimes(2);
});

it.each(["zh", "en"] as const)("exports populated history from the toolbox in %s", async lang => {
  setLang(lang);
  render(<Toolbox />);
  const L = t();
  fireEvent.click(screen.getByRole("button", { name: L.toolGroupRecords }));
  fireEvent.click(screen.getByRole("button", { name: L.history }));
  expect(await screen.findByText("UX-Probe")).toBeTruthy();
  expect(screen.getByRole("alert").textContent).toContain("CSV");
  const objectUrl = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:history");
  const revoke = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
  const download = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
    expect(this.download).toBe("remova-history.csv");
  });
  try {
    fireEvent.click(screen.getByRole("button", { name: L.exportHistoryAllCsv }));
    await vi.waitFor(() => expect(download).toHaveBeenCalledOnce());
    expect(api.exportHistoryCsv).toHaveBeenCalled();
    expect(objectUrl).toHaveBeenCalledWith(expect.any(Blob));
    expect(revoke).toHaveBeenCalledWith("blob:history");
  } finally {
    objectUrl.mockRestore();
    revoke.mockRestore();
    download.mockRestore();
  }
});

it.each(["zh", "en"] as const)("system-volume heading adapts to a D system drive in %s", async lang => {
  setLang(lang);
  render(<Toolbox />);
  const L = t();
  fireEvent.click(screen.getByRole("button", { name: L.toolGroupSpace }));
  fireEvent.click(screen.getByRole("button", { name: L.diskOverviewTitle }));
  expect(await screen.findByText(L.diskOverviewSystemVolume("D", "10.0 GB", "50.0 GB", "40.0 GB"))).toBeTruthy();
  expect(screen.getByRole("heading", { name: L.diskOverviewTitle }).textContent).not.toMatch(/^C/);
});
