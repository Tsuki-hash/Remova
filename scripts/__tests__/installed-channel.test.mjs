import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../", import.meta.url));
test("the installed channel gate runs after packaging and before publishing any draft", () => {
  const flow = name => readFileSync(join(root, ".github/workflows", name + ".yml"), "utf8");
  const release = flow("release");
  const gate = release.indexOf("test-installed-channel-ci.ps1");
  assert.ok(gate > release.indexOf("get-package-exe-reference.ps1") && gate < release.indexOf("create GitHub release draft"));
  assert.match(release.slice(gate, gate + 370), /reference\.nsis\.executable_sha256/);
  assert.match(release.slice(gate, gate + 370), /UPDATE_MODE/);
  const ci = flow("ci");
  assert.ok(ci.indexOf("test-installed-channel-ci.ps1") > ci.indexOf("npm run smoke:portable"));
  const parent = readFileSync(join(root, "scripts/test-installed-channel-ci.ps1"), "utf8");
  assert.match(parent, /github-hosted/);
  assert.match(parent, /-LoadUserProfile/);
  assert.match(parent, /'fresh', 'upgrade'/);
  assert.match(parent, /377967e921d23951edc5a1d286cdaceeb48f41073b4b064fe1e1e106b7a0e8b2/);
});

test("each packaged channel uses an independent native probe in a disposable account", () => {
  const read = name => readFileSync(join(root,name),"utf8");
  const release=read(".github/workflows/release.yml");
  assert.ok(release.indexOf("package portable zip") < release.indexOf("sign and verify final updater artifacts"));
  assert.match(release,/\$manifest\.assets\.Count -eq 9/);
  for (const workflow of [release,read(".github/workflows/ci.yml")]) {
    assert.match(workflow, /test-installed-channel-ci\.ps1.*-References \$reference/);
  }
  const parent=read("scripts/test-installed-channel-ci.ps1");
  const worker=read("scripts/test-installed-channel-user.ps1");
  assert.match(parent,/9f83a4df9ea3ed3e0761470c3e5651fb3045524a02d7cfe5fae77b8807000d46/);
  assert.match(parent,/msiexec\.exe/);
  for (const channel of ["msi","portable"]) {
    assert.ok(parent.includes("$References."+channel+".executable_sha256"));
    assert.ok(parent.includes("$References."+channel+".package_sha256"));
  }
  assert.match(worker,/Expand-Archive/);
  assert.match(worker,/Assert-Probe .*46/);
  assert.match(worker,/Assert-Probe .*47/);
  assert.match(worker,/Assert-Probe .*42/);
  assert.match(worker,/Assert-Probe .*41/);
});

test("checks the installed bytes, restores the marker on failure and never validates a timeout", {
  skip: process.platform !== "win32",
}, t => {
  const dir = mkdtempSync(join(tmpdir(), "remova-channel-tests-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const harness = join(dir, "exercise.ps1");
  writeFileSync(harness, String.raw`
param($Source)
$ErrorActionPreference = 'Stop'
. $Source
$exe = Join-Path $PSScriptRoot 'remova.exe'
$marker = Join-Path $PSScriptRoot '.remova-install-channel'
[IO.File]::WriteAllText($exe, 'only a test file')
$hash = (Get-FileHash $exe).Hash
function Start-Process($FilePath,$ArgumentList) {
    if ($FilePath -ne $exe -or $ArgumentList -ne '--check-update-channel') { throw 'unexpected file' }
    $valid = [IO.File]::ReadAllText($marker) -ceq 'nsis-current-user-v1'
    $status = if ($fault -eq 'manual') { 43 } elseif ($fault -eq 'wrong') { 41 }
        elseif (!$valid -and $fault -ne 'accept-invalid') { 45 }
        elseif ($script:calls -eq 2 -and $fault -eq 'bad-restore') { 45 } else { 40 }
    $script:calls++
    $p=[pscustomobject]@{ExitCode=$status}
    $p | Add-Member ScriptMethod WaitForExit { $fault -ne 'timeout' -or $script:calls -ne 2 -or $script:killed }
    $p | Add-Member ScriptMethod Kill { $script:killed=$true }
    $p | Add-Member ScriptMethod Dispose { $script:disposed++ }
    $p
}
foreach ($fault in 'wrong','wrong-hash','bad-marker','accept-invalid','bad-restore','timeout','manual','valid') {
    $script:calls=$script:disposed=0
    $script:killed=$false
    $inputMarker=if ($fault -eq 'bad-marker') {'broken'} else {'nsis-current-user-v1'}
    [IO.File]::WriteAllText($marker,$inputMarker)
    $expected=if ($fault -eq 'wrong-hash') {'a'*64} else {$hash}
    $message=''
    try { Assert-InstalledChannel $PSScriptRoot $expected ($fault -ne 'manual') }
    catch { $message=$_.Exception.Message }
    $count=switch ($fault) {
        'wrong-hash' {0}
        'bad-marker' {0}
        'manual' {1}
        'wrong' {1}
        'accept-invalid' {2}
        'timeout' {2}
        default {3}
    }
    if (($message -eq '') -ne ($fault -in 'valid','manual') -or $script:calls -ne $count -or
        $script:disposed -ne $count -or $script:killed -ne ($fault -eq 'timeout') -or
        [IO.File]::ReadAllText($marker) -cne $inputMarker) { throw "$fault calls=$script:calls expected=$count error=$message" }
}
`);
  const run=spawnSync("pwsh",["-NoProfile","-NonInteractive","-File",harness,join(root,"scripts/acceptance/installed-channel.ps1")],
    {encoding:"utf8",timeout:25000});
  assert.equal(run.status,0,run.stdout+run.stderr);
});

test("both MSI checks pass native absolute package paths to Windows Installer", {
  skip: process.platform !== "win32",
}, t => {
  const dir = mkdtempSync(join(tmpdir(), "remova msi paths-"));
  t.after(() => rmSync(dir, {recursive:true, force:true}));
  const harness = join(dir,"arguments.ps1");
  writeFileSync(harness, String.raw`
param($Source)
$ErrorActionPreference='Stop'
. $Source
$folder=Join-Path $PSScriptRoot 'install here'
foreach ($file in 'previous.msi','candidate package.msi') {
    $expected=Join-Path $PSScriptRoot $file
    [IO.File]::WriteAllText($expected,'fixture only')
    foreach ($path in "$PSScriptRoot/$file",$expected) {
        $actual = @(Get-MachineSetupArguments /i $path -InstallDir $folder)
        if ($actual.Count -ne 5 -or $actual[0] -cne '/i' -or $actual[1] -cne ('"{0}"' -f $expected) -or
            $actual[2] -cne '/qn' -or $actual[3] -cne '/norestart' -or $actual[4] -cne ('INSTALLDIR="{0}"' -f $folder)) {
            throw "Invalid install arguments $actual"
        }
        $upgrade = @(Get-MachineSetupArguments /i $path)
        if ($upgrade.Count -ne 4 -or $upgrade[1] -cne $actual[1]) { throw 'Upgrade must reuse the registered folder.' }
        $remove = @(Get-MachineSetupArguments /x $path "$PSScriptRoot/log.txt")
        if ($remove.Count -ne 6 -or $remove[0] -cne '/x' -or $remove[1] -cne $actual[1] -or
            $remove[4] -cne '/l*v' -or $remove[5] -cne ('"{0}"' -f (Join-Path $PSScriptRoot 'log.txt'))) {
            throw "Invalid removal arguments $remove"
        }
    }
}
`);
  const helper = join(root,"scripts/test-machine-install.ps1");
  const run=spawnSync("pwsh",["-NoProfile","-NonInteractive","-File",harness,helper],{encoding:"utf8",timeout:15000});
  assert.equal(run.status,0,run.stdout+run.stderr);
  for(const script of [helper,join(root,"scripts/test-installed-channel-ci.ps1")]){
    assert.match(readFileSync(script,"utf8"),/\$arguments = Get-MachineSetupArguments /);
  }
});
