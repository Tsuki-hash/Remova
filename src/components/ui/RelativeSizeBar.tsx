import "./RelativeSizeBar.css";

export function RelativeSizeBar({ sizeKb, maxKb, incomplete = false }: {
  sizeKb: number;
  maxKb: number;
  incomplete?: boolean;
}) {
  if (!(maxKb > 0 && sizeKb > 0)) return null;
  return (
    <span className="remova-size-rail" aria-hidden="true">
      <span data-incomplete={incomplete || undefined} style={{ width: `${Math.min(100, sizeKb / maxKb * 100)}%` }} />
    </span>
  );
}
