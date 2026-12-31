// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { BatchActionBar } from "../components/BatchActionBar";
import { appKey } from "../lib/appKey";
import { t } from "../i18n";
import type { InstalledApp } from "../types";

afterEach(cleanup);
it("keeps hidden selections inspectable and requires an explicit scope change even with no visible matches", () => {
  const apps = ["Alpha","Beta"].map(name => ({ name, registry_key:name, source:"HKCU", version:"1" } as InstalledApp));
  const props = { apps, multi:new Set(apps.map(appKey)), batching:false, blocked:false,
    onCancelOrClear:vi.fn(), onRemove:vi.fn(), onStart:vi.fn() };
  const L = t();
  const view = render(<BatchActionBar {...props} filtered={[apps[1]!]} />);
  fireEvent.click(screen.getByRole("button", { name:L.batchUninstall + " (1)" }));
  expect(props.onStart).toHaveBeenLastCalledWith(false);
  fireEvent.click(screen.getByText(L.batchSelected(2,1)));
  fireEvent.click(screen.getByRole("button", { name:L.batchRemove + " Alpha 1" }));
  expect(props.onRemove).toHaveBeenCalledWith(appKey(apps[0]!));
  fireEvent.change(screen.getByRole("combobox"), { target: { value:"all" } });
  fireEvent.click(screen.getByRole("button", { name:L.batchUninstall + " (2)" }));
  expect(props.onStart).toHaveBeenLastCalledWith(true);
  view.rerender(<BatchActionBar {...props} filtered={[]} />);
  expect(screen.getByRole<HTMLButtonElement>("button", {name:L.batchUninstall + " (0)"}).disabled).toBe(true);
  expect(props.multi.size).toBe(2);
});

it("names each removal by location and registration even in reverse order", () => {
  const apps = ["A","B"].map(key => ({ name:"Demo", registry_key:key, source:"HKCU", version:"1",
    install_location:"C:\\Apps\\"+key } as InstalledApp));
  const props = { apps, filtered:apps, multi:new Set(apps.map(appKey)), batching:false, blocked:false,
    onCancelOrClear:vi.fn(), onRemove:vi.fn(), onStart:vi.fn() };
  const view = render(<BatchActionBar {...props} />);
  fireEvent.click(screen.getByText(t().batchSelected(2,0)));
  for (const order of [apps, [...apps].reverse()]) {
    view.rerender(<BatchActionBar {...props} apps={order}/>);
    for (const a of apps) {
      fireEvent.click(screen.getByRole("button",{name:[t().batchRemove,a.name,a.version,a.source,a.install_location,a.registry_key].join(" ")}));
      expect(props.onRemove).toHaveBeenLastCalledWith(appKey(a));
    }
  }
});

it.each(["first","middle","last","close","single"])("keeps a keyboard target after %s",mode=>{
  const apps=(mode==="single"?["A"]:["A","B","C"]).map(name=>({name,registry_key:name,source:"HKCU",version:"1"} as InstalledApp));
  function View(){
    const [multi,change]=useState(new Set(apps.map(appKey)));
    return <><button>Search</button>{multi.size>0&&<BatchActionBar apps={apps} filtered={apps}
      multi={multi} batching={false} blocked={false} returnFocus={()=>screen.getByText("Search").focus()} onCancelOrClear={()=>change(new Set())}
      onRemove={key=>change(new Set([...multi].filter(k=>k!==key)))} onStart={vi.fn()}/>}</>;
  }
  render(<View/>);
  fireEvent.click(document.querySelector("summary")!);
  const buttons=screen.getAllByText(t().batchRemove);
  const button=mode==="close"?screen.getByText(t().batchDismiss):buttons[mode==="last"?2:mode==="middle"?1:0]!;
  button.focus();fireEvent.click(button);
  expect(document.activeElement).toBe(mode==="single"||mode==="close"?screen.getByText("Search"):buttons[mode==="middle"?2:1]);
});
