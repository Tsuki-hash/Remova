import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const checkout = fileURLToPath(new URL("../candidate-checkout.ps1", import.meta.url));
const checksums = fileURLToPath(new URL("../make-checksums.ps1", import.meta.url));
const windows = { skip: process.platform !== "win32" };

function fixture(use) {
  const root = mkdtempSync(join(tmpdir(), "remova-candidate-"));
  try {
    use(root);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

const powershell = (cwd, file, args = []) => spawnSync("pwsh",
  ["-NoProfile", "-NonInteractive", "-File", file, ...args], { cwd, encoding: "utf8" });

test("candidate checkout permits local notes and blocks untracked build inputs", windows, () => {
  fixture(root => {
    const repo = join(root, "checkout");
    const runner = join(root, "check.ps1");
    mkdirSync(join(repo, "public"), { recursive: true });
    writeFileSync(runner, ["param($Helper)", "$ErrorActionPreference = 'Stop'", ". $Helper", "Assert-CandidateCheckout"].join("\n"));
    writeFileSync(join(repo, ".gitignore"), "docs/\ndist/\n*.log\n.env.*\n");
    writeFileSync(join(repo, "public", "existing.txt"), "tracked build resource");
    const git = (...args) => execFileSync("git", args, { cwd: repo, stdio: "pipe" });
    git("init");
    git("add", ".");
    git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
      "-c", "commit.gpgsign=false", "-c", "core.hooksPath=NUL", "commit", "-m", "fixture");
    const verify = () => powershell(repo, runner, [checkout]);
    assert.equal(verify().status, 0);
    writeFileSync(join(repo, "AGENTS.md"), "local notes");
    mkdirSync(join(repo, "docs"));
    writeFileSync(join(repo, "docs", "notes.txt"), "local notes");
    mkdirSync(join(repo, "dist"));
    writeFileSync(join(repo, "dist", "generated.txt"), "generated file");
    assert.equal(verify().status, 0);
    for (const file of ["public/extra.txt", "public/extra.log", ".env.production.local"]) {
      writeFileSync(join(repo, file), "fixture data");
      const result = verify();
      assert.equal(result.status, 1, result.stderr);
      assert.ok(result.stderr.includes("untracked build inputs"), result.stderr);
      rmSync(join(repo, file));
    }
    assert.equal(verify().status, 0);
  });
});

test("candidate checksums name exactly the three requested version packages", windows, () => {
  fixture(root => {
    const packages = [
      ["nsis", "Remova_1.5.3_x64-setup.exe"],
      ["msi", "Remova_1.5.3_x64_zh-CN.msi"],
      ["portable", "Remova_1.5.3_x64-portable.zip"],
    ];
    for (const [dir, name] of packages) {
      mkdirSync(join(root, dir));
      writeFileSync(join(root, dir, name), name);
      writeFileSync(join(root, dir, name.replace("1.5.3", "1.5.2")), "previous release");
    }
    const flat = join(root, "attachments");
    mkdirSync(flat);
    for (const [, name] of packages) writeFileSync(join(flat, name), name);
    const expected = packages.map(([, name]) =>
      `${createHash("sha256").update(name).digest("hex")}  ${name}`).sort();
    for (const [bundle, extra] of [[root, []], [flat, ["-Flat"]]]) {
      const generated = powershell(root, checksums, ["-Version", "1.5.3", "-BundleRoot", bundle, ...extra]);
      assert.equal(generated.status, 0, generated.stderr);
      const list = join(bundle, "SHA256SUMS.txt");
      assert.deepEqual(readFileSync(list, "utf8").trim().split(/\r?\n/).sort(), expected);
    }
    const missing = join(root, ...packages[1]);
    const output = join(dirname(missing), "rejected.txt");
    rmSync(missing);
    const result = powershell(root, checksums, ["-Version", "1.5.3", "-BundleRoot", root, "-Output", output]);
    assert.equal(result.status, 1, result.stderr);
    assert.match(result.stderr, /Missing release artifact/);
    assert.equal(existsSync(output), false);
  });
});
