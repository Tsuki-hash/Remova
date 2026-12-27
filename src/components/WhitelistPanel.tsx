import { PathCheckError } from "./StatusBanners";
import { orderedIgnoreRequest } from "../lib/ignoreApps";
import { ToolPageHeader } from "./ToolPage";
import { ToolEmpty } from "./MoreToolCard";
import { BackButton } from "./ui/BackButton";
import { useEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { cssStyles as css } from "../styles";
import { api, type IgnoreLists } from "../lib/api";
import { diagnostic, useDiagnostic } from "../hooks/useDiagnostic";
import { formatError } from "../lib/format";
import { toast } from "../lib/toast";

/** App whitelist: list ignored publishers/names and remove them (undo). */
export function WhitelistPanel({
  onClose,
  onError,
  onIgnorePublisher,
  onListsChange,
}: {
  onClose: () => void;
  onError: (msg: string) => void;
  onIgnorePublisher?: () => Promise<IgnoreLists | undefined>;
  onListsChange?: (lists: IgnoreLists) => void;
}) {
  const L = t();
  const [lists, setLists] = useState<IgnoreLists | null>(null);
  const [loadError, setLoadError] = useDiagnostic();
  const [filter, setFilter] = useState("");
  const [kind, setKind] = useState<"all" | "publisher" | "name" | "path">("all");
  const [retry, setRetry] = useState(0);
  const [pending, setPending] = useState(false);
  const pendingRef = useRef(false);

  const mutate = async (write: () => Promise<IgnoreLists | undefined>) => {
    if (pendingRef.current || lists === null) return;
    pendingRef.current = true;
    setPending(true);
    try {
      const next = await write();
      if (next) {
        setLists(next);
        onListsChange?.(next);
      }
    } catch (e) {
      onError(formatError(e));
    } finally {
      pendingRef.current = false;
      setPending(false);
    }
  };

  useEffect(() => {
    let alive = true;
    setLoadError(null);
    void orderedIgnoreRequest(async () => alive ? api.loadIgnore() : undefined)
      .then(next => {
        if (!alive || !next) return;
        setLists(next);
        onListsChange?.(next);
      })
      .catch((e) => {
        if (!alive) return;
        setLoadError(diagnostic(e));
      });
    return () => { alive = false; };
  }, [onListsChange, retry, setLoadError]);

  const rows: { kind: "publisher" | "name" | "path"; value: string }[] = [
    ...(lists?.publishers ?? []).map((value) => ({ kind: "publisher" as const, value })),
    ...(lists?.names ?? []).map((value) => ({ kind: "name" as const, value })),
    ...(lists?.paths ?? []).map((value) => ({ kind: "path" as const, value })),
  ];

  const query = filter.trim().toLowerCase();
  const visible = rows.filter(row => (kind === "all" || row.kind === kind) && row.value.toLowerCase().includes(query));
  return (
    <div
      style={{
        ...css.card,
        padding: "16px 18px",
        marginBottom: 18,
        fontSize: 13,
      }}
    >
      <ToolPageHeader tool="ignore" title={L.appWhitelist}
        headline={L.introIgnore}
        hint={L.introIgnoreHint} art="report"
        back={<BackButton onClick={onClose} />}>
        {onIgnorePublisher && (
          <button
            style={{ ...css.btnSm, height: 28 }}
            disabled={pending || lists === null}
            onClick={() => void mutate(onIgnorePublisher)}
          >
            {L.ignorePub}
          </button>
        )}
      </ToolPageHeader>
      {lists && (rows.length > 0 || query || kind !== "all") && <>
        <div className="tool-switches" role="group" aria-label={L.introFilterRules}>
          {([["all", L.introCliAll], ["name", L.ignoreApp], ["publisher", L.ignorePub], ["path", L.ignorePath]] as const)
            .map(([key, label]) => <button type="button" key={key} aria-pressed={kind === key}
              onClick={() => setKind(key)}>{label}<small>{rows.filter(row => key === "all" || row.kind === key).length}</small></button>)}
          <input type="search" value={filter} onChange={event => setFilter(event.target.value)}
            aria-label={L.introFilterRules} placeholder={L.introFilterRules}
            style={{ ...css.input, width: "min(100%,260px)", marginInlineStart: "auto" }} />
        </div>
        <p className="remova-tool-note">{L.whitelistRestoreHint}</p>
      </>}
      <PathCheckError retry={loadError ? () => setRetry(value => value + 1) : undefined}
        pending={lists === null && !loadError} message={loadError ?? undefined} label={L.manageReload} />
      {lists === null ? null : rows.length === 0 ? (
        <ToolEmpty>{L.whitelistEmpty}</ToolEmpty>
      ) : (
        <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
          {!visible.length && <ToolEmpty>{L.emptySearch}</ToolEmpty>}
          {visible.map((r) => (
            <div
              key={`${r.kind}:${r.value}`}
              style={{
                display: "flex",
                alignItems: "center",
                gap: 10,
                padding: "8px 10px",
                border: "1px solid var(--border)",
                borderRadius: 8,
              }}
            >
              <span style={{ ...css.muted, fontSize: 11, minWidth: 56 }}>
                {{ publisher: L.ignorePub, name: L.ignoreApp, path: L.ignorePath }[r.kind]}
              </span>
              <span style={{ ...css.exactText, flex: 1, minWidth: 0, userSelect: "text", unicodeBidi: "isolate" }} title={r.value}>
                {r.value}
              </span>
              <button
                style={{ ...css.btnSm, height: 26 }}
                disabled={pending}
                onClick={() => void mutate(async () => {
                  const remove = {
                    publisher: api.unignorePublisher,
                    name: api.unignoreAppName,
                    path: api.unignorePath,
                  }[r.kind];
                  const next = await orderedIgnoreRequest(() => remove(r.value));
                  toast.success(L.ignoreSuggestDone);
                  return next;
                })}
              >
                {L.whitelistRemove}
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
