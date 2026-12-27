import { useCallback, useState } from "react";
import { diagnosticReason, formatError, type ErrorContext } from "../lib/format";

export type Diagnostic = () => string;
export type ErrorPublisher = (text: string, render?: Diagnostic) => void | (() => void);

/** Keep the cause, never an Error with its stack or a translated snapshot. */
export function diagnostic(error: unknown, context?: ErrorContext): Diagnostic {
  const reason = diagnosticReason(error);
  return () => formatError(reason, context);
}

/** A display language change must not issue a request or publish a new banner. */
export function useDiagnostic() {
  const [render, setRender] = useState<Diagnostic | null>(null);
  const update = useCallback((next: Diagnostic | null) => setRender(() => next), []);
  return [render?.() ?? null, update] as const;
}
