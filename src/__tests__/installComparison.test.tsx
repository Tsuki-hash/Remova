// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { DetailComparison, InstallComparison } from "../components/InstallComparison";
import { api } from "../lib/api";
import { t } from "../i18n";
import type { InstallComparisonView } from "../types";

vi.mock("../lib/api", () => ({ api: {
  beginAssociationScan: vi.fn(async () => 7), cancelAssociationScan: vi.fn(async () => true),
  associationScanProgress: vi.fn(async () => null), compareInstallations: vi.fn(),
} }));
const a = { source: "HKCU", registration: "Editor", name: "Editor", version: "4.2.0",
  location: "C:\\Apps\\Current", publisher: "Sample", relation: "selected" as const };
const view: InstallComparisonView = {
  state: "matched", unresolved: false, hidden_conflict: false, app_key: "a",
  coverage: { status: "complete", roots_scanned: 4, failed_roots: [] },
  installs: [a, { ...a, source:"HKLM64", location:"C:\\Apps\\Prior", version:"3.8.1", relation:"other" }],
};
afterEach(cleanup);
it("opens conflicts in ordinary details without granting a second action", async () => {
  vi.mocked(api.compareInstallations).mockResolvedValue(view);
  const { container } = render(<DetailComparison rowKey="a" />);
  await waitFor(() => expect(container.querySelector("details")?.open).toBe(true));
  expect(api.compareInstallations).toHaveBeenCalledWith("a",7);
  expect(screen.getByText(t().installOther)).toBeTruthy();
  expect(container.querySelector("mark")?.textContent).toBe("Current");
  expect(screen.queryByRole("button")).toBeNull();
});
it("calls out incomplete sources and undisclosed owners", () => {
  render(<InstallComparison view={{...view,hidden_conflict:true,unresolved:true,app_key:null,state:"ambiguous"}} />);
  expect(screen.getByText(t().installHidden)).toBeTruthy();
  expect(screen.getByText(t().installLimited)).toBeTruthy();
});
