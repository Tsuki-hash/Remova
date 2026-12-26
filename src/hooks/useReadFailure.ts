import { useCallback, useLayoutEffect, useRef } from "react";

type Retire = () => void;
type Publish = (message: string) => void | Retire;

/** Only a current read can report failure or recovery. A later write,
 * another panel or an identical message owns its own banner. */
export function useReadFailure(publish?: Publish) {
  const retire = useRef<Retire | undefined>(undefined);
  const current = useRef(publish);
  useLayoutEffect(() => { current.current = publish; }, [publish]);
  const report = useCallback((message: string | null) => {
    retire.current?.();
    retire.current = undefined;
    if (message !== null) {
      const release = current.current?.(message);
      if (typeof release === "function") retire.current = release;
    }
  }, []);
  useLayoutEffect(() => () => report(null), [report]);
  return report;
}
