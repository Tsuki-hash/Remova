/**
 * Lightweight toast store. Mount ToastHost once; call toast.* anywhere.
 */
export type ToastKind = "success" | "error" | "info";

type Notice = {
  id: number;
  kind: ToastKind;
  message: string;
  sticky?: boolean;
  detail?: string;
  action?: {label:string;run:()=>void};
  /** Progress/status channel — only one toast per channel at a time. */
  channel?: string;
};

// One live card per copy history. The records never contain nested stacks.
export type ToastItem = Notice & { copies?: readonly Notice[] };
type ToastOptions = Omit<Notice,"id"|"kind"|"message"> & {ttl?:number; copy?:boolean};

function copyStack(copies: readonly Notice[]): ToastItem {
  return { ...copies[copies.length - 1]!, copies };
}

type Listener = () => void;

let items: ToastItem[] = [];
let seq = 1;
const listeners = new Set<Listener>();
const timers = new Map<number, ReturnType<typeof setTimeout>>();

function emit() {
  for (const l of listeners) l();
}

function push(
  kind: ToastKind,
  message: string,
  opts?: ToastOptions,
) {
  // Replace the result of one operation without dismissing other recoveries.
  const copies = opts?.copy ? items.find(x => x.copies)?.copies ?? [] : undefined;
  const retained = items.filter(previous => {
    if (previous.copies) return !copies;
    const replace = opts?.channel ? previous.channel === opts.channel
      : opts?.sticky && previous.sticky && !previous.channel && previous.kind === kind
        && previous.message === message && previous.detail === opts.detail;
    if (replace) cancelTimer(previous.id);
    return !replace;
  });
  const id = seq++;
  const item: ToastItem = {
    id,
    kind,
    message,
    sticky: opts?.copy || opts?.sticky,
    detail: opts?.detail,
    channel: opts?.channel,
    action: opts?.action,
  };
  // Evict only transient messages. A full stack of recovery notices can
  // still show the newest status in the host's scrollable region.
  while (retained.length >= 5) {
    const oldest = retained.findIndex(previous => !previous.sticky);
    if (oldest < 0) break;
    cancelTimer(retained[oldest]!.id);
    retained.splice(oldest, 1);
  }
  const current = copies ? copyStack([
    ...copies.filter(old => !item.channel || old.channel !== item.channel), item,
  ]) : item;
  items = [...retained, current];
  if (!item.sticky) {
 // Auto-dismiss quickly (3s); sticky remains opt-in for rare blocking alerts.
    const ttl = opts?.ttl ?? 3000;
    timers.set(id, setTimeout(() => dismissToast(id), ttl));
  }
  emit();
  return id;
}

function cancelTimer(id: number) {
  const t = timers.get(id);
  if (t !== undefined) {
    clearTimeout(t);
    timers.delete(id);
  }
}

export function dismissToast(id: number) {
  cancelTimer(id);
  items = items.flatMap(item => {
    if (!item.copies) return item.id === id ? [] : [item];
    const kept = item.copies.filter(receipt => receipt.id !== id);
    return kept.length ? [copyStack(kept)] : [];
  });
  emit();
}

export const toast = {
  success(
    message: string,
    opts?: ToastOptions,
  ) {
    return push("success", message, opts);
  },
  error(
    message: string,
    opts?: ToastOptions,
  ) {
 // Errors need longer on-screen time for screen readers / slow readers.
    return push("error", message, { ttl: 7000, ...opts });
  },
  info(
    message: string,
    opts?: ToastOptions,
  ) {
    return push("info", message, opts);
  },
  dismiss(id: number) {
    dismissToast(id);
  },
  clear() {
    for (const id of [...timers.keys()]) clearTimeout(timers.get(id));
    timers.clear();
    items = [];
    emit();
  },
};

export function getToasts(): ToastItem[] {
  return items;
}

export function subscribeToasts(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
