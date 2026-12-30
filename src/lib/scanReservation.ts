import { api } from "./api";

/** One owner per native scan ID. An outstanding stop can also retire an
 * unclaimed reservation, even when the worker rejects before taking it. */
export function scanReservation(id: number) {
  let pending: Promise<boolean> | undefined;
  let accepted = false;
  const send = () => api.cancelAssociationScan(id);
  const cancel = () => {
    if (accepted) return Promise.resolve(true);
    if (!pending) {
      pending = send().then(ok => {
        accepted = ok;
        return ok;
      }).finally(() => { pending = undefined; });
    }
    return pending;
  };
  const requestStop = () => {
    if (!pending && !accepted) void cancel().catch(() => {});
  };
  const release = () => {
    const retire = () => { void send().catch(() => {}); };
    // A lost reply must not hold up the caller. Serialize any necessary
    // retry behind the original request and keep it bound to this ID.
    if (pending) void pending.then(ok => { if (!ok) retire(); }, retire);
    else retire();
  };
  return { cancel, requestStop, release };
}
