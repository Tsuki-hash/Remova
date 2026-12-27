/** Minimal browser contract for replaying the actual observer on rendered panels. */
interface ToolPage {
  waitForFunction(fn: (selector: string) => unknown, selector: string, options: {timeout:number; polling:number}): Promise<{
    jsonValue(): Promise<unknown>;
    dispose(): Promise<void>;
  }>;
}
interface Diagnostics {
  pending: string[] | null;
  visibility: string;
  durations: Record<string,number>;
}
interface ToolOutcome {
  usable: boolean;
  coverage: string;
  protection: "not-assessed" | "refusal-observed" | "verified";
  diagnostics?: Diagnostics;
}
export function inspectTool(page: ToolPage, name: string): Promise<"ready" | "protected">;
export function observeTool(page: ToolPage & {
  evaluate(fn: () => Diagnostics): Promise<Diagnostics>;
}, name: string): Promise<ToolOutcome>;
export function inspectRestrictedTool(page: ToolPage & {
  locator(selector: string): {
    getByText(text: string, options: {exact:true}): {isVisible(): Promise<boolean>};
  };
}, name: string, expected: {notice:string; blocked:boolean},
  readEvidence: () => Promise<{selectable:boolean; writes:number; unchanged:boolean}>): Promise<ToolOutcome>;
