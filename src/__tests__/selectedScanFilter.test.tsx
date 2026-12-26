// @vitest-environment jsdom
import { cleanupItemKey } from "../lib/cleanupPlan";
import { useState } from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { ScanLeftoversView } from "../components/ScanLeftoversView";
import { setLang, t } from "../i18n";
import type { CleanupItem, InstalledApp } from "../types";
vi.mock("@tanstack/react-virtual", () => ({ useVirtualizer: ({ count }: { count: number }) => ({
  getVirtualItems: () => Array.from({ length: count }, (_, index) => ({ key: index, index, start: index * 72 })),
  getTotalSize: () => count * 72, measureElement: vi.fn(),
}) }));
afterEach(() => { cleanup(); setLang("zh"); });
const item = (path: string, kind: "file" | "registry", bucket: string): CleanupItem => ({ path, kind, bucket,
  score: 90, confidence: "confirmed", risk: "low", reason: "", evidence: [] });
const items = [item("C:\\App\\one", "file", "programFiles"), item("HKCU\\Software\\sample", "registry", "registry")];
const app = { name: "sample", install_location: "C:\\App" } as InstalledApp;

it("excludes protected rows even when bulk selecting the visible results", () => {
  const toggle = vi.fn(), select = vi.fn();
  const protectedItems = [{shared:true},{service_bound:true},{user_data:true},
    {evidence:[{code:"scope_blocked",label:"Changed",weight:0,detail:""}]}]
    .map((extra,i)=>({...items[0]!,path:"protected-"+i,...extra}));
  render(<ScanLeftoversView scan={{app_name:"sample",items:[...items,...protectedItems]}} scanning={false}
    selectedPaths={new Set()} evidence={null} aiNotes={{}} orphanLabel="orphans" onEvidence={() => {}}
    onTogglePath={toggle} onSelectVisible={select} filterApp={app} />);
  fireEvent.click(screen.getByRole("button",{name:`${t().bucketKeep} · 4`}));
  fireEvent.click(screen.getByRole("button",{name:t().selectVisible}));
  expect(select).toHaveBeenCalledWith(items.map(cleanupItemKey),true);
  for(const row of protectedItems) {
    const box=screen.getByRole<HTMLInputElement>("checkbox",{name:row.path});
    expect(box.disabled).toBe(true);
    fireEvent.click(screen.getByText(row.path));
  }
  expect(toggle).not.toHaveBeenCalled();
});

it.each(["zh", "en"] as const)("selects the whole filtered result and preserves hidden selections in %s", lang => {
  setLang(lang);
  const extra = { ...item("HKCU\\Software\\review", "registry", "registry"), risk: "medium" as const };
  function Harness() {
    const [selected, setSelected] = useState(new Set(items.map(cleanupItemKey)));
    return <ScanLeftoversView scan={{ app_name: "sample", items: [...items, extra] }} scanning={false}
      selectedPaths={selected} evidence={null} aiNotes={{}} orphanLabel="orphans" onEvidence={() => {}}
      onTogglePath={() => {}} kindFilter="registry" filterApp={app}
      onSelectVisible={(paths, checked) => setSelected(previous => {
        const next = new Set(previous);
        for (const path of paths) { if (checked) next.add(path); else next.delete(path); }
        return next;
      })} />;
  }
  render(<Harness />);
  const all = screen.getByRole<HTMLInputElement>("checkbox", { name: t().selectVisible });
  expect(all.indeterminate).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: t().selectVisible }));
  expect(all.checked).toBe(true);
  expect(all.indeterminate).toBe(false);
  expect(screen.getByRole<HTMLInputElement>("checkbox", { name: extra.path }).checked).toBe(true);
  expect(screen.getByText(t().scanSelectionScope(2, 3, 1))).toBeTruthy();
  fireEvent.click(all);
  expect(all.checked).toBe(false);
  expect(screen.getByText(t().scanSelectionScope(2, 1, 1))).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: t().onlySelected }));
  expect(all.disabled).toBe(true);
  expect(screen.getByRole<HTMLButtonElement>("button", { name: t().selectVisible }).disabled).toBe(true);
});

it("toggles a row once, keeps evidence independent and blocks selection during scanning", () => {
  const toggle = vi.fn();
  const evidence = vi.fn();
  function Harness({ scanning = false }: { scanning?: boolean }) {
    const [selected, setSelected] = useState(new Set<string>());
    return <ScanLeftoversView scan={{ app_name: "sample", items }} scanning={scanning}
      selectedPaths={selected} evidence={null} aiNotes={{}} orphanLabel="orphans" onEvidence={evidence}
      onTogglePath={path => { toggle(path); setSelected(previous => {
        const next = new Set(previous); if (next.has(path)) next.delete(path); else next.add(path); return next;
      }); }} />;
  }
  const view = render(<Harness />);
  const box = screen.getByRole<HTMLInputElement>("checkbox", { name: items[0]!.path });
  fireEvent.click(screen.getByText(items[0]!.path));
  expect(box.checked).toBe(true);
  fireEvent.click(box);
  expect(box.checked).toBe(false);
  expect(toggle).toHaveBeenCalledTimes(2);
  fireEvent.click(screen.getByRole("button", { name: `${t().orphanEvidenceTitle}: ${t().kindLabel("file")} — ${items[0]!.path}` }));
  expect(evidence).toHaveBeenCalledOnce();
  expect(toggle).toHaveBeenCalledTimes(2);
  view.rerender(<Harness scanning />);
  fireEvent.click(screen.getByText(items[0]!.path));
  fireEvent.click(box);
  expect(box.disabled).toBe(true);
  expect(toggle).toHaveBeenCalledTimes(2);
});

it("renders evidence in the active language after switching a memoized row", () => {
  const sample = { ...items[1]!, evidence: [{ code: "shell_class", label: "Classes key name matches product", weight: 35, detail: "xiaomi-mimo" }] };
  function Harness() {
    const [evidence, setEvidence] = useState<string | null>(null);
    return <ScanLeftoversView scan={{ app_name: "sample", items: [sample] }} scanning={false}
      selectedPaths={new Set()} evidence={evidence} aiNotes={{}} orphanLabel="orphans"
      onTogglePath={() => {}} onEvidence={setEvidence} />;
  }
  setLang("zh");
  const view = render(<Harness />);
  fireEvent.click(screen.getByRole("button", { name: `${t().orphanEvidenceTitle}: ${t().kindLabel("registry")} — ${sample.path}` }));
  expect(screen.getByText("Classes 注册项名称匹配软件 (35) — xiaomi-mimo")).toBeTruthy();
  setLang("en");
  view.rerender(<Harness />);
  expect(screen.getByText("Classes key name matches product (35) — xiaomi-mimo")).toBeTruthy();
});

it.each(["zh", "en"] as const)("switches identical evidence by action and restores focus in %s", lang => {
  setLang(lang);
  const dir = { ...items[0]!, reason: "same evidence", kind: "dir" as const };
  const path = { ...dir, kind: "path" as const };
  function Harness() {
    const [evidence, setEvidence] = useState<string | null>(null);
    return <ScanLeftoversView scan={{ app_name: "sample", items: [dir, path] }} scanning={false}
      selectedPaths={new Set()} evidence={evidence} aiNotes={{}} orphanLabel="orphans"
      onTogglePath={() => {}} onEvidence={setEvidence} />;
  }
  render(<Harness />);
  const first=screen.getByRole("button",{name:`${t().orphanEvidenceTitle}: ${t().rvDirectory} — ${dir.path}`});
  const second=screen.getByRole("button",{name:`${t().orphanEvidenceTitle}: ${t().rvScopeUnknown} — ${dir.path}`});
  fireEvent.click(first);
  expect(first.getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByRole("region").id).toBe(first.getAttribute("aria-controls"));
  expect(document.activeElement).toBe(screen.getByRole("region"));
  fireEvent.click(second);
  expect(first.getAttribute("aria-expanded")).toBe("false");
  expect(second.getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByText("same evidence", { selector: "[role=region]" })).toBeTruthy();
  fireEvent.keyDown(screen.getByRole("region"), { key: "Escape" });
  expect(document.activeElement).toBe(second);
  expect(screen.queryByRole("region")).toBeNull();
  fireEvent.click(second);
  fireEvent.click(second);
  expect(second.getAttribute("aria-expanded")).toBe("false");
});

it.each(["zh", "en"] as const)("keeps hidden selection and combines Selected only with the type filter in %s", lang => {
  setLang(lang);
  const toggle = vi.fn();
  render(<ScanLeftoversView scan={{ app_name: "sample", items }} scanning={false} selectedPaths={new Set([cleanupItemKey(items[0]!)])}
    evidence={null} aiNotes={{}} orphanLabel="orphans" onTogglePath={toggle} onEvidence={() => {}}
    kindFilter="registry" filterApp={app} onClearKindFilter={() => {}} />);
  expect(screen.getByText(t().scanSelectionScope(1, 1, 1))).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: t().onlySelected }));
  expect(screen.getByText(t().selectedFilterEmpty)).toBeTruthy();
  expect(screen.getByText(t().scanSelectionScope(0, 1, 1))).toBeTruthy();
  expect(toggle).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: t().onlySelected }));
  expect(screen.getByRole("checkbox", { name: items[1]!.path })).toBeTruthy();
});

it("keeps the exit toggle after unchecking the final visible selection", () => {
  function Harness() {
    const [selected, setSelected] = useState(new Set([cleanupItemKey(items[0]!)]));
    return <ScanLeftoversView scan={{ app_name: "sample", items }} scanning={false} selectedPaths={selected}
      evidence={null} aiNotes={{}} orphanLabel="orphans" onEvidence={() => {}}
      onTogglePath={path => setSelected(previous => { const next = new Set(previous); next.delete(path); return next; })} />;
  }
  render(<Harness />);
  fireEvent.click(screen.getByRole("button", { name: t().onlySelected }));
  fireEvent.click(screen.getByRole("checkbox", { name: items[0]!.path }));
  expect(screen.getByText(t().selectedFilterEmpty)).toBeTruthy();
  expect(screen.getByRole("button", { name: t().onlySelected }).getAttribute("aria-pressed")).toBe("true");
  fireEvent.click(screen.getByRole("button", { name: t().onlySelected }));
  expect(screen.getAllByRole("checkbox")).toHaveLength(2);
});

it.each(["zh","en"] as const)("identifies same-text PATH selections by scope in %s", lang=>{
  setLang(lang);
  const toggle=vi.fn();
  const entries=["Machine","User"].map(scope=>({...item("C:\\App\\bin","file","other"),
    kind:"path" as const,reason:"PATH entry ("+scope+")"}));
  render(<ScanLeftoversView scan={{app_name:"sample",items:entries}} scanning={false}
    selectedPaths={new Set()} evidence={null} aiNotes={{}} orphanLabel="orphans"
    onEvidence={()=>{}} onTogglePath={toggle}/>);
  [t().rvScopeMachine,t().rvScopeUser].forEach((scope,i)=>{
    expect(screen.getByRole("button",{name:`${t().orphanEvidenceTitle}: ${scope} — ${entries[i]!.path}`})).toBeTruthy();
    fireEvent.click(screen.getByRole("checkbox",{name:scope+" · "+entries[i]!.path}));
    expect(toggle).toHaveBeenLastCalledWith(cleanupItemKey(entries[i]!));
  });
});
