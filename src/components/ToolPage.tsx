import { createContext, useContext, useRef, type ComponentProps, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { HeadingHost } from "./PageActions";
import { AppStack } from "./AppStack";
import { ToolTitle, type ToolId } from "./MoreToolCard";
import "./ToolPage.css";

// A disk check stays mounted while a migration is open. Only the active tool
// owns the shell title. Dialogs and standalone panels keep their own heading.
export const ActiveTool = createContext<ToolId | null>(null);

type Art = ComponentProps<typeof AppStack>["variant"];

export function TaskIntro({ title, hint, art, children }: {
  title: ReactNode;
  hint?: ReactNode;
  art: Art;
  children?: ReactNode;
}) {
  return <div className="home-overview page-summary task-intro">
    <AppStack variant={art} />
    <h3>{title}</h3>
    {hint && <div className="task-intro-hint">{hint}</div>}
    {children}
  </div>;
}

// A disabled refresh button loses focus before the read completes.
export function moveReloadFocus(event: React.MouseEvent<HTMLButtonElement>, destination: HTMLElement|null) {
  if(document.activeElement===event.currentTarget) destination?.focus({preventScroll:true});
}

export function useToolReload(scan: () => Promise<unknown>) {
  const heading = useRef<HTMLHeadingElement>(null);
  const reload = (event: React.MouseEvent<HTMLButtonElement>) => {
    moveReloadFocus(event,heading.current);
    void scan();
  };
  return { heading, reload };
}

export function ToolPageHeader({ tool, title, titleRef, back, headline, hint, art, children }: {
  tool: ToolId;
  title: string;
  titleRef?: React.Ref<HTMLHeadingElement>;
  back?: ReactNode;
  headline: ReactNode;
  hint?: ReactNode;
  art: Art;
  children?: ReactNode;
}) {
  const current = useContext(ActiveTool);
  const host = useContext(HeadingHost);
  const heading = <div className="tool-page-title" data-tauri-drag-region>
    {back}
    <ToolTitle tool={tool} ref={titleRef} tabIndex={-1} data-tauri-drag-region>{title}</ToolTitle>
  </div>;
  return <>
    {current === tool && host ? createPortal(heading, host) : heading}
    <TaskIntro title={headline} hint={hint} art={art} />
    {children && <div className="tool-page-actions">{children}</div>}
  </>;
}
