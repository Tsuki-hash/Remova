import { test } from "node:test";
import { strict as assert } from "node:assert";
import { readFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { hasReadyNavigation } from "../test-installed-navigation.mjs";

test("the installation matrix recognizes previous versions without accepting old buttons for a current build", t => {
  const probe = spawnSync("pwsh", ["-NoProfile", "-NonInteractive", "-Command", `
    $ErrorActionPreference = 'Stop'
    . ./acceptance-common.ps1
    foreach ($version in '1.4.0', '1.5.3.0', '1.6.0', '1.6.0.0', 'unknown') {
      (Get-RemovaNavigationLabels $version) -join '|'
    }`], { cwd: new URL("../acceptance/", import.meta.url), encoding: "utf8" });
  if (probe.error?.code === "ENOENT") return t.skip("PowerShell unavailable");
  assert.equal(probe.status, 0, probe.stderr);
  const current = "卸载软件|全部工具|Uninstall apps|All tools";
  assert.deepEqual(probe.stdout.trim().split(/\r?\n/), [
    "软件|更多|Software|More", "软件|工具箱|Software|Toolbox", current, current, current,
  ]);
});

for (const lang of ["zh", "en"]) {
  const dict = readFileSync(new URL("../../src/i18n/" + lang + ".ts", import.meta.url), "utf8");
  const label = key => dict.match(new RegExp("    " + key + ': "([^"]+)"'))[1];
  const nav = { nodeId: "nav", role: { value: "navigation" }, name: { value: label("navRegion") } };
  const item = (text, parentId = "nav") => ({ parentId, role: { value: "button" }, name: { value: text } });
  test("startup must observe the current enabled sidebar in " + lang, () => {
    const software = item(label("navSoftware"));
    const tools = item(label("navMore"));
    assert.equal(hasReadyNavigation([nav, software, tools]), true);
    const group = { nodeId: "group", parentId: "nav", role: { value: "generic" } };
    assert.equal(hasReadyNavigation([nav, group, { ...software, parentId: "group" }, tools]), true);
    assert.equal(hasReadyNavigation([nav, { ...group, parentId: "group" }, { ...software, parentId: "group" }, tools]), false);
    assert.equal(hasReadyNavigation([nav, { ...software, name: undefined }, tools]), false);
    assert.equal(hasReadyNavigation([nav, item(label("navSoftware"), "home"), tools]), false);
    assert.equal(hasReadyNavigation([nav, { ...software, ignored: true }, tools]), false);
    assert.equal(hasReadyNavigation([nav, { ...software, properties: [{ name: "disabled", value: { value: true } }] }, tools]), false);
    assert.equal(hasReadyNavigation([nav, item(label("toolGroupApps"), "tabs")]), false);
    const ps = readFileSync(new URL("../acceptance/acceptance-common.ps1", import.meta.url), "utf8");
    for (const key of ["navSoftware", "navMore"]) assert.ok(ps.includes("'" + label(key) + "'"));
  });
}
