// @vitest-environment jsdom
import {afterEach,it,expect,vi} from "vitest";
import {cleanup,render,screen,fireEvent,act} from "@testing-library/react";
import {ActionResult,actionResults} from "../components/ActionResult";
import {t} from "../i18n";
import {createRef} from "react";

afterEach(cleanup);

it("does not format a receipt outside its scope and lets only the latest operation publish",()=>{
  const store=actionResults();
  const target=createRef<HTMLButtonElement>();
  const first=store.begin("A");
  const content=vi.fn(()=>({subject:"one",detail:"retained"}));
  first(content);
  const view=render(<ActionResult returnTo={target} source={store} scope="B"/>);
  for(let i=0;i<10;i++)view.rerender(<ActionResult returnTo={target} source={store} scope="B"/>);
  expect(content).not.toHaveBeenCalled();
  view.rerender(<ActionResult returnTo={target} source={store} scope="A"/>);
  expect(screen.getByText("retained")).toBeTruthy();
  const next=store.begin("B");
  act(()=>{next(()=>({subject:"two",detail:"new"}));});
  expect(first(content,true)).toBe(false);
  view.rerender(<ActionResult returnTo={target} source={store} scope="B"/>);
  expect(screen.getByText("new")).toBeTruthy();
  fireEvent.click(screen.getByText(t().actionDismiss));
  expect(next(()=>({subject:"two"}))).toBe(false);
});
it("returns focus to a local action after dismissal without stealing focus",()=>{
  const store=actionResults();
  const target=createRef<HTMLButtonElement>();
  store.show(()=>({subject:"a"}));
  render(<section><button ref={target}>Reload</button><ActionResult returnTo={target} source={store}/></section>);
  const dismiss=screen.getByText(t().actionDismiss);
  dismiss.focus();fireEvent.click(dismiss);
  expect(document.activeElement).toBe(screen.getByText("Reload"));
  act(()=>store.show(()=>({subject:"new"})));
  const other=screen.getByText("Reload");
  other.focus();fireEvent.click(screen.getByText(t().actionDismiss));
  expect(document.activeElement).toBe(other);
});

it("keeps an unseen result when a different target finishes and is dismissed", () => {
  const store = actionResults();
  const target = createRef<HTMLButtonElement>();
  const a = store.begin("A");
  a(() => ({ subject: "first", detail: "unseen" }));
  store.show(null, "B");
  const b = store.begin("B");
  b(() => ({ subject: "second" }));
  const page = (scope: string) => <ActionResult returnTo={target} source={store} scope={scope}/>;
  const view = render(page("B"));
  expect(screen.queryByText("unseen")).toBeNull();
  fireEvent.click(screen.getByText(t().actionDismiss));
  expect(screen.queryByText(/second/)).toBeNull();
  expect(a(() => ({ subject: "stale" }), true)).toBe(false);
  view.unmount();
  const back = render(page("A"));
  expect(screen.getByText("unseen")).toBeTruthy();
  back.unmount();
  expect(store.read("A")).toBeNull();
});
