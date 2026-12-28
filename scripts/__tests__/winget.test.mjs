import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../", import.meta.url));
const examples = join(root, "manifests/t/Tsuki-hash/Remova/1.6.0");
const read = p => readFileSync(p, "utf8").replaceAll("\r\n", "\n").trimEnd();

test("the published WinGet package is the unmodified x64 all-users MSI", () => {
  const manifest = read(join(examples, "Tsuki-hash.Remova.installer.yaml"));
  for (const line of [
    "InstallerType: msi", "InstallerLocale: zh-CN", "Scope: machine",
    "ElevationRequirement: elevationRequired", "- Architecture: x64",
    "  InstallerUrl: https://github.com/Tsuki-hash/Remova/releases/download/v1.6.0/Remova_1.6.0_x64_zh-CN.msi",
    "  InstallerSha256: 2F4C010224D29A858F4EED89ED3861C61C7E753D3B178CDB23415D2410F51076",
    "    UpgradeCode: '{AC8D7886-974F-5F69-9E26-3D9A91851DAB}'",
  ]) assert.ok(manifest.split("\n").includes(line), line);
  assert.equal(manifest.split("ProductCode: '{A70CA7E7-5F40-4C4D-9F23-A1A235F328A0}'").length, 3);
  assert.doesNotMatch(manifest, /nullsoft|\/S\b|InstallerSuccessCodes|elevationProhibited|setup\.exe|Scope: user/);
});

const windows = process.platform === "win32";
const productCode = "{5D5CB296-81D5-4A47-8339-6D274673B31B}";

// This is a metadata-only database. No payloads, installation sequences or custom actions.
function fixture(t, version, { template = "x64;0", ...overrides } = {}) {
  const work = mkdtempSync(join(tmpdir(), "remova-manifest-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const setup = "Remova_" + version + "_x64_zh-CN.msi";
  const fields = { ProductName: "Remova", Manufacturer: "remova", ProductVersion: version,
    ProductLanguage: "2052", ALLUSERS: "1", ProductCode: productCode,
    UpgradeCode: "{AC8D7886-974F-5F69-9E26-3D9A91851DAB}", ...overrides };
  const db = spawnSync("pwsh", ["-NoProfile", "-NonInteractive", "-Command", `
    $ErrorActionPreference = 'Stop'
    $engine = New-Object -ComObject WindowsInstaller.Installer
    $db = $engine.OpenDatabase($env:FIXTURE_FILE, 3)
    $view = $db.OpenView('CREATE TABLE Property (Property CHAR(72) NOT NULL, Value CHAR(255) NOT NULL PRIMARY KEY Property)')
    $view.Execute()
    $view.Close()
    $view = $db.OpenView('INSERT INTO Property (Property, Value) VALUES (?, ?)')
    foreach ($pair in ($env:FIXTURE_FIELDS | ConvertFrom-Json -AsHashtable).GetEnumerator()) {
      $row = $engine.CreateRecord(2)
      $row.StringData(1) = $pair.Key
      $row.StringData(2) = $pair.Value
      $view.Execute($row)
      $view.Close()
    }
    $summary = $db.SummaryInformation(1)
    $summary.Property(7) = $env:FIXTURE_TEMPLATE
    $summary.Persist()
    $db.Commit()
  `], { encoding: "utf8", env: { ...process.env, FIXTURE_FILE: join(work, setup),
    FIXTURE_FIELDS: JSON.stringify(fields), FIXTURE_TEMPLATE: template } });
  assert.ifError(db.error);
  assert.equal(db.status, 0, db.stderr);
  const hash = createHash("sha256").update(readFileSync(join(work, setup))).digest("hex");
  const sums = join(work, "SHA256SUMS.txt");
  const line = hash + "  " + setup + "\n";
  writeFileSync(sums, line);
  const out = join(work, "manifests");
  const run = (...args) => {
    const r = spawnSync("pwsh", ["-NoProfile", "-NonInteractive", "-File",
      join(root, "scripts/export-winget-manifest.ps1"), "-ReleaseDirectory", work,
      "-OutputDirectory", out, ...args], { encoding: "utf8" });
    assert.ifError(r.error);
    return r;
  };
  return { sums, out, hash, line, run };
}

test("WinGet export binds the selected release, ARP identity, scope and both languages", { skip: !windows }, t => {
  const { out, hash, run } = fixture(t, "9.8.7");
  const args = ["-Version", "9.8.7", "-ReleaseDate", "2027-01-02"];
  const result = run(...args);
  assert.equal(result.status, 0, result.stderr);
  const names = readdirSync(out).sort();
  assert.equal(names.length, 4);
  assert.deepEqual(names, readdirSync(examples).sort());
  for (const name of names) {
    const expected = read(join(examples, name)).replaceAll("1.6.0", "9.8.7")
      .replaceAll("{A70CA7E7-5F40-4C4D-9F23-A1A235F328A0}", productCode)
      .replace("2026-12-27", "2027-01-02").replace(/InstallerSha256: [0-9A-F]{64}/, "InstallerSha256: " + hash.toUpperCase());
    assert.equal(read(join(out, name)), expected);
  }
  assert.match(run(...args).stderr, /new directory/);
});

test("WinGet export refuses duplicate digests, changed bytes and invalid release data", { skip: !windows }, t => {
  const { line, out, run, sums } = fixture(t, "9.8.7");
  const args = ["-Version", "9.8.7"];
  writeFileSync(sums, line.repeat(2));
  assert.match(run(...args).stderr, /exactly one checksum/);
  writeFileSync(sums, "0".repeat(64) + line.slice(64));
  assert.match(run(...args).stderr, /Checksum mismatch/);
  writeFileSync(sums, line);
  assert.notEqual(run("-Version", "../9.8.7").status, 0);
  assert.notEqual(run(...args, "-ReleaseDate", "2027-02-30").status, 0);
  assert.equal(existsSync(out), false);
});

test("WinGet export rejects a mismatched MSI even with an accurate checksum", { skip: !windows }, t => {
  for (const mismatch of [{ ProductVersion: "8.7.6" }, { ALLUSERS: "2" }, { ProductCode: "invalid" },
    { template: "Intel;0" }, { ProductLanguage: "1033" }, { Manufacturer: "other" },
    { UpgradeCode: "{B5AE09D5-C391-4500-BFD4-8162219FB037}" }]) {
    const { out, run } = fixture(t, "9.8.7", mismatch);
    const r = run("-Version", "9.8.7");
    assert.notEqual(r.status, 0);
    assert.match(r.stderr, /MSI metadata/);
    assert.equal(existsSync(out), false);
  }
});

test("staged WinGet exports can use package.json without inventing a publication date", { skip: !windows }, t => {
  const { version } = JSON.parse(read(join(root, "package.json")));
  const { out, run } = fixture(t, version);
  const r = run();
  assert.equal(r.status, 0, r.stderr);
  assert.doesNotMatch(read(join(out, "Tsuki-hash.Remova.installer.yaml")), /ReleaseDate:/);
  assert.equal(readdirSync(out).length, 4);
});

test("WinGet dispatch uses the all-users installer and leaves installation to the community pipeline", () => {
  const workflow = read(join(root, ".github/workflows/winget.yml"));
  assert.ok(workflow.includes('Remova_${v}_x64_zh-CN.msi'));
  assert.doesNotMatch(workflow, /x64-setup\.exe|secrets\.|contents: write/);
  assert.match(workflow, /test-package\.ps1 .* -MsiOnly/);
  const probe = read(join(root, "scripts/winget/test-package.ps1"));
  const msi = probe.split("if ($MsiOnly) {")[1].split("\n}")[0];
  assert.match(msi, /test-msi-webview2\.ps1/);
  assert.match(msi, /\n    return$/);
  assert.doesNotMatch(probe.split(msi)[0] + msi, /New-LocalUser|EnableLocalManifestFiles|Start-Process|msiexec/i);
});
