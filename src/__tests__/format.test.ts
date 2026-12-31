// @vitest-environment jsdom
import { currentLang, setLang } from "../i18n";
import { describe, expect, it } from "vitest";
import {
  historyDate,
  formatError,
  isAccessDeniedError,
  prettyAppName,
  prettyPublisher,
  shortPath,
  sourceLabel,
} from "../lib/format";

const labels = {
  sourceHkcu: "当前用户",
  sourceHklm64: "系统 64 位",
  sourceHklm32: "系统 32 位",
  sourceStore: "Microsoft Store",
};

describe("sourceLabel", () => {
  it("maps technical codes to beginner labels", () => {
    expect(sourceLabel("HKLM64", labels)).toBe("系统 64 位");
    expect(sourceLabel("HKLM32", labels)).toBe("系统 32 位");
    expect(sourceLabel("HKCU", labels)).toBe("当前用户");
    expect(sourceLabel("Store", labels)).toBe("Microsoft Store");
    expect(sourceLabel("Custom", labels)).toBe("Custom");
  });
});

describe("formatError manage codes", () => {
  it("maps access_denied to Chinese admin guidance", () => {
 // default lang is zh
    const msg = formatError("manage:access_denied:WslInstaller");
    expect(msg).toContain("权限不足");
    expect(msg).toContain("WslInstaller");
    expect(msg).not.toContain("open service key");
    expect(isAccessDeniedError("manage:access_denied:WslInstaller")).toBe(true);
  });

  it("maps open_path not_found and raw os error 2", () => {
    expect(formatError("open_path:not_found")).toContain("位置不存在");
    expect(formatError("系统找不到指定的文件。(os error 2)")).toContain("位置不存在");
    expect(formatError("open_path:empty")).toContain("路径为空");
    expect(formatError("open_path:failed:boom")).toContain("资源管理器");
    expect(formatError("open_path:unsafe")).toContain("不是本地磁盘");
  });

  it("maps protected service", () => {
    const msg = formatError("manage:protected:WinDefend");
    expect(msg).toContain("关键服务");
    expect(msg).toContain("WinDefend");
  });

  it("maps RemovaError IPC code::message form", () => {
    expect(formatError("manage:protected::WinDefend")).toContain("关键服务");
    expect(formatError("manage:protected::WinDefend")).toContain("WinDefend");
    expect(formatError("manage:protected_registry::HKLM\\SOFTWARE\\Evil")).toContain("关键服务");
    expect(formatError("ai:explain::timeout")).toContain("智能解释");
    expect(formatError("backup:failed::disk full")).toBeTruthy();
  });

  it("does not misparse :: outside known IPC code prefixes", () => {
    // PACKAGED location strings use `::` but are not RemovaError IPC.
    const packaged = formatError(
      "PACKAGED::HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run::Evil",
    );
    expect(packaged).not.toContain("关键服务");
    expect(packaged).toContain("PACKAGED");
    // Generic `foo: bar :: detail` is not a known code either.
    const weird = formatError("error: something :: detail");
    expect(weird).not.toContain("关键服务");
    expect(weird).toContain("something");
    // Known prefixes still map.
    expect(formatError("manage:bad_name::svc")).toBeTruthy();
  });

  it("maps safety:protected to path protection, not service copy", () => {
    expect(formatError("safety:protected::")).toContain("受保护");
    expect(formatError("safety:protected::")).not.toContain("服务");
    expect(formatError("safety:protected::C:\\Users\\me\\Documents")).toContain("Documents");
    expect(formatError("safety:protected::C:\\Users\\me\\Documents")).not.toContain("关键服务");
  });
});

describe("formatError reboot gate repair", () => {
  it.each(["zh","en"] as const)("distinguishes a record beyond the read limit in %s",lang=>{
    const was=currentLang();
    try{
      setLang(lang);
      const label=formatError("reboot:gate_too_large");
      expect(label).toContain("1 MiB");
      expect(label).toMatch(lang==="zh"?/人工/:/support/i);
      expect(label).not.toEqual(formatError("reboot:gate_rename_failed"));
    }finally{setLang(was);}
  });
  it("keeps not-corrupt and rename-failed distinct and localized", () => {
    const notCorrupt = formatError("reboot:gate_not_corrupt");
    const renameFailed = formatError("reboot:gate_rename_failed");
    expect(notCorrupt).not.toBe(renameFailed);
    expect(notCorrupt).toContain("并未损坏");
    expect(renameFailed).toContain("权限");
    expect(renameFailed).not.toContain("reboot:gate_rename_failed");
  });
});

describe("formatError backend refusals", () => {
  it("localizes known backend diagnostics before the generic wrapper", () => {
    const elevated = formatError("elevated HKCU analysis refused", "analyze");
    expect(elevated).toContain("普通权限");
    expect(elevated).not.toContain("elevated HKCU");
    const stale = formatError(
      "cleanup item not from the latest analysis: D:\\Data\\X",
      "cleanup",
    );
    expect(stale).toContain("最近一次分析");
    expect(stale).not.toContain("cleanup item not from");
    expect(formatError("app is not from the latest scan", "analyze")).not.toContain("latest scan");
  });
});

describe("prettyAppName", () => {
  it("store GUID shortened", () => {
    const out = prettyAppName("5e869a0b1c2d3e4f.a1b2c3d4e5f67890", "Store");
    expect(out).toContain("5e869a0b");
    expect(out).toContain("Store");
  });
  it("normal name passthrough", () => {
    expect(prettyAppName("Visual Studio Code", "HKLM64")).toBe("Visual Studio Code");
  });
});

describe("prettyPublisher", () => {
  it("CN= extracts common name", () => {
    expect(prettyPublisher("CN=Foo Bar, O=Acme, C=US")).toBe("Foo Bar");
  });
  it("long name truncated", () => {
    const long = "A".repeat(50);
    expect(prettyPublisher(long).endsWith("…")).toBe(true);
  });
  it("store certificate DN collapses to signed package label", () => {
    const dn =
      "CN=Adobe Inc., OU=Acrobat, O=Adobe Inc., L=San Jose, S=California, C=US";
    const out = prettyPublisher(dn);
    expect(out.length).toBeLessThan(dn.length);
    expect(out === "Adobe Inc." || out.length < dn.length).toBe(true);
  });
});

describe("shortPath", () => {
  it("short path unchanged", () => {
    const p = "C:\\Temp\\a.txt";
    expect(shortPath(p)).toBe(p);
  });
  it("long path elided middle", () => {
    const p = `C:\\${"x".repeat(80)}\\end.exe`;
    const s = shortPath(p);
    expect(s.includes("…")).toBe(true);
    expect(s.length).toBeLessThan(p.length);
  });
});

describe("seal failure guidance", () => {
  it("explains elevation, legacy migration and invalid state including nested backup errors", () => {
    expect(formatError("backup:failed::seal:key_create_requires_admin")).toContain("管理员");
    expect(formatError("seal:legacy_manual_restore_only")).toContain("手工导出");
    expect(formatError("seal:v2_bad_mac")).toContain("保留备份");
    expect(formatError("seal:key_lost")).toContain("勿删除或重建密钥");
    expect(formatError("seal:file_manifest_mismatch")).toContain("无法核验备份清单");
    expect(formatError("seal:hash_read: seal:file_manifest_too_large")).toContain("超出校验上限");
  });
});

describe("update token contract", () => {
  it("maps update:* tokens to localized text without leaking internals", () => {
    expect(formatError("update:busy")).not.toBe("update:busy");
    expect(formatError("update:http_failed")).not.toContain("http_failed");
    expect(formatError("update:parse_failed")).not.toBe("update:parse_failed");
  });

  it("gives network and rate-limit states their own messages", () => {
    expect(formatError("update:network")).not.toBe(formatError("update:http_failed"));
    expect(formatError("update:rate_limited")).not.toBe(formatError("update:http_failed"));
    expect(formatError("update:network")).not.toContain("network");
    expect(formatError("update:rate_limited")).not.toContain("rate_limited");
  });
});

it.each(["zh","en"] as const)("explains a failed portable replacement in %s", lang=>{
  const previous=currentLang();
  setLang(lang);
  try {
    const message = formatError("update:portable_failed");
    expect(message).toMatch(/ZIP/);
    expect(message).toMatch(lang==="zh"?/新目录/:/new folder/i);
  } finally { setLang(previous); }
});

it("reads both native epoch seconds and ISO history timestamps", () => {
  const expected = "2026-12-01T00:00:00.000Z";
  expect(historyDate("1796083200")?.toISOString()).toBe(expected);
  expect(historyDate(expected)?.toISOString()).toBe(expected);
  expect(historyDate("invalid")).toBeNull();
  expect(historyDate()).toBeNull();
});

it.each(["zh","en"] as const)("distinguishes interrupted writes from contention in %s", async lang => {
  const {backendText}=await import("../lib/backendText");
  const {updateErrorMessage}=await import("../lib/installUpdate");
  const previous=currentLang();
  setLang(lang);
  try {
    const message=formatError("cleanup:interrupted");
    expect(message).toMatch(lang==="zh"?/重启 Remova/:/restart Remova/i);
    expect(message).not.toBe(formatError("update:busy"));
    expect(backendText("cleanup:interrupted")).toBe(message);
    expect(updateErrorMessage("cleanup:interrupted")).toBe(message);
  } finally { setLang(previous); }
});
