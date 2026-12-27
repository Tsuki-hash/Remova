// @vitest-environment jsdom
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { SoftwareListTable } from "../components/SoftwareListTable";
import { appKey } from "../lib/appKey";
import { t, setLang } from "../i18n";
import type { InstalledApp } from "../types";

function app(n: number): InstalledApp {
  return {
    name: `Demo App ${n}`,
    version: "1.0",
    publisher: "Acme",
    install_location: `C:\\Program Files\\Demo${n}`,
    uninstall_string: `"C:\\Program Files\\Demo${n}\\uninst.exe"`,
    quiet_uninstall_string: "",
    source: "HKLM64",
    registry_key: `HKLM64\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Demo${n}`,
    estimated_size_kb: 2048,
    install_date: "20260101",
    display_icon: "",
  };
}

const noop = () => {};

function props(over: Partial<Record<string, unknown>> = {}) {
  return {
    filtered: [app(1), app(2), app(3)],
    loading: false,
    q: "",
    category: "all" as const,
    onResetSearch: noop,
    sortCol: "name" as const,
    sortDesc: false,
    selected: null,
    multi: new Set<string>(),
    uninstallingKey: null,
    appKey: (a: InstalledApp) => a.name,
    sizeText: () => "2 MB",
    sizeOf: (a: InstalledApp) => a.estimated_size_kb,
    sortBy: noop,
    selectApp: noop,
    startUninstall: noop,
    analyze: noop,
    forceClean: noop,
    doIgnoreApp: noop,
    doIgnorePublisher: noop,
    toggleMulti: noop,
    setSelected: noop,
    ...over,
  };
}

beforeEach(() => cleanup());

// jsdom reports 0x0 for every element, which makes the virtualizer compute an empty viewport and
// render no rows. Give elements a real box before mount so the virtualization path is exercised.
const VIEWPORT_H = 600;
const VIEWPORT_W = 1100;

beforeAll(() => {
  for (const [prop, value] of [
    ["clientHeight", VIEWPORT_H],
    ["offsetHeight", VIEWPORT_H],
    ["clientWidth", VIEWPORT_W],
    ["offsetWidth", VIEWPORT_W],
  ] as const) {
    Object.defineProperty(HTMLElement.prototype, prop, {
      configurable: true,
      value,
    });
  }
  Object.defineProperty(Element.prototype, "getBoundingClientRect", {
    configurable: true,
    value: function (this: Element) {
      return {
        width: VIEWPORT_W,
        height: this === document.body ? VIEWPORT_H : 60,
        top: 0,
        left: 0,
        bottom: VIEWPORT_H,
        right: VIEWPORT_W,
        x: 0,
        y: 0,
        toJSON: () => ({}),
      };
    },
  });
});

describe("SoftwareListTable", () => {
  it("renders virtual rows tagged with their index so they can be measured", () => {
    const { container } = render(<SoftwareListTable {...props()} />);
    const rows = Array.from(
      container.querySelectorAll<HTMLTableRowElement>("tbody tr[data-index]"),
    );
    expect(rows.length).toBeGreaterThan(0);
 // data-index is what rowVirtualizer.measureElement keys measurements by.
    expect(rows[0]?.dataset.index).toBeDefined();
    expect(screen.getAllByText(/Demo App/).length).toBeGreaterThan(0);
  });

  it("row click selects the app and checkbox toggles multi-select", () => {
    const selectApp = vi.fn();
    const toggleMulti = vi.fn();
    const { container } = render(
      <SoftwareListTable {...props({ selectApp, toggleMulti })} />,
    );
    const row = container.querySelector<HTMLTableRowElement>("tbody tr[data-index]");
    if (!row) throw new Error("no virtual row rendered");
    fireEvent.click(row);
    expect(selectApp).toHaveBeenCalledTimes(1);
    expect(selectApp).toHaveBeenCalledWith(expect.objectContaining({ name: "Demo App 1" }));

    const box = row.querySelector('input[type="checkbox"]');
    if (!box) throw new Error("no row checkbox");
    fireEvent.click(box);
    expect(toggleMulti).toHaveBeenCalledWith("Demo App 1");
  });

  it("badges same-name install vectors without merging their rows", () => {
    const first = app(1);
    const second = {
      ...first,
      install_location: "D:\\Programs\\Demo1",
      registry_key: "HKCU\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Demo1",
    };
    const { container } = render(
      <SoftwareListTable
        {...props({
          filtered: [first, second],
          appKey: (a: InstalledApp) => a.registry_key,
        })}
      />,
    );
    const rows = container.querySelectorAll<HTMLTableRowElement>("tbody tr[data-index]");
    expect(rows.length).toBe(2);
    expect(screen.getAllByText(t().multiInstallChip(2)).length).toBe(2);
    expect(screen.getAllByTitle(t().multiInstallHint).length).toBe(2);
  });

  it("shows the empty state without throwing when nothing matches", () => {
    render(<SoftwareListTable {...props({ filtered: [] })} />);
    expect(screen.queryAllByText(/Demo App/)).toHaveLength(0);
  });

  it("offers one action to clear an empty filtered view", () => {
    const onResetSearch = vi.fn();
    render(<SoftwareListTable {...props({ filtered: [], q: "missing", onResetSearch })} />);
    fireEvent.click(screen.getByRole("button", { name: t().clearSoftwareSearch }));
    expect(onResetSearch).toHaveBeenCalledOnce();
  });

  it("uses arrow keys on focused rows without intercepting controls in the row", () => {
    const selectApp = vi.fn();
    const { container } = render(<SoftwareListTable {...props({ selectApp })} />);
    const [first, second] = container.querySelectorAll<HTMLTableRowElement>("tbody tr[data-index]");
    if (!first || !second) throw new Error("two virtual rows must be visible");
    first.focus();
    fireEvent.keyDown(first, { key: "ArrowDown" });
    expect(document.activeElement).toBe(second);
    expect(selectApp).toHaveBeenLastCalledWith(expect.objectContaining({ name: "Demo App 2" }));
    const checkbox = screen.getByRole("checkbox", { name: "Demo App 2" });
    checkbox.focus();
    fireEvent.keyDown(checkbox, { key: "ArrowUp" });
    expect(document.activeElement).toBe(checkbox);
    expect(selectApp).toHaveBeenCalledOnce();
  });

  it("renders skeletons while loading with no data yet", () => {
    const { container } = render(
      <SoftwareListTable {...props({ filtered: [], loading: true })} />,
    );
    expect(container.querySelectorAll(".remova-skeleton").length).toBeGreaterThan(0);
  });
});

it.each(["zh","en"] as const)("distinguishes installation checkboxes after speech whitespace normalization in %s", language=>{
  setLang(language);
  try{
    const first={...app(1),name:"Demo App"};
    const other={...app(2),name:"Demo  App"};
    const toggleMulti=vi.fn();
    render(<SoftwareListTable {...props({filtered:[first,other,app(3)],appKey,toggleMulti,batchMode:true})}/>);
    const names:string[]=[];
    const boxes=screen.getAllByRole("checkbox",{name:name=>{
      if(!name.includes("Demo App")||name.endsWith("3"))return false;
      names.push(name);
      return true;
    }});
    expect(boxes).toHaveLength(2);
    expect.soft(new Set(names).size).toBe(2);
    expect(screen.getByRole("checkbox",{name:"Demo App 3"})).toBeTruthy();
    fireEvent.click(boxes[1]!);
    expect(toggleMulti).toHaveBeenCalledExactlyOnceWith(appKey(other));
  }finally{setLang("zh");}
});

it.each(["zh","en"] as const)("names every software action by the actual installation in %s", language=>{
  setLang(language);
  try{
    const machine={...app(1),registry_key:"Registered App"};
    const user={...machine,source:"HKCU"};
    const other={...machine,registry_key:"Registered  App"};
    const startUninstall=vi.fn(),analyze=vi.fn();
    const filtered=[machine,user,other,app(3)];
    render(<SoftwareListTable {...props({filtered,appKey,startUninstall,analyze})}/>);
    for(const label of [t().uninstall,t().rowMore]){
      const names:string[]=[];
      const buttons=screen.getAllByRole("button",{name:name=>{
        if(!name.startsWith(label))return false;
        names.push(name);
        return true;
      }});
      expect(buttons).toHaveLength(4);
      expect.soft(new Set(names).size).toBe(4);
      names.forEach((name,i)=>expect.soft(name).toContain(filtered[i]!.name));
      expect.soft(names[0]).toContain(t().sourceHklm64);
      expect.soft(names[1]).toContain(t().sourceHkcu);
      fireEvent.click(buttons[1]!);
      if(label===t().rowMore)fireEvent.click(screen.getByText(t().rowAnalyze));
    }
    expect(startUninstall).toHaveBeenCalledExactlyOnceWith(user);
    expect(analyze).toHaveBeenCalledExactlyOnceWith(user);
  }finally{setLang("zh");}
});

it("highlights only the selected installation when the name and registry path coincide", () => {
  const machine = app(1);
  const user = { ...machine, source: "HKCU" };
  const { container } = render(
    <SoftwareListTable {...props({ filtered: [machine, user], selected: user, appKey })} />,
  );
  const selected = container.querySelectorAll('tbody tr[aria-selected="true"]');
  expect(selected).toHaveLength(1);
  expect(selected[0]?.getAttribute("data-index")).toBe("1");
});

it.each([false,true])("keeps return focus attached to a refreshed row unless the user moved, manual %s", manual=>{
  const returnRow={current:appKey(app(2))};
  const focusSearch=vi.fn();
  const renderList=(filtered:InstalledApp[])=> <SoftwareListTable {...props({filtered,appKey})} returnRow={returnRow} focusSearch={focusSearch} />;
  const view=render(renderList([app(1),app(2),app(3)]));
  const row=screen.getByRole("checkbox",{name:"Demo App 2"}).closest("tr");
  expect(document.activeElement).toBe(row);
  const other=screen.getByRole("checkbox",{name:"Demo App 1"});
  if(manual)other.focus();
  view.rerender(renderList([app(3),app(1),app(2)]));
  expect(document.activeElement).toBe(manual?other:screen.getByRole("checkbox",{name:"Demo App 2"}).closest("tr"));
  view.rerender(renderList([app(3),app(1)]));
  if(manual){
    expect(document.activeElement).toBe(other);
    expect(focusSearch).not.toHaveBeenCalled();
  } else expect(focusSearch).toHaveBeenCalledOnce();
});

it.each([true,false])("aligns installation dates and size headings in batch mode %s", async batchMode => {
  const sortBy = vi.fn();
  const filtered = [app(1), {...app(2),install_date:"2026-02-29"}, {...app(3),install_date:""}];
  const {container} = render(<SoftwareListTable {...props({filtered,batchMode,sortBy,sortCol:"date",sortDesc:true})} />);
  const header = await screen.findByRole("columnheader", {name:new RegExp(t().detailDate)});
  expect(header.getAttribute("aria-sort")).toBe("descending");
  expect(screen.getByRole("columnheader",{name:/登记大小/})).toBeTruthy();
  const dates = [...container.querySelectorAll("td.app-install-date")];
  expect(dates.map(n=>n.textContent)).toEqual(["2026-01-01","—","—"]);
  expect(container.textContent).not.toContain("2026-02-29");
  expect(container.querySelectorAll("thead th").length).toBe(batchMode ? 5 : 4);
  expect(container.querySelectorAll("tbody tr[data-index='0'] td").length).toBe(batchMode ? 5 : 4);
  fireEvent.click(screen.getByRole("button",{name:t().detailDate}));
  expect(sortBy).toHaveBeenCalledWith("date");
});

it("keeps date help accessible and moves valid dates under the name in a narrow list", () => {
  const width = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth")!;
  const filtered = [{...app(1), install_date:"2024/02/29"}, {...app(2), install_date:""}];
  try {
    const wide = render(<SoftwareListTable {...props({filtered})}/>);
    const info = screen.getByRole("button",{name:t().installDateInfo});
    fireEvent.click(info);
    expect(screen.getByRole("note").textContent).toBe(t().installDateHint);
    fireEvent.keyDown(info,{key:"Escape"});
    expect(screen.queryByRole("note")).toBeNull();
    wide.unmount();
    Object.defineProperty(HTMLElement.prototype,"clientWidth",{configurable:true,value:620});
    setLang("en");
    const narrow = render(<SoftwareListTable {...props({filtered,batchMode:false})}/>);
    expect(narrow.container.querySelectorAll("thead th")).toHaveLength(3);
    expect(narrow.container.querySelectorAll("td.app-install-date")).toHaveLength(0);
    expect(narrow.container.querySelectorAll("time")).toHaveLength(1);
    expect(narrow.container.querySelector("time")?.parentElement?.textContent).toContain(t().detailDate);
    expect(narrow.container.querySelector("time")?.dateTime).toBe("2024-02-29");
  } finally {
    Object.defineProperty(HTMLElement.prototype,"clientWidth",width);
    setLang("zh");
  }
});
