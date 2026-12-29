import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../", import.meta.url));
const { version } = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));

// Run the real extractor in an isolated output directory, including on CI.
// A successful extraction of a historical example says nothing about today's release body.
test("the current unsigned release opens with the required verification steps", t => {
  const work = mkdtempSync(join(tmpdir(), "remova-notes-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  mkdirSync(join(work, "scripts"));
  for (const name of ["extract-release-notes.ps1", "release-notes-policy.ps1"]) {
    copyFileSync(join(root, "scripts", name), join(work, "scripts", name));
  }
  const source = readFileSync(join(root, "CHANGELOG.md"), "utf8");
  const configured = process.env.REMOVA_CI_UPDATER ?? String(version === "1.6.1");
  const run = (text, updater = configured === "true") => {
    writeFileSync(join(work, "CHANGELOG.md"), text);
    const result = spawnSync("pwsh", ["-NoProfile", "-NonInteractive", "-File",
      join(work, "scripts", "extract-release-notes.ps1"), "-Tag", "v" + version,
      "-CheckDownloadNotes", "-Unsigned", ...(updater ? ["-UpdaterAssets"] : [])], { cwd: work, encoding: "utf8" });
    assert.ifError(result.error);
    return result;
  };
  const extracted = run(source);
  assert.equal(extracted.status, 0, extracted.stderr);
  const body = readFileSync(join(work, ".release-notes", "v" + version + ".md"), "utf8");
  assert.ok(body.startsWith("## Remova " + version));
  assert.ok(body.includes("Remova_" + version + "_x64-setup.exe"));
  assert.match(body, /SHA256SUMS\.txt/);
  {
    const body = source.split("## [1.6.0]")[1]?.split("\n## ")[0];
    assert.ok(body);
    assert.match(body,/联合卸载超时.*清理.*停止.*重新扫描.*确认/);
    assert.match(body,/combined uninstall.*times out.*cleanup stops.*scan again.*confirm/i);
    assert.match(body,/MSI.*maintenance.*conflict/i);
    assert.match(body,/firewall.*stale|stale.*firewall/i);
    const navigation = readFileSync(join(root, "src", "i18n", "en.ts"), "utf8");
    const label = navigation.match(/\bnavRecords:\s*"([^"]+)"/)?.[1];
    assert.ok(label && body.includes(label));
    for (const [, page] of body.matchAll(/\b(?:in|under|open|from|to) (Activity|Records)\b/g)) {
      assert.equal(page, label, "English notes should use the visible activity page name");
    }
  }
  const heading = source.split(/\r?\n/).find(line =>
    line.startsWith("## [" + version + "]") || line.startsWith("## [v" + version + "]"));
  assert.ok(heading);
  const blocked = run(source.replace(heading, heading + "\n\n- Feature list before verification"));
  assert.notEqual(blocked.status, 0);
  assert.match(blocked.stderr, /Release notes must start/);

  // Use the real notice against both modes, independently of the currently
  // configured release channel and the version checked out by CI.
  const notice = readFileSync(join(root, ".github/UPDATER_NOTICE.md"), "utf8");
  const prefix = body.split("### 下载与校验")[1].split("### ")[0];
  const next = heading + "\n\n本版提供未签名 Windows 安装包。Windows 可能显示发布者或 SmartScreen 提示。\n\n### 下载与校验" +
    prefix + "\n\n" + notice;
  assert.equal(run(next, true).status, 0);
  assert.match(run(next, false).stderr, /ships no updater assets/);
  assert.match(run(next.replace("该构建已嵌入更新公钥", ""), true).stderr, /embedded update public key/);
});

test("the CI release check uses the repository update switch without signing credentials", () => {
  const workflow = readFileSync(join(root, ".github/workflows/ci.yml"), "utf8");
  const check = workflow.split("      - name: ").find(step => step.includes("extract-release-notes.ps1"));
  assert.ok(workflow.includes("REMOVA_CI_UPDATER: ${{ vars.UPDATER_ENABLED || 'false' }}"));
  assert.ok(check.includes("-UpdaterAssets:($env:REMOVA_CI_UPDATER -ceq 'true')"));
  assert.doesNotMatch(check, /secrets\./);
  const { plugins } = JSON.parse(readFileSync(join(root, "src-tauri/tauri.conf.json"), "utf8"));
  assert.equal(plugins.updater.requireSignedVersion, true);
  assert.equal(plugins.updater.pubkey, "");
  assert.deepEqual(plugins.updater.endpoints, ["https://github.com/Tsuki-hash/Remova/releases/latest/download/latest.json"]);
});

test("the first update-enabled version includes both transition instructions after checksum verification", () => {
  const changelog = readFileSync(join(root, "CHANGELOG.md"), "utf8").replaceAll("\r\n", "\n");
  const notes = changelog.split("## [1.6.1]")[1]?.split("\n## ")[0];
  assert.ok(notes);
  const notice = readFileSync(join(root, ".github/UPDATER_NOTICE.md"), "utf8").replaceAll("\r\n", "\n").trim();
  assert.ok(notes.includes(notice));
  assert.ok(notes.indexOf("Get-FileHash") > 0 && notes.indexOf(notice) > notes.indexOf("Get-FileHash"));
  assert.match(notes, /同一渠道/);
  assert.match(notes, /same channel/i);
});
