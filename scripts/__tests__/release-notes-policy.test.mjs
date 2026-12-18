import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const policy = fileURLToPath(new URL("../release-notes-policy.ps1", import.meta.url));
const hasPwsh = spawnSync("pwsh", ["-NoProfile", "-Command", "$PSVersionTable.PSVersion.Major"]).status === 0;

for (const [name, body, updater, accepts] of [
  ["manual prose", "更新请手动下载。", false, true],
  ["original promise", "可在 Remova 中安装后续通过更新签名验证的版本", false, false],
  ["unspaced promise", "可在Remova中安装后续版本", false, false],
  ["emphasized promise", "可在 **Remova** 中安装后续版本", false, false],
  ["wrapped promise", "可在\nRemova\t中安装后续版本", false, false],
  ["commented promise", "<!-- 可在 Remova 中安装后续版本 -->更新请手动下载。", false, true],
  ["missing precondition", "可在 Remova 中安装后续版本", true, false],
  ["commented precondition", "可在 Remova 中安装后续版本 <!-- 该构建已嵌入更新公钥 -->", true, false],
  ["unterminated comment", "可在 Remova 中安装后续版本 <!-- 该构建已嵌入更新公钥", true, false],
  ["visible precondition", "可在 Remova 中安装后续版本，该构建已嵌入更新公钥。", true, true],
  ["formatted precondition", "可在 **Remova** 中安装后续版本，**该构建已嵌入更新公钥**。", true, true],
]) {
  test(`update capability prose: ${name}`, { skip: !hasPwsh }, () => {
    const command = '. $env:TEST_NOTES_POLICY; Assert-ReleaseUpdatePromise -Body $env:TEST_NOTES_BODY -UpdaterAssets ($env:TEST_NOTES_UPDATER -eq "true")';
    const result = spawnSync("pwsh", ["-NoProfile", "-NonInteractive", "-Command", command], {
      encoding: "utf8",
      env: { ...process.env, TEST_NOTES_POLICY: policy, TEST_NOTES_BODY: body, TEST_NOTES_UPDATER: String(updater) },
      timeout: 10000,
    });
    assert.equal(result.status, accepts ? 0 : 1, `${result.stdout}\n${result.stderr}`);
    if (!accepts) assert.match(result.stderr, updater ? /embedded update public key/ : /ships no updater assets/);
  });
}
