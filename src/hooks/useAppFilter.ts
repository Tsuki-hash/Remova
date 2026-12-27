import { useCallback, useMemo } from "react";
import type { InstalledApp } from "../types";
import { appKey } from "../lib/appKey";
import { filterInventory } from "../lib/ignoreApps";
import { parseInstallDate, recentRange, LARGE_APP_KB } from "../lib/decision";
import type { CategoryId, SortCol, SortSoftware } from "../lib/categories";

export type { CategoryId, SortCol };

export function useAppFilter({
  apps,
  copilotList,
  deferredQ,
  category,
  sortCol,
  sortDesc,
  sizeOf,
  ignorePub,
  ignoreName,
  ignorePaths,
  setSortCol,
  setSortDesc,
}: {
  apps: InstalledApp[];
  copilotList: InstalledApp[] | null;
  deferredQ: string;
  category: CategoryId;
  sortCol: SortCol;
  sortDesc: boolean;
  sizeOf: (a: InstalledApp) => number;
  ignorePub: string[];
  ignoreName: string[];
  ignorePaths?: string[];
  setSortCol: (c: SortCol) => void;
  setSortDesc: (updater: boolean | ((d: boolean) => boolean)) => void;
}) {
  const visibleApps = useMemo(() => filterInventory(apps, ignorePub, ignoreName,ignorePaths), [apps, ignorePub, ignoreName,ignorePaths]);
  // Category buttons clear the optional smart filter but keep the text query.
  // Derive their counts from exactly the same visible inventory and query.
  const searchApps = useMemo(() => {
    const needle = deferredQ.trim().toLowerCase();
    return needle ? visibleApps.filter(app =>
      [app.name, app.publisher, app.install_location].some(field => field?.toLowerCase().includes(needle))) : visibleApps;
  }, [visibleApps, deferredQ]);
  const largeSize = category === "large" ? sizeOf : null;
  const filtered = useMemo(() => {
    // performance fix: this Map is only read in the `copilotList !== null` branch, yet it
    // was rebuilt (300 `appKey` hashes) on every recompute — including every
    // keystroke and every size-estimate batch, when the branch is unreachable.
    let list = copilotList === null ? searchApps : (() => {
      const current = new Map(searchApps.map(app => [appKey(app), app]));
      return copilotList.flatMap(app => {
        const latest = current.get(appKey(app));
        return latest ? [latest] : [];
      });
    })();
    if (category === "desktop") {
      list = list.filter((a) => a.source !== "Store");
    } else if (category === "store") {
      list = list.filter((a) => a.source === "Store");
    } else if (largeSize) {
      list = list.filter((a) => largeSize(a) > LARGE_APP_KB)
        .sort((a, b) => largeSize(b) - largeSize(a));
    } else if (category === "recent") {
      const range = recentRange();
      list = list.flatMap(app => {
        const time = range.includes(app.install_date);
        return time === null ? [] : [{ app, time }];
      }).sort((a,b) => b.time - a.time).map(row => row.app);
    }
    if (!sortCol) return list;
    if (sortCol === "date") {
      const direction = sortDesc ? -1 : 1;
      return list.map(app => ({ app, time: parseInstallDate(app.install_date)?.getTime() }))
        .sort((a, b) => a.time === undefined || b.time === undefined
          ? Number(a.time === undefined) - Number(b.time === undefined)
          : direction * (a.time - b.time))
        .map(row => row.app);
    }
    if (sortCol === "size") {
      const direction = sortDesc ? -1 : 1;
      return [...list].sort((a, b) => {
        const aKb = Math.max(0, a.estimated_size_kb);
        const bKb = Math.max(0, b.estimated_size_kb);
        return Number(aKb === 0) - Number(bKb === 0) || direction * (aKb - bKb);
      });
    }
    const s = [...list].sort((a,b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
    return sortDesc ? s.reverse() : s;
  }, [searchApps, copilotList, sortCol, sortDesc, largeSize, category]);

  const sortBy = useCallback<SortSoftware>(
    (col, descending) => {
      if (descending === undefined && sortCol === col && col !== null) setSortDesc((d) => !d);
      else {
        setSortCol(col);
        setSortDesc(descending ?? (col === "size" || col === "date"));
      }
    },
    [sortCol, setSortCol, setSortDesc],
  );

  return { filtered, sortBy, visibleApps, searchApps };
}
