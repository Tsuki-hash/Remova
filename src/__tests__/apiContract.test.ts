import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { api } from "../lib/api";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

/**
 * IPC contract smoke: every public api method must be present and map to the
 * snake/camel command names the Rust side registers. The command list is parsed
 * straight out of `src-tauri/src/lib.rs` so Rust-side drift — a
 * renamed or newly registered command — fails here instead of silently
 * desyncing from ARCHITECTURE §3.
 */
const COMMAND_KEYS = [
  "listApps",
  "beginWindowInspection", "closeWindowInspection", "listWindows", "pickWindow", "windowIcon", "inspectWindow", "windowReferences", "windowStartupEntries", "setWindowStartupEnabled",
  "compareInstallations", "compareInventory", "updateBaseline", "matchPrevious", "closeLeftoverLocator", "closeInventory",
  "analyze",
  "beginAssociationScan",
  "cancelAssociationScan",
  "beginCleanupOperation",
  "cancelCleanup",
  "rebootGateStatus",
  "pendingUninstallReviews",
  "checkPendingUninstallReview",
  "matchPendingInstall",
  "dismissMigrationReminder",
  "dismissPendingUninstallReview",
  "resetCorruptUninstallReviews",
  "clearCorruptRebootGate",
  "setTrayLanguage",
  "associationScanProgress",
  "dryRun",
  "fullCleanup",
  "prepareBatch",
  "inspectCleanupRequest",
  "previewConfigExport",
  "exportConfig",
  "closeConfigExport",
  "cancelCopy",
  "listBackupMembers",
  "searchBackupMembers",
  "retrieveBackupFile",
  "closeBackupMembers",
  "measureSpace",
  "scanAppCaches",
  "prepareAppCache",
  "closeAppCache",
  "cleanAppCache",
  "stopAppCache",
  "scanInstallHealth",
  "downloadVerifiedUpdate",
  "installVerifiedUpdate",
  "reviewBeforeUninstall",
  "officialUninstall",
  "activeReportHistoryId",
  "verifyCleanupReport",
  "reviewRegistrySources",
  "orphanScan",
  "brokenInstalls",
  "cleanupBrokenInstall",
  "firewallOrphans",
  "deleteFirewallRules",
  "junctionLedger",
  "analyzeComponentStore",
  "auditProfileRoot",
  "spaceTriage",
  "regenerableLayouts",
  "deleteRegenerableLayouts",
  "cliGlobals",
  "estimateCliGlobalSize",
  "removeNpmGlobals",
  "manageYarnClassic",
  "migratePlan",
  "beginMigrateCopy",
  "migrateCopy",
  "migrateCutover",
  "migrateFinish",
  "migrateRecover",
  "migrateRollback",
  "migrateStatus",
  "pendingMigrations",
  "cancelMigrateCopy",
  "installVectors",
  "msiConsistency",
  "cliResidue",
  "shellAssocOrphans",
  "auditToolchains",
  "findProjectConsumers",
  "portableCandidates",
  "diagnoseLockedPath",
  "endLockingProcess",
  "deepRegistryCheck",
  "scanInstallerCaches",
  "scanToolCaches",
  "listTopDirSizes",
  "listDirChildren",
  "inspectFolderReferences",
  "pickReferenceFolder",
  "listLocalDrives",
  "diskRadarVolumeId",
  "isElevated",
  "elevateRestart",
  "openPath",
  "checkGithubLatest",
  "onlineUpdateSupported",
  "getAiConfig",
  "saveAiConfig",
  "aiRiskBrief",
  "aiExplain",
  "aiSummarizeReport",
  "aiParseIntent",
  "history",
  "exportHistoryCsv",
  "deleteHistory",
  "clearHistory",
  "backupSessions",
  "previewRestore",
  "deleteBackupSession",
  "restoreSessionByName",
  "cancelRestore",
  "cancelRestorePreview",
  "suggestIgnoreRules",
  "applyIgnoreSuggestions",
  "ignorePublisher",
  "ignoreAppName",
  "unignorePublisher",
  "unignoreAppName",
  "unignorePath",
  "loadIgnore",
  "ignoredPathFlags",
  "diskUsage",
  "beginSizeEstimate",
  "cancelSizeEstimate",
  "estimateDirSizeKb",
  "takePendingAnalyze",
  "beginInstallMonitor",
  "endInstallMonitor",
  "installTrialRecords",
  "installMonitorStatus",
  "discardInstallMonitorRecovery",
  "setStartupEnabled",
  "setServiceStartDisabled",
  "setServiceRunning",
  "setTaskEnabled",
  "listStartupItems",
  "listServices",
  "listScheduledTasks",
  "appIconData",
] as const;

/**
 * Parse the `generate_handler![...]` command list out of lib.rs (snake_case).
 */
function rustRegisteredCommands(): string[] {
 // Repo-relative via import.meta.url — no node globals needed in the test tsconfig.
  const lib = readFileSync(
    new URL("../../src-tauri/src/lib.rs", import.meta.url),
    "utf8",
  );
  const start = lib.indexOf("generate_handler![");
  expect(start, "generate_handler! not found in lib.rs").toBeGreaterThan(-1);
  const end = lib.indexOf("]", start);
  const body = lib.slice(start + "generate_handler![".length, end);
  return [
    ...new Set(
      body
        .split(",")
        .map((s) => s.trim().split("::").pop()?.trim() ?? "")
        .filter(Boolean),
    ),
  ].sort();
}

/**
 * Every `invoke("command_name")` string in the frontend data layer.
 */
function feInvokedCommands(): string[] {
  const api = readFileSync(new URL("../lib/api.ts", import.meta.url), "utf8");
  return [
    ...new Set(
      [...api.matchAll(/invoke(?:<[^>]*>)?\(\s*"([a-z0-9_]+)"/g)].map((m) => m[1] ?? "").filter(Boolean),
    ),
  ].sort();
}

describe("api IPC contract", () => {
  it("exposes every command wrapper", () => {
    for (const key of COMMAND_KEYS) {
      expect(api, `api.${key} missing`).toHaveProperty(key);
      expect(typeof (api as Record<string, unknown>)[key], `api.${key} not fn`).toBe(
        "function",
      );
    }
  });

  it("has no unexpected extra methods (keep in sync with Rust commands)", () => {
    const actual = Object.keys(api).sort();
    const expected = [...COMMAND_KEYS].sort();
    expect(actual).toEqual(expected);
  });

  it("invoke() targets match the commands Rust actually registers (lib.rs)", () => {
 // real cross-check — a command registered on the Rust side with no
 // caller, or an invoke() targeting an unregistered command, fails here.
 // backendOnly is parsed from check-commands.ps1 (single source).
    const backendOnly = parseBackendOnlyFromPs1();
    const registered = rustRegisteredCommands().filter((c) => !backendOnly.includes(c));
    expect(feInvokedCommands()).toEqual(registered);
  });

  it("reserves an observable request for a single vendor launch",async()=>{
    const app={} as Parameters<typeof api.officialUninstall>[0];
    const call=vi.mocked(invoke);
    call.mockResolvedValueOnce(88).mockResolvedValueOnce({had_command:true,ok:false,message:"vendor:wait"});
    try {
      expect(await api.officialUninstall(app,"permit")).toMatchObject({operation_id:88,message:"vendor:wait"});
      expect(call.mock.calls.slice(-2)).toEqual([
        ["begin_cleanup_operation",undefined],
        ["run_official_uninstall",{app,vendorReview:"permit",operationId:88}],
      ]);
    } finally {call.mockReset();}
  });
  it("uses the read-only cache scan for both the overview and an exact target", async () => {
    const path = "D:\\Windows\\Temp";
    vi.mocked(invoke).mockResolvedValueOnce({ items: [], omitted: 0 }).mockResolvedValueOnce({ items: [], omitted: 0 });
    await api.regenerableLayouts();
    await api.regenerableLayouts(path);
    await api.regenerableLayouts(path, true);
    expect(vi.mocked(invoke).mock.calls.slice(-3)).toEqual([
      ["scan_regenerable_layouts", { path: undefined }],
      ["scan_regenerable_layouts", { path }],
      ["scan_regenerable_layouts", { path, probe: true }],
    ]);
  });

  // The history panel tests replace this whole module, so only a test of the
  // real wrappers catches a renamed or dropped ID array here.
  it("sends history deletion as the complete ID array and a clear without IDs", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(2).mockResolvedValueOnce(undefined);
    const ids = ["R1", "R2", "R3"];
    await expect(api.deleteHistory(ids)).resolves.toBe(2);
    await api.clearHistory();
    expect(vi.mocked(invoke).mock.calls.slice(-2)).toEqual([
      ["delete_cleanup_history", { ids }],
      ["clear_cleanup_history", undefined],
    ]);
  });

  it("sends the same operation ID on restore and cancel and binds deletion to its confirmed status", async () => {
    vi.mocked(invoke).mockResolvedValueOnce([]).mockResolvedValueOnce(true).mockResolvedValueOnce(undefined);
    const operationId = "restore-example";
    await api.restoreSessionByName("session", operationId, "preview");
    await expect(api.cancelRestore(operationId)).resolves.toBe(true);
    await api.deleteBackupSession("unfinished", "unsealed", "shell");
    expect(vi.mocked(invoke).mock.calls.slice(-3)).toEqual([
      ["restore_session_by_name", { name: "session", operationId, reviewVersion: "preview" }],
      ["cancel_restore", { operationId }],
      ["delete_backup_session", { name: "unfinished", expectedStatus: "unsealed", reviewVersion: "shell" }],
    ]);
  });

  it("binds migration paths to the ID sent on copy and cancel", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(31).mockResolvedValueOnce({}).mockResolvedValueOnce(undefined);
    const operationId = await api.beginMigrateCopy("C:\\source", "D:\\target");
    await api.migrateCopy(operationId);
    await api.cancelMigrateCopy(operationId);
    expect(vi.mocked(invoke).mock.calls.slice(-3)).toEqual([
      ["begin_migrate_copy", { source: "C:\\source", target: "D:\\target" }],
      ["migrate_copy", { operationId: 31 }],
      ["cancel_migrate_copy", { operationId: 31 }],
    ]);
  });

  it("requires an explicit recovery flag to restore an interrupted migration", async () => {
    vi.mocked(invoke).mockResolvedValue({ ok: true, message: null });
    const source = "C:\\source";
    const target = "D:\\target";
    await api.migrateRecover(source, target);
    await api.migrateRollback(source, target);
    expect(vi.mocked(invoke).mock.calls.slice(-2)).toEqual([
      ["migrate_rollback", { source, target, recoverInterrupted: true }],
      ["migrate_rollback", { source, target }],
    ]);
  });

  it("sends both migration paths and the observed receipt revision to dismiss a reminder", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(undefined);
    const source = "C:\\source";
    const target = "D:\\target";
    await api.dismissMigrationReminder(source, target, "observed-receipt");
    expect(invoke).toHaveBeenLastCalledWith("dismiss_migration_reminder", { source, target, revision: "observed-receipt" });
  });

  it("preserves write direction, session, request and selected rows at the IPC boundary", async () => {
    const app = {} as Parameters<typeof api.officialUninstall>[0];
    for (const flag of [false, true]) {
      await api.setWindowStartupEnabled("session", "candidate", "entry", flag);
      await api.updateBaseline("current", flag);
      expect(vi.mocked(invoke).mock.calls.slice(-2)).toEqual([
        ["set_window_startup_enabled", {sessionId:"session",candidateId:"candidate",entryId:"entry",enabled:flag}],
        ["update_install_baseline", {comparisonId:"current",clear:flag}],
      ]);
    }
    await api.activeReportHistoryId("current");
    expect(vi.mocked(invoke)).toHaveBeenLastCalledWith("active_report_history_id",{reportId:"current"});
    await api.verifyCleanupReport("report", [3, 7], 13);
    await api.officialUninstall(app, "review", 78);
    await api.inspectCleanupRequest(78, app);
    expect(vi.mocked(invoke).mock.calls.slice(-3)).toEqual([
      ["verify_cleanup_report", {reportId:"report",rows:[3,7],scanId:13}],
      ["run_official_uninstall", {app,vendorReview:"review",operationId:78}],
      ["inspect_cleanup_request", {operationId:78,app}],
    ]);
  });

  it("passes a cleanup reservation to the write and cancel IPC only", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(31).mockResolvedValueOnce({}).mockResolvedValueOnce(true)
      .mockResolvedValueOnce({});
    const app = {} as Parameters<typeof api.fullCleanup>[0];
    const options = { dry_run: false, skip_official_uninstall: true, backup_enabled: false };
    const operation = await api.beginCleanupOperation();
    await api.fullCleanup(app, [], options, operation);
    await api.cancelCleanup(operation);
    await api.dryRun(app, []);
    expect(vi.mocked(invoke).mock.calls.slice(-4)).toEqual([
      ["begin_cleanup_operation", undefined],
      ["run_full_cleanup", { app, items: [], options, operationId: 31 }],
      ["cancel_cleanup", { operationId: 31 }],
      ["run_cleanup_dry_run", { app, items: [], cleanupSource: undefined }],
    ]);
  });
});

/** extract `$backendOnly` names from scripts/check-commands.ps1. */
function parseBackendOnlyFromPs1(): string[] {
  const ps1 = readFileSync("scripts/check-commands.ps1", "utf8");
  const m = ps1.match(/foreach \(\$n in @\(([^)]+)\)\)/);
  const list = m?.[1];
  if (!list) throw new Error("check-commands.ps1: $backendOnly list not found");
  return list
    .split(",")
    .map((s) => s.trim().replace(/^'|'$/g, ""))
    .filter(Boolean);
}

/**
 * `ai_risk_brief` / `ai_summarize_report` used to take
 * `Record<string, unknown>` — the only IPC payload in the project that bypassed
 * the type system, so a Rust-side field rename surfaced only at runtime as a
 * silently missing JSON key. These two checks parse both sides and fail on drift.
 */

/** snake_case → camelCase, matching `#[serde(rename_all = "camelCase")]`. */
function camel(snake: string): string {
  return snake.replace(/_([a-z0-9])/g, (_, c: string) => c.toUpperCase());
}

/** Field names of a struct in `src-tauri/src/ai/mod.rs`, as serde serializes them. */
function rustAiStructFields(structName: string): string[] {
  const src = readFileSync(new URL("../../src-tauri/src/ai/mod.rs", import.meta.url), "utf8");
  const start = src.indexOf(`pub struct ${structName} {`);
  expect(start, `ai.rs: struct ${structName} not found`).toBeGreaterThan(-1);
  const end = src.indexOf("\n}", start);
  const body = src.slice(start, end);
  const fields = [...body.matchAll(/\bpub ([a-z0-9_]+)\s*:/g)].map((m) => camel(m[1]!));
  expect(fields.length, `ai.rs: ${structName} has no fields`).toBeGreaterThan(0);
  return fields.sort();
}

/** Field names of an exported type in `src/types.ts`. */
function tsTypeFields(typeName: string): string[] {
  const src = readFileSync(new URL("../types.ts", import.meta.url), "utf8");
  const start = src.indexOf(`export type ${typeName} = {`);
  expect(start, `types.ts: type ${typeName} not found`).toBeGreaterThan(-1);
  const end = src.indexOf("\n};", start);
  const body = src.slice(start, end);
  const fields = [...body.matchAll(/^\s{2}([A-Za-z_][A-Za-z0-9_]*)\??:/gm)].map((m) => m[1]!);
  expect(fields.length, `types.ts: ${typeName} has no fields`).toBeGreaterThan(0);
  return fields.sort();
}

describe("AI request payload contract", () => {
  it.each([
    ["RiskBriefRequest", "RiskBriefInput"],
    ["ReportBriefRequest", "ReportBriefInput"],
  ] as const)("%s field names match ai.rs::%s", (tsName, rustName) => {
    expect(tsTypeFields(tsName)).toEqual(rustAiStructFields(rustName));
  });

  it("no longer accepts an untyped IPC body for the AI commands", () => {
    const src = readFileSync(new URL("../lib/api.ts", import.meta.url), "utf8");
    const brief = src.slice(src.indexOf("aiRiskBrief:"), src.indexOf("aiExplain:"));
    const summarize = src.slice(src.indexOf("aiSummarizeReport:"), src.indexOf("aiParseIntent:"));
    for (const body of [brief, summarize]) {
      expect(body).not.toContain("Record<string, unknown>");
      expect(body).toMatch(/request: (RiskBriefRequest|ReportBriefRequest)/);
    }
  });

  it("keeps the full-cleanup report fields the UI consumes", () => {
    const types = readFileSync("src/types.ts", "utf8");
    const rust = readFileSync("src-tauri/src/executor/mod.rs", "utf8");
    expect(types).toContain("reboot_pending");
    expect(rust).toContain("pub reboot_pending: bool");
    expect(types).toContain("uninstall_ok");
    expect(rust).toContain("pub uninstall_ok: bool");
  });

  // A token search cannot prove the field survives serialization: adding
  // `#[serde(skip_serializing)]` leaves `pub reboot_pending: bool` in the file
  // while the payload the UI reads loses the field. These assertions bind the
  // Rust serde attribute list to the field so that mutation fails here.
  it("serializes reboot_pending and the abort fields it is read with", () => {
    const rust = readFileSync("src-tauri/src/executor/mod.rs", "utf8");
    const reportStart = rust.indexOf("pub struct FullCleanupReport");
    const reportBody = rust.slice(reportStart, rust.indexOf("}", reportStart));
    for (const field of ["reboot_pending", "aborted", "uninstall_ok", "uninstall_message"]) {
      const fieldLine = reportBody
        .split("\n")
        .find((line) => line.includes(`pub ${field}:`));
      expect(fieldLine, `${field} must be declared in FullCleanupReport`).toBeTruthy();
    }
    // Required fields must always be present. A missing optional review
    // receipt is omitted on the wire and cannot authorize a review.
    const withoutOptionalReceipt = (body: string) => body.replace(
      /#\[serde\(default, skip_serializing_if = "Option::is_none"\)\]\s*pub (?:uninstall_review: Option<u64>|report_id: Option<String>),/g, "",
    );
    expect(withoutOptionalReceipt(reportBody)).not.toContain("skip_serializing");
    expect(reportBody).not.toContain("skip_deserializing");

    const uninstallStart = rust.indexOf("pub struct OfficialUninstallResult");
    const uninstallBody = rust.slice(uninstallStart, rust.indexOf("}", uninstallStart));
    expect(uninstallBody).toContain("pub reboot_initiated:");
    expect(uninstallBody).toContain("pub reboot_gate_persisted:");
    expect(withoutOptionalReceipt(uninstallBody)).not.toContain("skip_serializing");
  });
});

it("does not attach a polling handle when the native observer could not start",async()=>{
  const app={} as Parameters<typeof api.officialUninstall>[0];
  const call=vi.mocked(invoke);
  const reply={had_command:true,ok:false,message:"vendor:unavailable"};
  call.mockResolvedValueOnce(89).mockResolvedValueOnce(reply);
  try {
    expect(await api.officialUninstall(app,"permit")).toEqual(reply);
  } finally {call.mockReset();}
});
