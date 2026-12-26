// @vitest-environment jsdom
import { act, renderHook } from "@testing-library/react";
import { expect, it } from "vitest";
import { useAppCoreState } from "../hooks/useAppCoreState";
import { appKey } from "../lib/appKey";
import { selectedApps } from "../lib/batchSelection";
import type { InstalledApp } from "../types";

const original: InstalledApp = {
  source: "HKCU", name: "Example", registry_key: "example", version: "1",
  publisher: "Publisher", install_location: "C:\\First", install_date: "20260606",
  uninstall_string: "uninstaller A", quiet_uninstall_string: "uninstaller A /S",
  estimated_size_kb: 10, display_icon: "",
};
const other = { ...original, registry_key: "second" };

it.each(["version", "publisher", "install_location", "install_date", "uninstall_string", "quiet_uninstall_string",
  "name", "source", "registry_key", "duplicate", "missing", "estimate", "same"])(
  "does not transfer a checked installation when refreshing %s", field => {
    const { result } = renderHook(useAppCoreState);
    const keep = field === "estimate" || field === "same";
    const next = field === "estimate" ? { ...original, estimated_size_kb: 42 } :
      field === "same" ? { ...original } : { ...original, [field]: "replacement" };
    const after = field === "duplicate" ? [original, { ...original, version: "2" }] : field === "missing" ? [] : [next];
    act(() => {
      result.current.setApps([original, other]);
      result.current.setSelected(original);
      result.current.setMulti(new Set([appKey(other), appKey(original)]));
      result.current.setApps([other, ...after]);
    });
    const { apps, multi, selected } = result.current;
    expect(selectedApps(apps, apps, multi).all).toEqual(keep ? [other, next] : [other]);
    expect(selected).toEqual(keep ? next : null);
    if (!keep) {
      act(() => result.current.setApps([original, other]));
      expect(result.current.multi).toEqual(new Set([appKey(other)]));
    }
  });

it("refuses ambiguous row keys and stale filtered projections", () => {
  const changed = { ...original, version: "2" };
  const keys = new Set([appKey(original)]);
  expect(selectedApps([original, changed], [original], keys).all).toEqual([]);
  expect(selectedApps([changed], [original], keys).current).toEqual([]);
});
