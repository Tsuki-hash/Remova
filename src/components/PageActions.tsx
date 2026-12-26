import { createContext, useContext, type ReactNode } from "react";
import { createPortal } from "react-dom";

export const HeadingHost = createContext<HTMLElement | null>(null);
export const ActionsHost = createContext<HTMLElement | null>(null);

/** Keep page controls with their state even when displayed next to the window title. */
export function PageActions({ children }: { children: ReactNode }) {
  const host = useContext(ActionsHost);
  return host ? createPortal(children, host) : <>{children}</>;
}
