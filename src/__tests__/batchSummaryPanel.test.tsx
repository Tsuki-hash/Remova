// @vitest-environment jsdom
import { describe, expect, it, vi, afterEach } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";

// The batch summary is where a pending reboot used to look like a failure and
// offered a retry that could only be refused by the backend gate. It is
// rendered for real here rather than through a mock.
import { BatchSummaryPanel, BatchProgress } from "../components/BatchPanels";
import type { BatchItemResult } from "../components/BatchPanels";
import { setLang, t } from "../i18n";

function results(): BatchItemResult[] {
  return [
    { key: "a", name: "Alpha", status: "ok", detail: "deleted 3" },
    { key: "b", name: "Beta", status: "failed", detail: "locked" },
    { key: "c", name: "Gamma", status: "skipped", skipReason: "no-leftovers", detail: "" },
    { key: "d", name: "Delta", status: "reboot", detail: "reboot pending", officialDone: true },
  ];
}

describe("BatchSummaryPanel", () => {
  afterEach(() => { cleanup(); setLang("zh"); });

  it.each(["zh", "en"] as const)("uses the three skip reasons in %s independently of the detail text", lang => {
    setLang(lang);
    const L = t();
    render(<BatchSummaryPanel results={[
      { key: "a", name: "Alpha", status: "skipped", skipReason: "cancelled", detail: L.batchCancelled },
      { key: "b", name: "Beta", status: "skipped", skipReason: "protected", detail: L.cleanupNothingRemoved(1) },
      { key: "c", name: "Gamma", status: "skipped", skipReason: "no-leftovers", detail: L.cleanupNothingRemoved(0) },
    ]} onRetryFailed={vi.fn()} onDismiss={vi.fn()} />);
    expect(screen.getByText(L.batchSkippedCancelled)).toBeTruthy();
    expect(screen.getByText(L.batchSkippedBlocked)).toBeTruthy();
    expect(screen.getByText(L.batchSkippedNone)).toBeTruthy();
  });

  it("counts a pending reboot separately from real failures", () => {
    const { container } = render(
      <BatchSummaryPanel results={results()} onRetryFailed={vi.fn()} onDismiss={vi.fn()} />,
    );
    const totals = container.querySelector(".batch-totals")!;
    const summary = totals.textContent ?? "";
    expect(totals.querySelector('[data-status="failed"]')?.textContent).toBe("失败 1");
    expect(totals.querySelector('[data-status="reboot"]')?.textContent).toBe("待重启 1");
    expect(totals.children).toHaveLength(4);
    expect(summary).toContain("失败 1");
    expect(summary).toContain("待重启 1");
    expect(summary).not.toContain("失败 2");
    // The reboot row is labelled as pending, not as a failure.
    expect(screen.getByText("待重启")).toBeTruthy();
    expect(screen.getByText("Delta")).toBeTruthy();
  });

  it("keeps the retry action for genuine failures only", () => {
    const onRetryFailed = vi.fn();
    render(
      <BatchSummaryPanel results={results()} onRetryFailed={onRetryFailed} onDismiss={vi.fn()} />,
    );
    const retry = screen.getByText("重试失败项");
    retry.click();
    expect(onRetryFailed).toHaveBeenCalledTimes(1);
  });

  it("hides the retry action when nothing actually failed", () => {
    const only = results().filter((r) => r.status !== "failed");
    render(
      <BatchSummaryPanel results={only} onRetryFailed={vi.fn()} onDismiss={vi.fn()} />,
    );
    expect(screen.queryByText("重试失败项")).toBeNull();
  });

  it.each(["zh", "en"] as const)("names progress for the running batch in %s", lang => {
    setLang(lang);
    render(<BatchProgress index={2} total={5} current="Beta" />);
    expect(screen.getByText("2/5 · Beta")).toBeTruthy();
    const bar = screen.getByRole("progressbar", { name: t().batchProgressLabel, value: { min: 0, max: 5, now: 2, text: "2/5" } });
    expect(bar).toBeTruthy();
  });
});

it("makes cancellation immediately reachable next to a long active title",()=>{
  const title="Example ".repeat(40);
  const cancel=vi.fn();
  render(<BatchProgress index={1} total={3} current={title} onCancel={cancel}/>);
  const button=screen.getByRole("button",{name:t().batchCancel});
  expect(document.activeElement).toBe(button);
  expect(screen.getByTitle(title, { normalizer: text => text }).textContent).toContain(title);
  button.click();
  expect(cancel).toHaveBeenCalledOnce();
  cleanup();
});
