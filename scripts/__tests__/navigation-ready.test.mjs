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

test("the real launch wait uses the executable version and both visible enabled controls", t => {
  const probe = spawnSync("pwsh", ["-NoProfile", "-NonInteractive", "-Command", `
    $ErrorActionPreference = 'Stop'
    . ./acceptance-common.ps1
    # Only replace the OS read. Exercise the real timeout and matching code.
    function Get-RemovaUiSnapshot($Process) { $script:snapshot }
    $proc = Get-Process -Id $PID
    foreach ($v in @('1.4.0','1.5.3.0','1.6.0')) {
      $labels = Get-RemovaNavigationLabels $v
      foreach ($i in 0,2) {
        $region = if ($i -eq 0) { '导航' } else { 'Navigation' }
        $first = @{Name=$labels[$i]; IsEnabled=$true; IsOffscreen=$false; Owner="sidebar"; Region=$region}
        $last = @{Name=$labels[$i+1]; IsEnabled=$true; IsOffscreen=$false; Owner="sidebar"; Region=$region}
        $script:snapshot = @{Version=$v; Buttons=@($first,$last)}
        if (!(Wait-RemovaUiReady $proc 300)) { throw "missed $v language $i" }
        foreach ($invalid in 'disabled','hidden','missing','blank','wrongVersion','mixedLanguages','sameNameOnHome','otherNavigation','bothOutside','staleRegion','missingOwner') {
          $script:snapshot = @{Version=$v; Buttons=@($first.Clone(),$last.Clone())}
          switch ($invalid) {
            sameNameOnHome {
              $snapshot.Buttons[0].IsEnabled=$false
              $snapshot.Buttons+=@{Name=$first.Name; IsEnabled=$true; IsOffscreen=$false; Owner='home'; Region='main'}
            }
            otherNavigation { $snapshot.Buttons[1].Owner='second' }
            bothOutside { $snapshot.Buttons | ForEach-Object { $_.Region = 'main' } }
            staleRegion { $snapshot.Buttons[0].Region = if ($i -eq 0) { 'Navigation' } else { '导航' } }
            missingOwner { $snapshot.Buttons[0].Owner=$null }
            disabled { $snapshot.Buttons[1].IsEnabled=$false }
            hidden { $snapshot.Buttons[0].IsOffscreen=$true }
            missing { $snapshot.Buttons=@($first) }
            mixedLanguages { $snapshot.Buttons[1].Name=$labels[3-$i] }
            blank { $snapshot.Buttons=@() }
            wrongVersion { $snapshot.Version=if($v -eq '1.6.0'){'1.5.3'}else{'1.6.0'} }
          }
          if (Wait-RemovaUiReady $proc 60) { throw "accepted $invalid $v" }
        }
      }
    }`], { cwd: new URL("../acceptance/", import.meta.url), encoding: "utf8" });
  if (probe.error?.code === "ENOENT") return t.skip("PowerShell unavailable");
  assert.equal(probe.status, 0, probe.stderr);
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
    const sample = {role:{value:"DisclosureTriangle"}, name:{value:label("pendingReviewTitle")+" · 1"}};
    assert.equal(hasReadyNavigation([nav, software, tools], true), false);
    assert.equal(hasReadyNavigation([nav, software, tools, sample], true), true);
    assert.equal(hasReadyNavigation([nav, software, tools, {...sample,ignored:true}], true), false);
    assert.equal(hasReadyNavigation([nav, software, tools, {...sample,name:{value:label("pendingReviewTitle")+" · 11"}}], true), false);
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
