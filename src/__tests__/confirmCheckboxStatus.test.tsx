// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { ConfirmHost } from "../components/ui/ConfirmHost";
import { getConfirm, getConfirmChecked, requestConfirmEx, settleConfirm } from "../lib/confirm";
import { setLang, t } from "../i18n";
afterEach(() => { if (getConfirm()) act(() => settleConfirm(false)); cleanup(); setLang("zh"); });

it.each(["zh", "en"] as const)("keeps backup opt-in unchecked and shows its submitted consequence in %s", async lang => {
  setLang(lang);
  render(<ConfirmHost />);
  let answer!: ReturnType<typeof requestConfirmEx>;
  act(() => { answer = requestConfirmEx({ title: "Cleanup", checkbox: { label: "Backup",
    defaultChecked: false, status: t().cleanupBackupStatus } }); });
  expect(getConfirmChecked()).toBe(false);
  expect(screen.getByRole("status").textContent).toBe(t().cleanupBackupStatus(false));
  fireEvent.click(screen.getByRole("checkbox"));
  expect(screen.getByRole("status").textContent).toBe(t().cleanupBackupStatus(true));
  expect(getConfirmChecked()).toBe(true);
  act(() => settleConfirm(true));
  await expect(answer).resolves.toEqual({ ok: true, checked: true });
});

it.each(["zh", "en"] as const)("locks the approved choices in the final step and requires returning to edit in %s", async lang => {
  setLang(lang);
  render(<ConfirmHost />);
  const L = t();
  let answer!: ReturnType<typeof requestConfirmEx>;
  let stop = true;
  act(() => {
    answer = requestConfirmEx({
      title: "Review", danger: true, targets: ["sample"],
      checkbox: {label:"Backup", defaultChecked:true},
      toggle: {label:"Pause", initial:true, onChange: value => { stop=value; }},
    });
  });
  expect(document.activeElement).toBe(screen.getByRole("button", { name: L.cancel }));
  const start = () => fireEvent.click(screen.getByRole("button", { name: L.confirmTwoStepStart }));
  const option = (name:string) => screen.getByRole<HTMLInputElement>("checkbox", { name });
  start();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: L.confirmTwoStepBack }));
  for (const name of ["Backup","Pause"]) expect(option(name).disabled).toBe(true);
  expect(stop).toBe(true);
  expect(getConfirmChecked()).toBe(true);
  fireEvent.click(screen.getByRole("button", {name:L.confirmTwoStepBack}));
  for (const name of ["Backup","Pause"]) fireEvent.click(option(name));
  expect(stop).toBe(false);
  expect(getConfirmChecked()).toBe(false);
  expect(screen.queryByRole("button", { name: L.confirmTwoStepBack })).toBeNull();
  start();
  fireEvent.click(screen.getByRole("button", {name:L.confirmOk}));
  await expect(answer).resolves.toEqual({ok:true, checked:false});
});

it.each(["zh","en"] as const)("identifies reviewed history rows as records in %s", lang => {
  setLang(lang);
  render(<ConfirmHost/>);
  act(() => {void requestConfirmEx({title:t().deleteHistory, targets:["r1","r3"], targetsLabel:t().historyRemoveSelected(2)});});
  expect(screen.queryByText(t().cleanupReviewList(2))).toBeNull();
  fireEvent.click(screen.getByText(t().historyRemoveSelected(2)));
  expect(screen.getAllByRole("listitem").map(row=>row.textContent)).toEqual(["r1","r3"]);
});

it.each(["zh","en"] as const)("shows exact whitespace in every confirmation path in %s", async lang=>{
  setLang(lang);
  const {container}=render(<ConfirmHost/>);
  const paths=["D:\\Downloads\\Tool  A.msi","D:\\Downloads\\Tool A.msi"];
  let choices=0;
  let answer!: ReturnType<typeof requestConfirmEx>;
  act(()=>{answer=requestConfirmEx({title:"Review",targets:paths,targetContext:"C:\\App  Data",
    retained:paths,remove:paths.map(label=>({label,run:()=>{choices++;}})),actions:[{label:paths[0]!,run:()=>{choices++;}}],danger:true});});
  for (const group of container.querySelectorAll("details")) fireEvent.click(group.querySelector("summary")!);
  const rows=Array.from(container.querySelectorAll<HTMLElement>(".confirm-targets bdi"));
  expect(rows.map(row=>row.textContent)).toEqual(["C:\\App  Data",...paths,...paths]);
  const buttons=screen.getAllByRole("button").filter(node=>node.textContent?.includes("D:\\Downloads"));
  expect(buttons).toHaveLength(3);
  const styles=[...rows,...buttons].map(row=>getComputedStyle(row).whiteSpace);
  fireEvent.click(screen.getByRole("button",{name:t().cancel}));
  await expect(answer).resolves.toMatchObject({ok:false});
  expect(choices).toBe(0);
  expect(styles).toEqual(Array(8).fill("pre-wrap"));
});

it.each(["zh","en"] as const)("lists exact confirmed targets with no change to cancellation in %s", async lang => {
  setLang(lang);
  render(<ConfirmHost/>);
  const targets=["D:\\First\\same.exe","D:\\Second\\same.exe"];
  let answer!: ReturnType<typeof requestConfirmEx>;
  act(()=>{answer=requestConfirmEx({title:"Review",targets,danger:true});});
  const summary=screen.getByText(t().cleanupReviewList(2));
  expect(summary.closest("details")?.open).toBe(false);
  fireEvent.click(summary);
  expect(screen.getAllByRole("listitem").map(item=>item.textContent)).toEqual(targets);
  fireEvent.click(screen.getByRole("button",{name:t().cancel}));
  await expect(answer).resolves.toMatchObject({ok:false});
});
