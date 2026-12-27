import { useCallback, useLayoutEffect, useRef } from "react";

import type { Diagnostic, ErrorPublisher } from "./useDiagnostic";

type Retire = () => void;

/** Only a current read can report failure or recovery. A later write,
 * another panel or an identical message owns its own banner. */
export function useReadFailure(publish?: ErrorPublisher) {
  const retire = useRef<Retire | undefined>(undefined);
  const current = useRef(publish);
  useLayoutEffect(() => { current.current = publish; }, [publish]);
  const report = useCallback((message: Diagnostic | null) => {
    retire.current?.();
    retire.current = undefined;
    if (message !== null) {
      const release = current.current?.(message(), message);
      if (typeof release === "function") retire.current = release;
    }
  }, []);
  useLayoutEffect(() => () => report(null), [report]);
  return report;
}
