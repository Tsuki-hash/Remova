import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLang, t } from "../i18n";
import { exportHtmlReport } from "../lib/exportHtmlReport";
import type { FullCleanupReport } from "../types";

const L = {
  dryRunSummary: "演练",
  batchSummary: "清理",
  batchOk: "成功",
  batchFailed: "失败",
  batchSkipped: "跳过",
  reportKind: "类型",
  reportStatus: "结果",
  reportPath: "路径",
  reportMessage: "说明",
  reportAborted: "已中止",
  reportBackup: "备份",
  reasonUserData: "用户数据，默认不删",
  reasonShared: "可能是共享组件，默认保留",
  reasonServiceBound: "已注册的系统服务正在使用该目录，默认保留",
  reasonIgnored: "已在忽略列表中，跳过",
  reasonPathProtected: "系统 PATH 条目，受保护",
  reasonSafetyGate: "未通过删除安全门，跳过",
  reasonNotAssociated: "与当前软件无可靠关联，跳过",
  reasonPathMissing: "路径已不存在",
  reasonNotInPath: "PATH 中已不存在该条目",
  reasonRebootDelete: "已安排重启后删除",
};

function report(partial: Partial<FullCleanupReport> = {}): FullCleanupReport {
  return {
    app_name: "Demo <App>",
    dry_run: false,
    backup_dir: "C:\\bak",
    uninstall_ok: true,
    uninstall_message: "ok",
    deleted: 1,
    failed: 0,
    skipped: 0,
    aborted: false,
    restore_point_ok: true,
    restore_point_msg: "",
    errors: [],
    item_details: [
      {
        path: "C:\\evil<script>",
        kind: "file",
        status: "deleted",
        message: "a & b",
      },
    ],
    ...partial,
  };
}

type Captured = { html: string; download: string; clicked: boolean };

let captured: Captured;
const origCreateObjectURL = URL.createObjectURL;
const origRevokeObjectURL = URL.revokeObjectURL;
const origBlob = globalThis.Blob;

beforeEach(() => {
  captured = { html: "", download: "", clicked: false };

  class MockBlob {
    parts: unknown[];
    constructor(parts: unknown[], _opts?: unknown) {
      this.parts = parts;
    }
    async text() {
      return this.parts.map((p) => String(p)).join("");
    }
  }
  (globalThis as { Blob: unknown }).Blob = MockBlob;

  (URL as unknown as { createObjectURL: unknown }).createObjectURL = (b: unknown) => {
    const blob = b as { parts?: unknown[]; text?: () => Promise<string> };
    if (blob && typeof blob.text === "function") {
      void blob.text().then((t) => {
        captured.html = t;
      });
    } else if (blob?.parts) {
      captured.html = blob.parts.map((p) => String(p)).join("");
    }
    return "blob:remova-test";
  };
  (URL as unknown as { revokeObjectURL: unknown }).revokeObjectURL = () => {};

  (globalThis as { document: unknown }).document = {
    documentElement: { lang:"zh-CN" },
    createElement: (_tag: string) => ({
      href: "",
      download: "",
      click() {
        captured.clicked = true;
        captured.download = this.download;
      },
      remove() {},
    }),
    body: {
      appendChild() {},
    },
  };
});

afterEach(() => {
  (URL as unknown as { createObjectURL: unknown }).createObjectURL = origCreateObjectURL;
  (URL as unknown as { revokeObjectURL: unknown }).revokeObjectURL = origRevokeObjectURL;
  if (origBlob) {
    (globalThis as { Blob: unknown }).Blob = origBlob;
  }
  delete (globalThis as { document?: unknown }).document;
  vi.restoreAllMocks();
});

describe("exportHtmlReport (real module)", () => {
  it("escapes path/message and triggers download with sanitized filename", async () => {
    exportHtmlReport(report(), L);
 // Blob text resolves async in the mock — wait instead of guessing microtask depth.
    await vi.waitFor(() => expect(captured.clicked).toBe(true));

    expect(captured.download).toBe("remova-report-Demo_App_.html");
    expect(captured.html).toContain("Demo &lt;App&gt;");
    expect(captured.html).toContain("C:\\evil&lt;script&gt;");
    expect(captured.html).not.toContain("a &amp; b");
    expect(captured.html).toContain("<details><summary>技术详情</summary>");
    expect(captured.html).toContain(t().backendDetailUnavailable);
    expect(captured.html).not.toContain("<script>");
    expect(captured.html).toContain("清理");
    expect(captured.html).toContain("备份: C:\\bak");
 // labels come from the passed strings, not hardcoded English.
    expect(captured.html).toContain("<th>类型</th>");
    expect(captured.html).toContain("<th>结果</th>");
    expect(captured.html).toMatch(/<html lang="(zh|zh-CN|en)">/);
  });

  it("withholds restricted locations and raw diagnostics throughout the document", async () => {
    const hidden = ["personal data check incomplete", "ignored path", "cleanup object no longer matches the scan; scan again",
      "backup source could not be verified: Secret", "orphan ownership could not be verified; scan again"];
    exportHtmlReport(report({
      item_details: hidden.map(message=>({path:"C:\\Users\\Secret\\x",kind:"dir",status:"skipped",message})),
      errors:["access denied Secret"],restore_point_msg:"Secret",uninstall_message:"finish refused: Secret",
    }),L);
    await vi.waitFor(()=>expect(captured.clicked).toBe(true));
    expect(captured.html).not.toContain("Secret");
    expect(captured.html.match(/&lt;withheld&gt;/g)).toHaveLength(5);
    expect(captured.html.split(t().rvUnknown).length - 1).toBe(4);
  });

  it.each(["zh","en"] as const)("localizes PATH outcomes and drops unknown status strings in %s",async lang=>{
    vi.stubGlobal("localStorage",{setItem:vi.fn()});
    setLang(lang);
    try {
      const labels=t();
      exportHtmlReport(report({item_details:[
        {kind:"path",scope:"Machine",path:"C:\\Shared",status:"deleted",message:"PATH entry removed"},
        {kind:"path",scope:"User",path:"C:\\Shared",status:"skipped",message:"not found in PATH"},
        {kind:"path",path:"other",status:"raw-internal-state",message:"raw-internal-status"},
      ]}),labels);
      await vi.waitFor(()=>expect(captured.clicked).toBe(true));
      for(const label of [labels.pathEntryRemoved,labels.reportDeleted,labels.reportSkipped,labels.reasonNotInPath,labels.rvScopeMachine,labels.rvScopeUser]) expect(captured.html).toContain(label);
      expect(captured.html).not.toContain("raw-internal");
    }finally{setLang("zh");vi.unstubAllGlobals();}
  });
  it("shows dry-run label and aborted marker", async () => {
    exportHtmlReport(
      report({
        app_name: "X",
        dry_run: true,
        aborted: true,
        deleted: 0,
        skipped: 2,
        uninstall_message: "",
        backup_dir: "",
        item_details: [],
      }),
      L,
    );
    await vi.waitFor(() => expect(captured.html).toContain("演练"));
    expect(captured.html).toContain("已中止");
    expect(captured.download).toBe("remova-report-X.html");
  });
});
