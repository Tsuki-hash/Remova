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

function fixture(t, version) {
  const work = mkdtempSync(join(tmpdir(), "remova-manifest-"));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const setup = "Remova_" + version + "_x64-setup.exe";
  writeFileSync(join(work, setup), "installer bytes for the test");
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

test("WinGet export binds the selected release, ARP identity, scope and both languages", t => {
  const { out, hash, run } = fixture(t, "9.8.7");
  const args = ["-Version", "9.8.7", "-ReleaseDate", "2027-01-02"];
  const result = run(...args);
  assert.equal(result.status, 0, result.stderr);
  const names = readdirSync(out).sort();
  assert.equal(names.length, 4);
  assert.deepEqual(names, readdirSync(examples).sort());
  for (const name of names) {
    const expected = read(join(examples, name)).replaceAll("1.6.0", "9.8.7")
      .replace("2026-12-27", "2027-01-02").replace(/InstallerSha256: [0-9A-F]{64}/, "InstallerSha256: " + hash.toUpperCase());
    assert.equal(read(join(out, name)), expected);
  }
  assert.match(run(...args).stderr, /new directory/);
});

test("WinGet export refuses duplicate digests, changed bytes and invalid release data", t => {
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

test("staged WinGet exports can use package.json without inventing a publication date", t => {
  const { version } = JSON.parse(read(join(root, "package.json")));
  const { out, run } = fixture(t, version);
  const r = run();
  assert.equal(r.status, 0, r.stderr);
  assert.doesNotMatch(read(join(out, "Tsuki-hash.Remova.installer.yaml")), /ReleaseDate:/);
  assert.equal(readdirSync(out).length, 4);
});
