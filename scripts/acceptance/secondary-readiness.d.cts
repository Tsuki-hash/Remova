/** Minimal browser contract for replaying the actual observer on rendered panels. */
export function inspectTool(page: {
  waitForFunction(fn: (selector: string) => unknown, selector: string, options: {timeout:number}): Promise<{
    jsonValue(): Promise<unknown>;
    dispose(): Promise<void>;
  }>;
}, name: string): Promise<"ready" | "protected">;
