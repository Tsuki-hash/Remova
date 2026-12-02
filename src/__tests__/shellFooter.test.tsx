// @vitest-environment jsdom
import { act, fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { ShellFooter } from "../components/ShellChrome";
import { api } from "../lib/api";
import { t } from "../i18n";

vi.mock("../lib/api", () => ({ api: { openPath: vi.fn() } }));

it("does not open an old release page after the footer update disappears", async () => {
  const info = { version: "9.0.0", url: "https://example.test/release", downloadUrl: "https://example.test/download" };
  let fail!: (error: Error) => void;
  vi.mocked(api.openPath).mockImplementationOnce(() => new Promise((_resolve, reject) => { fail = reject; }));
  const view = render(<ShellFooter updateInfo={info} />);
  fireEvent.click(screen.getByRole("button", { name: new RegExp(t().versionDownload) }));
  view.rerender(<ShellFooter updateInfo={null} />);
  await act(async () => { fail(new Error("download failed")); });
  expect(api.openPath).toHaveBeenCalledExactlyOnceWith(info.downloadUrl);
});
