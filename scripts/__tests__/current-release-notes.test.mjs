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
  const configured = process.env.REMOVA_CI_UPDATER ?? "true";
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

test("the affected release notes omit in-app upgrade instructions and the fix explains the manual transition", () => {
  const changelog = readFileSync(join(root, "CHANGELOG.md"), "utf8").replaceAll("\r\n", "\n");
  for (const affected of ["1.6.1", "1.6.2"]) {
    const notes = changelog.split("## [" + affected + "]")[1]?.split("\n## ")[0];
    assert.ok(notes);
    assert.match(notes, /Get-FileHash/);
    assert.doesNotMatch(notes, /应用内更新|In-app updates|下载并安装|Download and install/i);
  }

  const fixed = changelog.split("## [1.6.3]")[1]?.split("\n## ")[0];
  assert.ok(fixed);
  assert.match(fixed, /1\.6\.1.*1\.6\.2.*手动安装/);
  assert.match(fixed, /1\.6\.1.*1\.6\.2.*install.*manually/i);
  assert.match(fixed, /该构建已嵌入更新公钥/);
  assert.match(fixed, /same channel/i);
});


test("current recovery links work outside the repository and both languages explain verification",()=>{
  const notes=readFileSync(join(root,"CHANGELOG.md"),"utf8").split("## ["+version+"]")[1]?.split("\n## ")[0];
  assert.ok(notes);
  assert.match(notes,/Windows installers are unsigned/i);
  assert.match(notes,/Compare .*SHA-?256.*SHA256SUMS\.txt/i);
  assert.match(notes,/EXE, MSI (?:or|and) ZIP/i);
  const links=[...notes.matchAll(/\]\(([^)]+RECOVERY\.md|RECOVERY\.md)\)/g)];
  assert.equal(links.length,2);
  for(const [,href] of links)assert.equal(href,"https://github.com/Tsuki-hash/Remova/blob/v"+version+"/RECOVERY.md");
  const series=version.split(".").slice(0,2).join(".")+".x";
  assert.ok(readFileSync(join(root,"SECURITY.md"),"utf8").includes("| "+series+" | ✅ |"));
});

test("both storage guides distinguish per-folder backups and volume counters",()=>{
  const read=name=>readFileSync(join(root,name),"utf8");
  assert.match(read("CONFIGURATION.md"),/单应用.*逐目录.*保留/);
  assert.match(read("USAGE.md"),/逐目录.*备份.*其他目录/);
  assert.match(read("USAGE.en.md"),/per folder.*backup.*other folders/i);
  assert.match(read("USAGE.md"),/用户级登记.*备份.*管理员/);
  assert.match(read("USAGE.en.md"),/user registration.*backup.*administrator/i);
  assert.match(read("USAGE.md"),/同一卷.*可用空间.*原估算/);
  assert.match(read("USAGE.en.md"),/same volume.*free space.*original estimate/i);
});

test("all signed channels explain the initial manual step and the portable rollback", () => {
  const text = name => readFileSync(join(root,name),"utf8");
  const change = text("CHANGELOG.md").split("## [1.6.3]")[1].split("## [1.6.2]")[0];
  for (const prose of [change,text(".github/UPDATER_NOTICE.md")]) {
    assert.match(prose,/MSI.*管理员/);
    assert.match(prose,/ZIP.*旧版/);
    assert.match(prose,/MSI.*administrator/i);
    assert.match(prose,/ZIP.*previous/i);
    assert.doesNotMatch(prose,/ZIP.*继续手动|Keep updating the all-users MSI|Continue to update the all-users MSI/);
  }
  assert.match(text("RECOVERY.md"),/Remova-.*previous\.exe/);
  assert.match(text(".github/RELEASE_SIGNING.md"),/nine attachments/);
  assert.match(text(".github/RELEASE_SIGNING.md"),/windows-x86_64-portable/);
});

test("language links reach their own release in isolation and on the full page", () => {
  const source = readFileSync(join(root,"CHANGELOG.md"),"utf8");
  const historical = source.split("## [1.6.0]")[1]?.split("\n## ")[0];
  assert.ok(historical);
  const navigation = [...historical.matchAll(/\[(中文|English)\]\(#([^)]+)\)/g)];
  assert.equal(navigation.length,2);
  for (const page of [historical,source,"### 中文\n### English\n"+source]) {
    const headings = [...page.matchAll(/^### (.+)$/gm)];
    for (const [,language,target] of navigation) {
      const matches = headings.filter(([,title]) =>
        title.trim().toLowerCase().replace(/[.]/g,"").replaceAll(" ","-") === target);
      assert.equal(matches.length,1,target);
      assert.equal(matches[0][1].trim(),language+" 1.6.0");
      assert.ok(matches[0].index >= page.indexOf(historical));
      assert.ok(matches[0].index < page.indexOf(historical)+historical.length);
    }
  }
});
