// @vitest-environment jsdom
// The traces panel used to be a dead-end list: no plain-language purpose and
// no row actions. These tests pin the new-user guidance and the row actions.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { TracesPanel } from "../components/TracesPanel";
import { setLang, t } from "../i18n";
import { toast } from "../lib/toast";

const native = vi.hoisted(() => ({
  appIconData: vi.fn(async () => null),
  consentOrphans: vi.fn(),
  portableCandidates: vi.fn(),
  shellAssocOrphans: vi.fn(async () => ({ orphans: [] as {key: string; class: string; exe_path: string}[], omitted: 0, completeness: { status: "complete", roots_scanned: 3, failed_roots: [] as string[] } })),
  openPath: vi.fn(),
}));

vi.mock("../lib/api", () => ({ api: native }));

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  native.consentOrphans.mockResolvedValue({ consent_orphans: [], omitted: 0, completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
  native.portableCandidates.mockResolvedValue({ candidates: [], omitted: 0 });
  native.shellAssocOrphans.mockResolvedValue({ orphans: [], omitted: 0, completeness: { status: "complete", roots_scanned: 3, failed_roots: [] } });
  native.openPath.mockResolvedValue(undefined);
});
afterEach(() => {
  cleanup();
  setLang("zh");
  toast.clear();
});

describe("TracesPanel", () => {
  it.each(["zh", "en"] as const)("keeps association failures and partial results visible and clears them on refresh in %s", async language => {
    setLang(language);
    native.shellAssocOrphans.mockRejectedValueOnce(new Error("fixture failed"));
    const view = render(<TracesPanel onClose={() => {}} />);
    const warning = await screen.findByText(t().shellAssocFailed);
    expect(warning.closest("details")).toBeNull();
    native.shellAssocOrphans.mockResolvedValueOnce({ orphans: [], omitted: 0,
      completeness: { status: "partial", roots_scanned: 1, failed_roots: ["fixture missing"] } });
    fireEvent.click(screen.getByRole("button", { name: t().manageReload }));
    await waitFor(() => expect(screen.queryByText(t().shellAssocFailed)).toBeNull());
    const partial = screen.getByText(/fixture missing/);
    expect(partial.closest("details")).toBeNull();
    native.shellAssocOrphans.mockResolvedValueOnce({ orphans: [], omitted: 0,
      completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
    fireEvent.click(screen.getByRole("button", { name: t().manageReload }));
    await waitFor(() => expect(screen.queryByText(/fixture missing/)).toBeNull());
    view.unmount();
  });

  for (const language of ["zh", "en"] as const) {
    it.each(["consentOrphans", "portableCandidates", "shellAssocOrphans"] as const)(
      `keeps other sources usable and retries only %s (${language})`, async source => {
        setLang(language);
        const l = t();
        native.consentOrphans.mockResolvedValue({ consent_orphans: [{ key: "privacy", capability: "camera", exe_path: "privacy.exe" }], omitted: 0 });
        native.portableCandidates.mockResolvedValue({ candidates: [{ exe_path: "portable.exe", rule_name: "fixture" }], omitted: 0 });
        native.shellAssocOrphans.mockResolvedValue({ orphans: [{ key: "assoc", class: "test", exe_path: "assoc.exe" }], omitted: 0,
          completeness: { status: "complete", roots_scanned: 1, failed_roots: [] } });
        native[source].mockRejectedValueOnce(new Error("fixture error"));
        render(<TracesPanel onClose={() => {}} />);
        const alert = await screen.findByRole("alert");
        for (const [name, file] of [["consentOrphans", "privacy.exe"], ["portableCandidates", "portable.exe"], ["shellAssocOrphans", "assoc.exe"]]) {
          expect(!!screen.queryByText(file!)).toBe(name !== source);
        }
        if (source !== "consentOrphans") expect(screen.getByRole("button", { name: l.tracesConsentSettings })).toBeTruthy();
        fireEvent.click(alert.querySelector("button")!);
        await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
        for (const name of ["consentOrphans", "portableCandidates", "shellAssocOrphans"] as const) {
          expect(native[name]).toHaveBeenCalledTimes(name === source ? 2 : 1);
        }
      },
    );
  }

  it("explains the read-only checkup and shows friendly empty states", async () => {
    render(<TracesPanel onClose={() => {}} />);
    const L = t();
    expect(screen.getByText(L.tracesIntro)).toBeTruthy();
    expect(await screen.findByText(L.tracesConsentEmpty)).toBeTruthy();
    expect(screen.getByText(L.tracesPortableEmpty)).toBeTruthy();
    expect(screen.queryByRole("button", { name: L.tracesConsentSettings })).toBeNull();
    expect(screen.getByText(L.tracesTechSummary)).toBeTruthy();
    expect(document.querySelector("details")?.open).toBe(false);
  });

  it("offers row actions: open location for portable apps, copy path for both", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    native.consentOrphans.mockResolvedValue({
      consent_orphans: [
        { capability: "microphone", key: "HKLM\\...\\NonPackaged", exe_path: "C:\\Gone\\gone.exe" },
      ],
      omitted: 0,
      completeness: { status: "complete", roots_scanned: 1, failed_roots: [] },
    });
    native.portableCandidates.mockResolvedValue({
      candidates: [{ exe_path: "D:\\Portable\\tool.exe", rule_name: "Tool rule" }],
      omitted: 2,
    });

    render(<TracesPanel onClose={() => {}} />);
    const L = t();
    expect(await screen.findByText("C:\\Gone\\gone.exe")).toBeTruthy();
    expect(screen.getByText(`${L.tracesCapabilityPrefix}microphone`)).toBeTruthy();
    expect(screen.getByText(`${L.tracesRulePrefix}Tool rule`)).toBeTruthy();
    expect(screen.getByText(L.scanOmitted(2))).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: `${L.openLocation}: D:\\Portable\\tool.exe` }));
    await waitFor(() => expect(native.openPath).toHaveBeenCalledWith("D:\\Portable\\tool.exe"));

    fireEvent.click(screen.getByRole("button", { name: L.tracesConsentSettings }));
    await waitFor(() => expect(native.openPath).toHaveBeenCalledWith("ms-settings:privacy"));

    fireEvent.click(screen.getByRole("button", { name: `${L.copyPath}: C:\\Gone\\gone.exe` }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("C:\\Gone\\gone.exe"));
  });

  it("rescans on demand and closes through the header button", async () => {
    const onClose = vi.fn();
    render(<TracesPanel onClose={onClose} />);
    const L = t();
    await screen.findByText(L.tracesConsentEmpty);
    expect(native.consentOrphans).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: L.manageReload }));
    await waitFor(() => expect(native.consentOrphans).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(native.portableCandidates).toHaveBeenCalledTimes(2));

    fireEvent.click(screen.getByRole("button", { name: L.navBack }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("keeps an explicitly cataloged portable app across scans and removes only its catalog entry", async () => {
    const path = "D:\\Portable\\tool.exe";
    native.portableCandidates.mockResolvedValueOnce({ candidates: [{ exe_path: path, rule_name: "Tool rule" }], omitted: 0 });
    const L = t();
    const first = render(<TracesPanel onClose={() => {}} />);
    const add = await screen.findByRole("button", { name: `${L.tracesPortableRegister}: ${path}` });
    fireEvent.click(add);
    expect((add as HTMLButtonElement).disabled).toBe(true);
    expect(native.openPath).not.toHaveBeenCalled();
    first.unmount();

    render(<TracesPanel onClose={() => {}} />);
    await screen.findByText(L.tracesPortableEmpty);
    const summary = screen.getByText(L.tracesPortableCatalog(1));
    summary.closest("details")!.open = true;
    expect(screen.getByText(path)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: `${L.tracesPortableForget}: ${path}` }));
    expect(screen.queryByText(path)).toBeNull();
    expect(native.openPath).not.toHaveBeenCalled();
  });

  it("surfaces a failed scan as an error instead of an empty result", async () => {
    native.consentOrphans.mockRejectedValue("scan denied");
    render(<TracesPanel onClose={() => {}} />);
    expect((await screen.findByRole("alert")).textContent).toContain("scan denied");
    expect(screen.queryByText(t().tracesConsentEmpty)).toBeNull();
  });
});
