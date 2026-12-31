import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = path => readFileSync(new URL("../../" + path, import.meta.url), "utf8");

test("the loopback installer exercises the desktop resource and handoff path", () => {
  const probe = read("src-tauri/examples/update_install_fixture.rs");
  for (const name of ["download_for", "dispatch_to"]) {
    assert.match(probe, new RegExp("\\b" + name + "\\("));
  }
  assert.match(probe, /resources_table\(\)/);
  assert.match(probe, /evaluate_install\(/);
  assert.match(probe, /discover_release\(/);
  assert.doesNotMatch(probe, /\.download_and_install\(/);
});

test("the installer consumes the exact channel bytes written by its hook", () => {
  const hook = read("src-tauri/windows/installer-hooks.nsh");
  const token = hook.match(/FileWrite\s+\$\w+\s+"([^"]+)"/)[1];
  const script = read("src-tauri/windows/installer.nsi");
  assert.match(script, new RegExp("FileRead \\$5 \\$7 " + Buffer.byteLength(token) + "\\b"));
  assert.ok(script.includes('StrCmpS $7 "' + token + '" 0 remova_invalid_update'));
  assert.ok(script.includes('StrCmp $6 "' + Buffer.byteLength(token) + '" 0 remova_invalid_update'));
  assert.ok(read("src-tauri/src/commands/update/nsis.rs").includes('= "' + token + '";'));
});

test("production entry points preserve unknown elevation and use shared handoff", () => {
  const update = read("src-tauri/src/commands/update.rs");
  const handoff = read("src-tauri/src/commands/update/handoff.rs");
  const body = (text, name) => text.split("fn " + name + "(")[1].split("\n}")[0];
  assert.match(body(update, "eligibility"), /sysops::is_process_elevated\(\)\.ok\(\)/);
  const calls = [
    ["download_verified_update", "download_for"],
    ["install_verified_update", "dispatch_to"],
  ];
  for (const [name, callee] of calls) {
    const invokes = source => body(source, name).includes(callee + "(");
    assert.ok(invokes(handoff));
    assert.ok(!invokes(handoff.replace(callee + "(", "other(")));
  }
});

test("the installed upgrade passes the same eligibility gate again before removal", () => {
  const script = read("scripts/test-nsis-maintenance.ps1");
  const section = script.split("Assert-Installed $nextVersion")[1];
  assert.match(section, /& \$Probe \$port \$publicKey 'equal' \$install \$product/);
  assert.match(section, /if \(\$LASTEXITCODE -ne 0\)/);
  assert.match(script, /\$parent = \[IO\.Path\]::GetFullPath\(\[IO\.Path\]::GetTempPath\(\)\)/);
});

test("the compiled desktop application reports its own channel before any startup work", () => {
  const lib = read("src-tauri/src/lib.rs").split("pub fn run() {")[1];
  const [early, primary] = lib.split("instance::primary(");
  assert.match(primary, /builder,\s*start_maintenance,/);
  assert.doesNotMatch(early, /std::thread::spawn|start_maintenance\(/);
  assert.match(early, /--check-update-channel/);
  assert.match(early, /update_channel_exit\(context\.config\(\)\)/);
  const source = read("src-tauri/src/commands/update.rs");
  const check = source.split("fn update_channel_exit(")[1].split("\n}")[0];
  assert.match(check, /eligibility\(config\)/);
  assert.match(source.split("fn eligibility(")[1].split("\n}")[0], /platform::bundle_type\(\)/);
  assert.equal((source.match(/eligibility\(app.config\(\)\)/g) || []).length, 2);
  const ci = read(".github/workflows/ci.yml").split("\n  package:")[0];
  assert.match(ci, /test-application-channels\.mjs/);
  const matrix = read("scripts/acceptance/run-install-matrix.ps1");
  assert.match(matrix, /Get-InstalledChannel \$exe/);
  assert.match(read("scripts/acceptance/installed-channel.ps1"), /Invoke-ChannelProcess \$Exe @\('--check-update-channel'\)/);
  for (const step of ["upgrade","reinstall"]) {
    assert.ok(matrix.includes('Assert-MatrixInstall "' + step + '-$CandidateVersion" $InstallDir $CandidateVersion $CandidateExeSha256'));
  }
  const release = read(".github/workflows/release.yml");
  assert.match(release, /test-application-channels\.mjs/);
  assert.match(release, /reference\[\$channel\]\.executable_sha256/i);
});
