// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, renderHook } from "@testing-library/react";
import { useAppFilter } from "../hooks/useAppFilter";
import type { InstalledApp } from "../types";

afterEach(cleanup);
it("maps Copilot identities to current inventory and drops removed products", () => {
  const old: InstalledApp = { name: "Product", publisher: "Vendor", source: "HKCU", registry_key: "identity",
    version: "old", install_location: "/old", uninstall_string: "old-command", quiet_uninstall_string: "",
    estimated_size_kb: 1, install_date: "", display_icon: "" };
  const current = { ...old, version: "new", install_location: "/new", uninstall_string: "new-command" };
  const options: Parameters<typeof useAppFilter>[0] = { apps: [old], copilotList: [old], deferredQ: "",
    category: "all", sortCol: null, sortDesc: false, sizeOf: a => a.estimated_size_kb,
    ignorePub: [], ignoreName: [], setSortCol: vi.fn(), setSortDesc: vi.fn() };
  const { result, rerender } = renderHook(props => useAppFilter(props), { initialProps: options });
  rerender({ ...options, apps: [current] });
  expect(result.current.filtered).toEqual([current]);
  expect(result.current.filtered[0]).toBe(current);
  const other = { ...old, name: "Other", registry_key: "other" };
  rerender({ ...options, apps: [other, current], copilotList: [old, other] });
  expect(result.current.filtered).toEqual([current, other]);
  rerender({ ...options, apps: [other, current], deferredQ: "PROD", copilotList: null });
  expect(result.current.searchApps).toEqual([current]);
  expect(result.current.filtered).toEqual(result.current.searchApps);
  rerender({ ...options, apps: [other, current], deferredQ: "vendor", ignoreName: ["Other"] });
  expect(result.current.searchApps).toEqual([current]);
  rerender({ ...options, apps: [] });
  expect(result.current.filtered).toEqual([]);
  rerender({ ...options, apps: [current], copilotList: [] });
  expect(result.current.filtered).toEqual([]);
  rerender({ ...options, apps: [current], copilotList: null });
  expect(result.current.filtered).toEqual([current]);
});

it("sorts calendar days in both directions, leaving missing and invalid values last", () => {
  const apps = ["","2026-02-29","2026/1/2","20241231","20260102"].map((install_date,i):InstalledApp=>({
    name:"Product "+i, install_date, registry_key:String(i), source:"HKCU", publisher:"Vendor",version:"1",
    uninstall_string:"",quiet_uninstall_string:"",estimated_size_kb:0,display_icon:"",install_location:"",
  }));
  const setSortDesc=vi.fn();
  const options:Parameters<typeof useAppFilter>[0]={apps,copilotList:null,category:"all",sortCol:"date",sortDesc:true,
    deferredQ:"",ignorePub:[],ignoreName:[],setSortCol:vi.fn(),setSortDesc,sizeOf:a=>a.estimated_size_kb};
  const {result,rerender}=renderHook(p=>useAppFilter(p),{initialProps:options});
  const keys=()=>result.current.filtered.map(a=>Number(a.registry_key));
  expect(keys()).toEqual([2,4,3,0,1]);
  rerender({...options,sortDesc:false});
  expect(keys()).toEqual([3,2,4,0,1]);
  rerender({...options,sortCol:null});
  result.current.sortBy("date");
  expect(setSortDesc).toHaveBeenCalledWith(true);
});
