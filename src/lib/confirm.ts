/**
 * Promise-based confirm dialog store.
 * UI mounts ConfirmHost once; callers `await requestConfirm(...)`.
 */
export type ConfirmCheckbox = {
  required?: boolean;
  label: string;
  defaultChecked?: boolean;
  /** Visible consequence of the current checkbox choice. */
  status?: (checked: boolean) => string;
};

export type ConfirmOptions = {
  progress?: boolean;
  /** An asynchronous check must not replace a newer dialog or outlive its view. */
  signal?: AbortSignal;
  title: string;
  message?: string;
  confirmLabel?: string;
  /** Action-specific label for a hold-to-confirm button. */
  holdLabel?: string;
  cancelLabel?: string;
  toggle?: { label: string; initial: boolean; onChange: (value: boolean) => void };
  remove?: { label: string; run: () => void }[];
  targets?: string[];
  targetsLabel?: string;
  targetContext?: string;
  retained?: string[];
  sections?: { heading: string; text: string; caution?: boolean }[];
  actions?: { label: string; run: () => void }[];
  danger?: boolean;
  /** Hold duration for danger confirm (ms). 0 = single click. */
  holdMs?: number;
  /** Optional opt-in checkbox (e.g. backup before cleanup). */
  checkbox?: ConfirmCheckbox;
};

export type ConfirmResult = { ok: boolean; checked: boolean };

type Listener = () => void;
type ConfirmRequest = ConfirmOptions & { id: number };

let nextId = 0;
let current: ConfirmRequest | null = null;
let currentChecked = false;
let resolver: ((r: ConfirmResult) => void) | null = null;
const listeners = new Set<Listener>();

function emit() {
  for (const l of listeners) l();
}

function publish(opts: ConfirmOptions): Promise<ConfirmResult> {
  const owner = opts.signal;
  if (owner && (owner.aborted || current)) return Promise.resolve({ ok: false, checked: false });
  if (resolver) {
    const prev = resolver;
    resolver = null;
    prev({ ok: false, checked: false });
  }
  currentChecked = opts.checkbox?.defaultChecked ?? false;
  return new Promise((resolve) => {
    const id = ++nextId;
    current = { ...opts, id };
    const cancel = () => settleConfirm(false, id);
    owner?.addEventListener("abort", cancel, { once: true });
    resolver = result => {
      owner?.removeEventListener("abort", cancel);
      resolve(result);
    };
    emit();
  });
}

/** Resolve confirm true/false only (checkbox ignored). */
export function requestConfirm(opts: ConfirmOptions): Promise<boolean> {
  return requestConfirmEx(opts).then((r) => r.ok);
}

/** Resolve confirm + checkbox state (default unchecked unless defaultChecked). */
export function requestConfirmEx(opts: ConfirmOptions): Promise<ConfirmResult> {
  return publish(opts);
}

export function setConfirmChecked(v: boolean, requestId?: number) {
  if (requestId !== undefined && current?.id !== requestId) return;
  currentChecked = v;
}

export function getConfirmChecked(): boolean {
  return currentChecked;
}

export function settleConfirm(ok: boolean, requestId?: number) {
  if (requestId !== undefined && current?.id !== requestId) return;
  if (ok && (current?.progress || (current?.checkbox?.required && !currentChecked))) return;
  const checked = ok ? currentChecked : false;
  const r = resolver;
  current = null;
  resolver = null;
  emit();
  r?.({ ok, checked });
}

/** An async preflight loses its turn even if an intervening dialog has closed. */
export function captureConfirmIdle(): () => boolean {
  const revision = nextId;
  const idle = current === null;
  return () => idle && current === null && revision === nextId;
}

export function getConfirm(): ConfirmRequest | null {
  return current;
}

export function subscribeConfirm(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
