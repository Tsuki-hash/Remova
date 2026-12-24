/** Single source for software-list category ids. */
export type CategoryId = "all" | "desktop" | "store" | "large" | "recent";
export type SortCol = "name" | "size" | null;
export type SortSoftware = (column: SortCol, descending?: boolean) => void;
