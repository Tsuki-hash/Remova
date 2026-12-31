import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = path => readFileSync(new URL("../../" + path, import.meta.url), "utf8");

test("the loopback installer exercises the desktop resource and handoff path", () => {
  const probe = read("src-tauri/examples/update_install_fixture.rs");
  const command = read("src-tauri/src/commands/update/handoff.rs");
  for (const name of ["download_for", "dispatch_to"]) {
    assert.match(probe, new RegExp("\\b" + name + "\\("));
    assert.match(command, new RegExp("\\b" + name + "\\(", "g"));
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
