import type { FullCleanupReport } from "../types";

// Identity is kept outside the serializable view. Every evidence consumer
// resolves the same original report, even after several rounds of filtering.
type Projection = { source: FullCleanupReport; indices: number[]; hidden: boolean };
const projections = new WeakMap<object, Projection>();

export const projectionOf = (report: object) => projections.get(report);
export const reviewSource = (report: FullCleanupReport) => projectionOf(report)?.source ?? report;
export function linkProjection(view: object, source: FullCleanupReport, indices: number[], hidden: boolean) {
  const previous = projectionOf(source);
  projections.set(view, {
    source: previous?.source ?? source,
    indices: previous ? indices.map(index => previous.indices[index]!) : indices,
    hidden: hidden || Boolean(previous?.hidden),
  });
}
