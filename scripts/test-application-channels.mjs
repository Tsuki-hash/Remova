// Run only locally built, unbundled Remova binaries. The probe exits before
// starting Tauri, retaining backups, checking the network or launching setup.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";

const [profile, mode] = process.argv.slice(2);
assert.ok(["debug", "release"].includes(profile));
assert.ok(["true", "false"].includes(mode));
const root = fileURLToPath(new URL("../", import.meta.url));
const image = resolve(root, "src-tauri", "target", profile, "remova.exe");
const dir = mkdtempSync(join(tmpdir(), "remova-channel-"));
const options = { windowsHide: true, timeout: 30000 };
try {
  const prepared = spawnSync(process.execPath, [join(root, "scripts/prepare-application-signing.mjs"), image, dir], options);
  assert.equal(prepared.status, 0, prepared.stderr?.toString());
  const hashes = {};
  // An unregistered NSIS copy cannot be eligible. With a key, the current
  // account determines whether the elevation or registration check stops it.
  for (const [channel, allowed] of Object.entries({
    portable: [41], msi: [42], nsis: mode === "true" ? [44, 45] : [43],
  })) {
    const exe = join(dir, channel, "remova.exe");
    const result = spawnSync(exe, ["--check-update-channel"], options);
    assert.ifError(result.error);
    assert.ok(allowed.includes(result.status), channel + " unexpected update status " + result.status);
    hashes[channel] = createHash("sha256").update(readFileSync(exe)).digest("hex");
    console.error(channel + " status " + result.status);
  }
  console.log(JSON.stringify(hashes));
} finally {
  rmSync(dir, { recursive: true, force: true });
}
