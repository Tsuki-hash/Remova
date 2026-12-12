import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync, existsSync, copyFileSync } from "node:fs";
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

/**
 * A build record must describe the commit it was built from. A shared checkout
 * can be switched to another clean commit while the build runs; the six input
 * digests stay identical when that commit only changed ordinary sources, so
 * HEAD has to be compared again before any evidence is written.
 */
test("candidate build refuses to record evidence after the checkout moved", windows, t => {
  const scripts = fileURLToPath(new URL("../", import.meta.url));
  fixture(root => {
    const repo = join(root, "checkout");
    const localAppData = join(root, "localappdata");
    const tauriTools = join(localAppData, "tauri");
    const put = (name, content) => {
      const path = join(repo, name);
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, content);
      return path;
    };
    put(".gitignore", "src-tauri/target/\n.release-notes/\n");
    put("package-lock.json", "lock");
    put("src-tauri/Cargo.lock", "lock");
    put("src-tauri/tauri.conf.json", JSON.stringify({ version: "1.5.1" }));
    put("src-tauri/build.rs", "fixture");
    for (const file of ["installer.nsi", "installer-hooks.nsh", "installer.wxs", "install_guard.rs"]) {
      put(`src-tauri/windows/${file}`, "fixture");
    }
    put("src/label.txt", "first");
    for (const script of ["build-windows-candidate", "candidate-checkout"]) {
      copyFileSync(join(scripts, `${script}.ps1`), put(`scripts/${script}.ps1`, ""));
    }
    // The tool gate and every build tool are stubbed; only the git identity
    // checks under test run for real.
    put("scripts/check-windows-build-tools.ps1", "$global:LASTEXITCODE = 0");
    put("scripts/package-portable.ps1", "$global:LASTEXITCODE = 0");
    put("npm.cmd", [
      "@echo off",
      "if \"%5\"==\"build\" (",
      "  if \"%TEST_SWITCH_DURING_BUILD%\"==\"1\" git -C \"%CD%\" checkout -q --detach \"%TEST_SWITCH_TARGET%\"",
      "  echo BUILT",
      ") else (",
      "  echo tauri 2.12.3",
      ")",
      "exit /b 0",
    ].join("\r\n"));
    mkdirSync(join(tauriTools, "NSIS"), { recursive: true });
    mkdirSync(join(tauriTools, "WixTools314"), { recursive: true });
    copyFileSync(join(process.env.SystemRoot, "System32", "cmd.exe"),
      join(tauriTools, "NSIS", "makensis.exe"));
    for (const exe of ["candle.exe", "light.exe"]) {
      copyFileSync(join(process.env.SystemRoot, "System32", "cmd.exe"),
        join(tauriTools, "WixTools314", exe));
    }
    const outputs = [
      "remova.exe",
      "bundle/nsis/Remova_1.5.1_x64-setup.exe",
      "bundle/msi/Remova_1.5.1_x64_zh-CN.msi",
    ];
    for (const name of outputs) put(`src-tauri/target/release/${name}`, name);

    const git = (...args) => execFileSync("git", args, {
      cwd: repo, stdio: "pipe", encoding: "utf8",
      env: { ...process.env, GIT_CONFIG_GLOBAL: "NUL", GIT_CONFIG_SYSTEM: "NUL" },
    }).trim();
    const identity = ["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
      "-c", "commit.gpgsign=false", "-c", "core.hooksPath=NUL"];
    git("init", "-q");
    git("add", ".");
    git(...identity, "commit", "-qm", "first");
    const first = git("rev-parse", "HEAD");
    put("src/label.txt", "second");
    git("add", ".");
    git(...identity, "commit", "-qm", "second");
    const second = git("rev-parse", "HEAD");
    assert.notEqual(first, second);
    // Build the first commit, exactly like an isolated candidate build.
    git("checkout", "-q", first);

    const evidence = join(root, "evidence.json");
    const build = (extraEnv = {}) => spawnSync("pwsh",
      ["-NoProfile", "-NonInteractive", "-File", join(repo, "scripts/build-windows-candidate.ps1"),
        "-EvidenceFile", evidence], {
        cwd: repo, encoding: "utf8", timeout: 60000,
        env: {
          ...process.env,
          LOCALAPPDATA: localAppData,
          // The fixture's own npm stub must win over a real installation.
          PATH: `${repo}${process.platform === "win32" ? ";" : ":"}${process.env.PATH}`,
          ...extraEnv,
        },
      });

    // A fixed HEAD still produces evidence for that commit.
    const stable = build();
    assert.equal(stable.status, 0, `${stable.stdout}\n${stable.stderr}`);
    const record = JSON.parse(readFileSync(evidence, "utf8").replace(/^\uFEFF/, ""));
    assert.equal(record.commit, first);
    assert.equal(record.outputs_sha256["remova.exe"],
      createHash("sha256").update("remova.exe").digest("hex"));
    rmSync(evidence);

    // Switching to a clean commit that only changed an ordinary source during
    // the build must abort instead of describing the new commit as the first.
    const moved = build({ TEST_SWITCH_DURING_BUILD: "1", TEST_SWITCH_TARGET: second });
    assert.equal(moved.status, 1, `${moved.stdout}\n${moved.stderr}`);
    assert.match(moved.stderr, /checkout moved/i);
    assert.equal(existsSync(evidence), false, "a refused build must not write evidence");
    assert.equal(git("rev-parse", "HEAD"), second);
    assert.equal(git("status", "--porcelain", "--untracked-files=no"), "");
  });
});
