import { describe, expect, it } from "vitest";
import { buildAuditJson, buildAuditMarkdown, redactUserProfiles } from "../lib/exportAuditReport";
import type { FullCleanupReport } from "../types";

const report = (over: Partial<FullCleanupReport> = {}): FullCleanupReport => ({
  app_name: "Demo",
  dry_run: false,
  backup_dir: "C:\\Users\\Aaron\\AppData\\Roaming\\Remova\\Backup\\s1",
  uninstall_ok: true,
  uninstall_message: "",
  deleted: 1,
  failed: 0,
  skipped: 0,
  delayed: 0,
  aborted: false,
  restore_point_ok: true,
  restore_point_msg: "",
  errors: [],
  item_details: [
    { path: "C:\\Users\\Aaron\\AppData\\Local\\Demo\\cache", kind: "dir", status: "deleted", message: "" },
    { path: "C:\\Program Files\\Demo\\leftover.dll", kind: "file", status: "deleted", message: "" },
  ],
  ...over,
});

describe("redactUserProfiles", () => {
  it("reduces user-profile prefixes to a placeholder in both slash styles", () => {
    expect(redactUserProfiles("C:\\Users\\Aaron\\AppData\\Local\\x"))
      .toBe("C:\\Users\\<user>\\AppData\\Local\\x");
    expect(redactUserProfiles("C:/Users/Aaron/AppData/x"))
      .toBe("C:/Users/<user>/AppData/x");
  });

  it("keeps non-profile paths and the Users root itself untouched", () => {
    expect(redactUserProfiles("C:\\Program Files\\Demo")).toBe("C:\\Program Files\\Demo");
    expect(redactUserProfiles("C:\\Users")).toBe("C:\\Users");
  });

  it("handles the verbatim prefix without losing the path tail", () => {
    const out = redactUserProfiles("\\\\?\\C:\\Users\\Aaron\\AppData\\Local\\x");
    expect(out).toContain("<user>");
    expect(out).toContain("\\AppData\\Local\\x");
  });
});

describe("buildAuditJson", () => {
  it.each([
    ["D:\\Workspaces\\Profiles\\fixture-name", "d:/workspaces/profiles/Fixture-Name"],
    ["D:\\External Data\\profile[1]", "\\\\?\\D:\\External Data\\PROFILE[1]"],
    ["\\\\server\\Residents\\fixture-name", "\\\\?\\UNC\\SERVER\\Residents\\Fixture-Name"],
  ])("masks the exact Windows profile root %s in both formats", (profileRoot, alias) => {
    const path = alias + "\\.tool\\data.bin";
    const unrelated = alias + "-backup\\other.bin";
    const input = report({
      backup_dir: path,
      errors: ["Could not access \"" + profileRoot + "\""],
      item_details: [{ path, kind: "file", status: "failed", message: "path: " + path },
        { path: unrelated, kind: "file", status: "skipped", message: "" }],
    });
    const json = buildAuditJson(input, 0, null, { profileRoot }).report;
    expect(json).toMatchObject({ backup_dir: "<user>\\.tool\\data.bin", errors: ["unknown"], error_count: 1 });
    expect(JSON.stringify(json)).toContain(JSON.stringify(unrelated).slice(1, -1));
    const markdown = buildAuditMarkdown(input, 0, null, { profileRoot });
    expect(markdown).toContain("&lt;user&gt;\\\\.tool\\\\data.bin");
    expect(markdown).not.toContain(alias.replaceAll("\\", "\\\\") + "\\\\.tool");
    expect(buildAuditJson(input, 0, null, { profileRoot, includeUserPaths: true }).report).toHaveProperty("backup_dir", path);
    expect(buildAuditMarkdown(input, 0, null, { profileRoot, summaryOnly: true })).not.toContain("data.bin");
  });

  it("omits the active uninstall receipt from both detailed export modes", () => {
    for (const includeUserPaths of [false, true]) {
      expect(buildAuditJson(report({ uninstall_review: 42 }), 0, null, { includeUserPaths }).report)
        .not.toHaveProperty("uninstall_review");
    }
  });

  it("redacts every string in the report and records review evidence", () => {
    const out = buildAuditJson(report(), 2, true) as Record<string, unknown>;
    const text = JSON.stringify(out);
    expect(text).not.toContain("Aaron");
    expect(out.review_rounds).toBe(2);
    expect(out.review_converged).toBe(true);
    expect(out.kind).toBe("remova-audit-report");
  });

  it("keeps paths and raw errors out of summaries even with full paths enabled", () => {
    const path = String.raw`D:\Relocated\private\data.bin`;
    const input = report({
      app_name: path, app_key: path, backup_dir: path, backup_verified: false,
      uninstall_message: path, restore_point_msg: path, errors: [`${path}: delete failed`],
    });
    const options = { summaryOnly: true, includeUserPaths: true };
    const summary = buildAuditJson(input, 0, null, options);
    expect(summary.report).toMatchObject({ backup_present: true, backup_verified: false, error_count: 1 });
    expect(JSON.stringify(summary)).not.toContain("Relocated");
    expect(buildAuditMarkdown(input, 0, null, options)).not.toContain("Relocated");
    expect(buildAuditMarkdown(input, 0, null)).toContain(`Backup: unverified · ${path.replaceAll("\\", "\\\\")}`);
    expect(buildAuditMarkdown(report({ backup_verified: true }), 0, null)).toContain("Backup: verified");
    expect(buildAuditJson(input, 0, null, { includeUserPaths: true }).report).toMatchObject({
      backup_dir: path, uninstall_status: "ok", errors: ["unknown"], uninstall_message: "unknown", restore_point_msg: "unknown",
    });
  });
});

it.each([
  { history_save_failed: true },
  { errors: ["cleanup history could not be saved: private path"] },
])("preserves cleanup history warnings in audit summaries (%j)", (over) => {
  const input = report(over);
  expect(buildAuditJson(input, 0, null, { summaryOnly: true }).report)
    .toHaveProperty("history_save_failed", true);
  for (const summaryOnly of [false, true]) {
    expect(buildAuditMarkdown(input, 0, null, { summaryOnly }))
      .toContain("- Cleanup history could not be saved.");
  }
  expect(buildAuditMarkdown(input, 0, null, { summaryOnly: true })).not.toContain("private path");
});

it.each([
  [{ uninstall_ok: true, uninstall_message: "cleanup cancelled", aborted: true }, "ok", "ok"],
  [{ uninstall_ok: false, uninstall_message: "skipped" }, "skipped", "skipped"],
  [{ uninstall_ok: false, uninstall_message: "no uninstall string" }, "skipped", "skipped"],
  [{ uninstall_ok: false, uninstall_message: "no items", aborted: true }, "skipped", "skipped"],
  [{ uninstall_ok: false, uninstall_message: "backup failed", aborted: true }, "not_run", "not run"],
  [{ uninstall_ok: false, uninstall_message: "system reboot pending; uninstall skipped", aborted: true }, "not_run", "not run"],
  [{ uninstall_ok: false, dry_run: true }, "not_run", "not run (dry run)"],
  [{ uninstall_ok: false, uninstall_message: "uninstaller exited with Some(1603)", aborted: true,
    errors: ["official uninstaller failed; leftover cleanup skipped"] }, "failed", "failed"],
] as const)("preserves the official uninstaller outcome for %j", (over, status, label) => {
  const input = report({ ...over, ...("errors" in over ? { errors: [...over.errors] } : {}) } as Partial<FullCleanupReport>);
  for (const summaryOnly of [false, true]) {
    expect(buildAuditJson(input, 0, null, { summaryOnly }).report).toHaveProperty("uninstall_status", status);
    expect(buildAuditMarkdown(input, 0, null, { summaryOnly })).toContain(`- Uninstall: ${label}\n`);
  }
});

it("keeps pipes, newlines and markup in a single Markdown table row", () => {
  const input = report({
    app_name: "Example\r\n| injected",
    item_details: [{ kind: "registry", status: "deleted", path: String.raw`HKCU\Software\Vendor|Entry`,
      message: "First\r\n<script>alert(1)</script> & next\rline" }],
  });
  const output = buildAuditMarkdown(input, 0, null);
  expect(output).toContain("# Remova audit — Example ↵ &#124; injected");
  const row = output.split("\n").find(line => line.startsWith("| registry"));
  expect(row?.split("|")).toHaveLength(6);
  expect(row).toContain(String.raw`HKCU\\Software\\Vendor&#124;Entry`);
  expect(row).toContain("| unknown |");
  expect(output).not.toContain("alert(1)");
});

it("redacts profile names beyond the canonical Users spelling", async () => {
  const { redactUserProfiles } = await import("../lib/exportAuditReport");
  const raw = String.raw;
  // Case-insensitive segment.
  expect(redactUserProfiles(raw`C:\users\Aaron\AppData`)).toBe(raw`C:\users\<user>\AppData`);
  // UNC share keeps the server, loses the profile.
  expect(redactUserProfiles(raw`\\host\Users\Aaron\data`)).toBe(raw`\\host\Users\<user>\data`);
  // Relocated profile root.
  expect(redactUserProfiles(raw`D:\Profiles\Aaron\x`)).toBe(raw`D:\Profiles\<user>\x`);
  // A path that merely contains "users" as a substring stays untouched.
  expect(redactUserProfiles(raw`C:\tools\userspace\bin`)).toBe(raw`C:\tools\userspace\bin`);
});

it.each([true, false])("limits both detail formats independently of path consent (%s)", includeUserPaths => {
  const input = {
    ...report({
      report_id: "ReceiptMarker", app_key: "AccountMarker",
      uninstall_message: "CommandMarker", restore_point_msg: "RawRestoreMarker",
      errors: ["access is denied RawErrorMarker"], deleted: 0, failed: 1, skipped: 1,
      item_details: [
        { path: "D:\\Elsewhere\\PrivateMarker", kind: "dir", status: "skipped", message: "protected personal data" },
        { path: "C:\\Tools\\Cache", kind: "dir", status: "failed", message: "os error 32 RawDetailMarker" },
      ],
    }),
    legacy_folder: "PreviousMarker", title: "WindowMarker", hidden_owner: "HiddenMarker",
  };
  const options = { includeUserPaths, capturedAt: "2026-06-01T00:00:00Z" };
  const json = buildAuditJson(input, 0, null, options);
  expect(json.report).toMatchObject({ errors: ["access_denied"], failed: 1, skipped: 1 });
  for (const text of [JSON.stringify(json),buildAuditMarkdown(input, 0, null, options)]) {
    expect(text).not.toContain("Marker");
    expect(text.replaceAll("\\_", "_")).toContain("personal_data");
    expect(text).toContain("busy");
    expect(text).toContain("Cache");
    expect(text).toContain(options.capturedAt);
  }
});

it.each([true,false])("never exposes unverified locations in either format (paths %s)",includeUserPaths=>{
  const messages=["cleanup object no longer matches the scan; scan again","backup source could not be verified: Secret",
    "orphan ownership could not be verified; scan again"];
  const input=report({skipped:3,item_details:messages.map((message,i)=>({
    kind:"dir",path:"C:\\Users\\HiddenUser\\SecretMarker"+i,status:"skipped",message,
  }))});
  const json=buildAuditJson(input,0,null,{includeUserPaths});
  expect(json.report.skipped).toBe(3);
  for (const text of [JSON.stringify(json),buildAuditMarkdown(input,0,null,{includeUserPaths})]) {
    expect(text).not.toMatch(/HiddenUser|Secret/);
    expect(text.match(/unverified/g)?.length).toBeGreaterThanOrEqual(3);
  }
});

it.each(["observing","reboot_required","reboot_initiated","failed","ok","not_run","skipped"] as const)(
  "preserves structured vendor status %s and withholds unverified locations", status => {
    const r=report({uninstall_status: status,uninstall_ok:false,uninstall_message:"diagnostic",
      item_details:[
        {path:"private-key",kind:"registry",status:"skipped",message:"registry source could not be verified against backup"},
        {path:"private-path",kind:"path",scope:"Machine",status:"skipped",message:"PATH scope could not be verified against backup"},
      ]});
    const options={includeUserPaths:true,summaryOnly:false};
    const json=buildAuditJson(r,0,null,options);
    expect(json.report.uninstall_status).toBe(status);
    for (const text of [JSON.stringify(json),buildAuditMarkdown(r,0,null,options)]) {
      expect(text).not.toMatch(/private-key|private-path|diagnostic/);
      expect(text).toContain("Machine");
    }
  });

it("distinguishes unknown measurements from zero and lower bounds",()=>{
  const r=report({reclaimed_kb:0,kept_kb:512,delayed_kb:0,
    size_incomplete:{reclaimed:true,kept:true,delayed:false}});
  const md=buildAuditMarkdown(r,0,null);
  expect(md).toContain("Deleted unknown · Protected ≥ 512 KB · Deferred 0 KB");
  expect(buildAuditJson(r,0,null).report.size_incomplete).toEqual(r.size_incomplete);
});
