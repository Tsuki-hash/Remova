// @vitest-environment jsdom
import { useState } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MorePage } from "../components/MorePage";
import { Sidebar } from "../components/Shell";
import { useMoreRestore } from "../hooks/useMoreRestore";
import { t } from "../i18n";
import { api } from "../lib/api";
import type { NavId } from "../lib/theme";

vi.mock("../lib/api", () => ({ api: {
  rebootGateStatus: vi.fn(async () => "clear"),
  history: vi.fn(), deleteHistory: vi.fn(), clearHistory: vi.fn(),
  getAiConfig: vi.fn(), saveAiConfig: vi.fn(),
} }));
vi.mock("../lib/confirm", async (original) => ({
  ...(await original<typeof import("../lib/confirm")>()),
  requestConfirm: vi.fn(async () => true),
}));
afterEach(() => { cleanup(); vi.clearAllMocks(); });

const props = {
  selected: null, monitoring: false, monitorDiff: null, lastReport: null,
  closeMode: null, onCloseModeChange: vi.fn(), onIgnorePublisher: vi.fn(),
  onToggleMonitor: vi.fn(), onMonitorToCleanup: vi.fn(), onDismissMonitor: vi.fn(),
  onExportReport: vi.fn(), onError: vi.fn(), onCheckUpdate: vi.fn(), onGoSoftware: vi.fn(),
};

function HistoryNavigation() {
  const [nav, setNav] = useState<NavId>("more");
  const restore = useMoreRestore(props.onError);
  return <>
    <Sidebar nav={nav} onNav={setNav} collapsed={false} />
    {nav === "more" && <MorePage key={nav} {...props} restore={restore} />}
  </>;
}

it("returning to history waits for an outstanding write before showing current rows", async () => {
  const L = t();
  const row = { id: "fixture-id", app_name: "History entry", backup_dir: "",
    aborted: false, dry_run: false, created_at: "1700000000", deleted: 1, failed: 0, skipped: 0 };
  let entries = [row];
  let finish!: () => void;
  vi.mocked(api.history).mockImplementation(async () => ({ entries: [...entries], corrupt_rows: 0 }));
  vi.mocked(api.deleteHistory).mockImplementationOnce(() => new Promise(resolve => {
    finish = () => { entries = []; resolve(1); };
  }));
  render(<HistoryNavigation />);
  const click = (label: string) => fireEvent.click(screen.getByRole("button", { name: label }));
  const clearButton = () => screen.getByRole<HTMLButtonElement>("button", { name: L.clearHistory });
  click(L.toolGroupRecords);
  click(L.history);
  await screen.findByText(row.app_name);
  fireEvent.click(screen.getByRole("button", { name: name => name.startsWith(L.deleteHistoryFor(row.app_name, "")) }));
  await waitFor(() => expect(api.deleteHistory).toHaveBeenCalledOnce());
  expect(clearButton().disabled).toBe(true);
  click(L.navHome);
  click(L.navMore);
  click(L.toolGroupRecords);
  click(L.history);
  expect(screen.queryByText(row.app_name)).toBeNull();
  expect(api.history).toHaveBeenCalledTimes(1);
  await act(async () => { finish(); });
  await waitFor(() => expect(api.history).toHaveBeenCalledTimes(2));
  expect(entries).toEqual([]);
  expect(screen.queryByText(row.app_name)).toBeNull();
  expect(api.history).toHaveBeenLastCalledWith(true);
  expect(props.onError).not.toHaveBeenCalled();
});
