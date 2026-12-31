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
  assert.match(parent, /Get-UpgradeSources \$version/);
  assert.match(parent, /Assert-PortableLayout/);
  assert.match(parent, /'upgrade163'/);
  assert.match(parent, /-LoadUserProfile/);
  assert.match(parent, /'fresh', 'upgrade'/);
  assert.match(readFileSync(join(root,"scripts/acceptance/installed-channel.ps1"),"utf8"), /377967e921d23951edc5a1d286cdaceeb48f41073b4b064fe1e1e106b7a0e8b2/);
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
  assert.match(readFileSync(join(root,"scripts/acceptance/installed-channel.ps1"),"utf8"), /9f83a4df9ea3ed3e0761470c3e5651fb3045524a02d7cfe5fae77b8807000d46/);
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

test("the upgrade sources bind each older version to the matching Windows packages", t => {
  const work = mkdtempSync(join(tmpdir(), "remova-sources-"));
  t.after(() => rmSync(work, { recursive:true, force:true }));
  const harness = join(work, "sources.ps1");
  writeFileSync(harness, String.raw`
param($Source)
$ErrorActionPreference = 'Stop'
. $Source
foreach ($target in '1.6.2','1.6.3','1.5.99') {
    $rejected = $false
    try { $null = Get-UpgradeSources $target } catch { $rejected = $true }
    if (!$rejected) { throw "Target $target must be newer than every source" }
}
$rows = @(Get-UpgradeSources '1.6.4')
if ($rows.Count -ne 2 -or $rows[0].version -cne '1.6.2' -or $rows[1].version -cne '1.6.3') { throw 'Unexpected upgrade matrix' }
$rows | ConvertTo-Json -Depth 5
`);
  const source=join(root,"scripts/acceptance/installed-channel.ps1");
  const result=spawnSync("pwsh",["-NoProfile","-NonInteractive","-File",harness,source],{encoding:"utf8"});
  assert.equal(result.status,0,result.stdout+result.stderr);
  const [manual,previous]=JSON.parse(result.stdout);
  assert.equal(manual.exe.hash,"377967e921d23951edc5a1d286cdaceeb48f41073b4b064fe1e1e106b7a0e8b2");
  assert.equal(manual.msi.hash,"9f83a4df9ea3ed3e0761470c3e5651fb3045524a02d7cfe5fae77b8807000d46");
  for (const [channel,suffix,hash] of [
    ["exe","-setup.exe","9bb605deaaeb5c4234176393d8969edbe51afb09736c4ff0508662a685451180"],
    ["msi","_zh-CN.msi","f4a921181bb560ef9c0ecd5d5b485f68472bd89f6cf5569aaa1ab23931720cb3"],
    ["zip","-portable.zip","273f4f4af5ba7b8847736819822eb297c217cfd1d0eddf7c91ce9f195a4a8248"],
  ]) {
    assert.equal(previous[channel].name,"Remova_1.6.3_x64"+suffix);
    assert.equal(previous[channel].hash,hash);
    assert.match(previous[channel].executable,/^[a-f0-9]{64}$/);
  }
});

test("portable checks use the versioned four-file layout and reject wrong notices and extra files", t => {
  const dir=mkdtempSync(join(tmpdir(),"remova-layout-"));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const harness=join(dir,"layout.ps1");
  writeFileSync(harness,String.raw`
param($Source, $Template)
$ErrorActionPreference='Stop'
. $Source
$stage=New-Item -ItemType Directory -Path "$PSScriptRoot/fixture"
$zip="$PSScriptRoot/fixture.zip"
foreach ($file in 'Remova.exe','LICENSE','THIRD-PARTY-NOTICES.md') {
    [IO.File]::WriteAllText((Join-Path $stage $file),'fixture')
}
[IO.File]::WriteAllText((Join-Path $stage 'PORTABLE.txt'), ([IO.File]::ReadAllText($Template) -replace '\r\n', [char]10).Replace('{version}','1.6.3'))
[IO.Compression.ZipFile]::CreateFromDirectory($stage.FullName, $zip)
Assert-PortableLayout $zip '1.6.3' $Template
function Assert-Rejected($ZipFile, $Version) {
    try { Assert-PortableLayout $ZipFile $Version $Template } catch { return }
    throw 'Unexpected portable layout was accepted.'
}
Assert-Rejected $zip '1.6.4'
[IO.File]::WriteAllText((Join-Path $stage 'extra.txt'),'fixture')
$other="$PSScriptRoot/extra.zip"
[IO.Compression.ZipFile]::CreateFromDirectory($stage.FullName, $other)
Assert-Rejected $other '1.6.3'
`);
  const run=spawnSync("pwsh",["-NoProfile","-NonInteractive","-File",harness,
    join(root,"scripts/acceptance/installed-channel.ps1"),join(root,"src-tauri/windows/PORTABLE.txt")],
    {encoding:"utf8",timeout:30000});
  assert.equal(run.status,0,run.stdout+run.stderr);
});

test("both installed channel scripts parse as PowerShell", () => {
  for (const file of ["scripts/test-installed-channel-ci.ps1","scripts/test-installed-channel-user.ps1"]) {
    const command = "$issues=$null; $null=[Management.Automation.Language.Parser]::ParseFile((Resolve-Path '"+file+"'),[ref]$null,[ref]$issues); if($issues){throw ($issues | Out-String)}";
    const run = spawnSync("pwsh",["-NoProfile","-NonInteractive","-Command",command],
      {cwd:root,encoding:"utf8",timeout:30000});
    assert.equal(run.status,0,run.stdout+run.stderr);
  }
});

test("reopens each upgraded distribution and verifies profile preservation through rollback", t => {
  const temp=mkdtempSync(join(tmpdir(),"remova-upgrade-profile-"));
  t.after(()=>rmSync(temp,{recursive:true,force:true}));
  const harness=join(temp,"check.ps1");
  writeFileSync(harness, String.raw`
param($Helper)
$ErrorActionPreference = "Stop"
. $Helper
$profileRoot = Join-Path $PSScriptRoot 'example profile'
New-UpgradeSample $profileRoot
Assert-UpgradeSample $profileRoot
$file = Join-Path $profileRoot 'pending-uninstall-reviews.v1.json'
$previous = Get-Content $file -Raw | ConvertFrom-Json
if ($previous.sequence -ne 1 -or $previous.rows[0].name -cne 'Remova upgrade sample') { throw 'Invalid sample' }
foreach ($change in 'overwrite','edit','missing') {
    if ($change -eq 'edit') { [IO.File]::AppendAllText($file,' ') }
    if ($change -eq 'missing') { Remove-Item -LiteralPath $file }
    $caught=$false
    try {
        if ($change -eq 'overwrite') { New-UpgradeSample $profileRoot }
        else { Assert-UpgradeSample $profileRoot }
    } catch { $caught=$true }
    if (!$caught) { throw "Accepted $change" }
}
`);
  const result=spawnSync("pwsh",["-NoProfile","-NonInteractive","-File",harness,
    join(root,"scripts/acceptance/installed-channel.ps1")],{encoding:"utf8"});
  assert.equal(result.status,0,result.stdout+result.stderr);
  const read=file=>readFileSync(join(root,"scripts",file),"utf8");
  const parent=read("test-installed-channel-ci.ps1");
  const worker=read("test-installed-channel-user.ps1");
  assert.match(parent,/Invoke-UserCheck 'msiCandidate'[\s\S]+Reset-TestMsi[\s\S]+Install-SourceMsi \$previous[\s\S]+Invoke-UserCheck 'msiRollback'/);
  assert.match(worker,/Test-MachineNavigation .* -CheckReminder/);
  assert.match(worker,/Assert-UpgradeSample/);
  assert.match(worker,/Assert-PortableSnapshot/);
  assert.match(worker,/uninstall\.exe/);
});
