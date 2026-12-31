import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const source = fileURLToPath(new URL("../acceptance/", import.meta.url));
const thresholds = fileURLToPath(new URL("../../benchmarks/performance-thresholds.md", import.meta.url));
const commit = "a".repeat(40);
const exeSha = "b".repeat(64);
const sha = (data) => createHash("sha256").update(data).digest("hex");
const hasPwsh = spawnSync("pwsh", ["-NoProfile", "-Command", "$PSVersionTable.PSVersion.Major"]).status === 0;
const run = (script, args, env = {}) =>
  spawnSync("pwsh", ["-NoProfile", "-NonInteractive", "-File", script, ...args], {
    encoding: "utf8", timeout: 30000, env: { ...process.env, ...env },
  });
const resultText = (result) => result.stdout + result.stderr + (result.error?.message ?? "");
const readJson = (file) => JSON.parse(readFileSync(file, "utf8").replace(/^\uFEFF/, ""));

function fixture(t) {
  const base = realpathSync(tmpdir());
  const root = mkdtempSync(join(base, "remova-acceptance-"));
  t.after(() => {
    assert.equal(dirname(realpathSync(root)), base);
    rmSync(root, { recursive: true, force: true });
  });
  return root;
}

function mockRunner(root, script, functions) {
  const target = join(root, script);
  copyFileSync(join(source, script), target);
  copyFileSync(join(source, "installed-channel.ps1"), join(root, "installed-channel.ps1"));
  writeFileSync(join(root, "acceptance-common.ps1"),
    readFileSync(join(source, "acceptance-common.ps1"), "utf8") + "\n" + functions);
  return target;
}

test("secondary logon restores the token owner's profile before setup", { skip: !hasPwsh || process.platform !== "win32" }, t => {
  const root = fixture(t);
  const script = join(root, "check-profile.ps1");
  writeFileSync(script, [
    "param($Helper, $OtherProfile)",
    "$ErrorActionPreference = 'Stop'",
    ". $Helper",
    "$env:USERPROFILE = $env:LOCALAPPDATA = $env:APPDATA = $OtherProfile",
    "$env:HOMEDRIVE = $env:HOMEPATH = ''",
    "Initialize-TestUserEnvironment",
    "ConvertTo-Json @($env:USERPROFILE, $env:LOCALAPPDATA, $env:APPDATA, ($env:HOMEDRIVE + $env:HOMEPATH))",
  ].join("\n"));
  const result = run(script, [join(source, "..", "test-machine-navigation.ps1"), join(root, "other-account")]);
  assert.equal(result.status, 0, resultText(result));
  const profile = realpathSync(process.env.USERPROFILE);
  assert.deepEqual(JSON.parse(result.stdout), [profile, join(profile, "AppData", "Local"), join(profile, "AppData", "Roaming"), profile]);
});

test("dist smoke checks the JavaScript and CSS linked by the entry document", { skip: !hasPwsh }, t => {
  const root = fixture(t);
  const scripts = join(root, "scripts");
  const assets = join(root, "dist", "assets");
  mkdirSync(scripts);
  mkdirSync(assets, { recursive: true });
  const smoke = join(scripts, "smoke-dist.ps1");
  copyFileSync(join(source, "..", "smoke-dist.ps1"), smoke);
  writeFileSync(join(assets, "index-stale.js"), "");
  writeFileSync(join(assets, "current.js"), "");
  writeFileSync(join(assets, "current.css"), "");
  const manifestDir = join(root, "dist", ".vite");
  mkdirSync(manifestDir);
  const manifest = {
    "index.html": { file: "assets/current.js", isEntry: true, dynamicImports: ["panel"] },
    panel: { file: "assets/panel.js", css: ["assets/panel.css"] },
  };
  writeFileSync(join(manifestDir, "manifest.json"), JSON.stringify(manifest));
  for (const name of ["panel.js", "panel.css"]) writeFileSync(join(assets, name), "");
  for (const [script, css, status] of [["current.js", "current.css", 0], ["missing.js", "current.css", 1], ["current.js", "missing.css", 1]]) {
    writeFileSync(join(root, "dist", "index.html"),
      `<script type="module" src="/assets/${script}"></script><link rel="stylesheet" href="./assets/${css}">`);
    const result = run(smoke, []);
    assert.equal(result.status, status, resultText(result));
  }
  writeFileSync(join(root, "dist", "index.html"), '<script type="module" src="/assets/current.js"></script>');
  for (const name of ["panel.js", "panel.css"]) {
    rmSync(join(assets, name));
    assert.equal(run(smoke, []).status, 1);
    writeFileSync(join(assets, name), "");
  }
  delete manifest.panel;
  writeFileSync(join(manifestDir, "manifest.json"), JSON.stringify(manifest));
  assert.equal(run(smoke, []).status, 1);
});

const fakeWindows = String.raw`
function Confirm-AcceptanceVm { 'Fixture virtual machine' }
function Test-AcceptanceElevated { $env:TEST_ACCEPTANCE_ELEVATED -eq '1' }
function Get-AcceptanceWindows { @{family='windows-11';version='10.0.26200';architecture='x64'} }
function Get-AcceptanceWebViewVersion { '143.0.1.1' }
`;

test("acceptance records a passing bundle and rejects missing, changed, skipped or unevidenced scenarios", { skip: !hasPwsh }, (t) => {
  const root = fixture(t);
  const script = mockRunner(root, "run-acceptance.ps1", fakeWindows + String.raw`
function Read-Host([string]$Prompt) {
    switch -Regex ($Prompt) {
        'full path of the (nsis|msi|portable) executable' { "C:\fixture\$($Matches[1])\remova.exe"; break }
        'Observed' { if ($env:TEST_ACCEPTANCE_SKIP) { 'skip' } else { 'PASS' }; break }
        'Describe' { 'Observed the expected result with a disposable fixture'; break }
        'Path to' { $env:TEST_ACCEPTANCE_EVIDENCE; break }
        default { throw "Unexpected prompt: $Prompt" }
    }
}
function Get-AcceptanceLaunchObservation($Path, $Version, $ExpectedSha256) {
    if ($env:TEST_ACCEPTANCE_UNREADY) { throw 'The process did not show both enabled navigation buttons for its version.' }
    @{ path = $Path; version = $Version; sha256 = $ExpectedSha256; pid = 4321; uia_ready = $true }
}
`);
  const artifacts = join(root, "artifacts");
  mkdirSync(artifacts);
  const names = ["Remova_1.4.1_x64-setup.exe", "Remova_1.4.1_x64_zh-CN.msi", "Remova_1.4.1_x64-portable.zip"];
  const makePackages = (mode) => {
    for (const name of names) writeFileSync(join(artifacts, name), name);
    if (mode === "missing") rmSync(join(artifacts, names[0]));
    if (mode === "wrong") writeFileSync(join(artifacts, names[0]), "other candidate");
  };
  writeFileSync(join(artifacts, "SBOM.cdx.json"), "{}");
  writeFileSync(join(artifacts, "SHA256SUMS.txt"), names.map((name) => sha(name) + "  " + name).join("\n"));
  const channels = ["nsis", "msi", "portable"];
  const reference = join(root, "package-exe-reference.json");
  writeFileSync(reference, JSON.stringify(Object.fromEntries(channels.map((channel, index) => [channel, {
    package_sha256: sha(names[index]), executable_sha256: sha(channel),
  }]))));
  const evidence = join(root, "evidence.txt");
  writeFileSync(evidence, "Fixture observation");
  for (const mode of ["client", "elevated", "missing", "wrong", "skip", "no-evidence", "no-ui"]) {
    makePackages(mode);
    const out = join(root, mode);
    const suite = mode === "elevated" ? mode : "client";
    const result = run(script, ["-Suite", suite, "-Artifacts", artifacts, "-Out", out,
      "-CandidateCommit", commit, "-CandidateVersion", "1.4.1", "-PackageExeReference", reference], {
      TEST_ACCEPTANCE_ELEVATED: suite === "elevated" ? "1" : "",
      TEST_ACCEPTANCE_SKIP: mode === "skip" ? "1" : "",
      TEST_ACCEPTANCE_EVIDENCE: mode === "no-evidence" ? "" : evidence,
      TEST_ACCEPTANCE_UNREADY: mode === "no-ui" ? "1" : "",
    });
    const passed = mode === "client" || mode === "elevated";
    assert.equal(result.status, passed ? 0 : 1, mode + "\n" + resultText(result));
    const report = readJson(join(out, readdirSync(out)[0], "acceptance-summary.json"));
    assert.equal(report.passed, passed);
    assert.equal(report.candidate_commit, commit);
    assert.equal(report.schema_version, 2);
    if (mode === "no-ui") assert.match(report.error, /both enabled navigation buttons for its version/);
    if (passed) {
      assert.equal(report.checks.length, suite === "client" ? 35 : 24);
      assert.equal(report.artifacts.nsis.sha256, sha(names[0]));
      assert.deepEqual(Object.keys(report.executables), channels);
      for (const channel of channels) assert.deepEqual(report.executables[channel], {
        path: `C:\\fixture\\${channel}\\remova.exe`, version: "1.4.1", sha256: sha(channel), pid: 4321, uia_ready: true,
      });
      assert.equal(report.checks.find(({ id }) => id === "nsis-first-launch").evidence.sha256, sha("Fixture observation"));
    }
  }
});

test("the matrix verifies the installed program and always records a failed step", { skip: !hasPwsh }, (t) => {
  const root = fixture(t);
  const script = join(source, "run-install-matrix.ps1");
  const probe = join(root, "install-probe.ps1");
  writeFileSync(probe, String.raw`
param([string]$Source)
$ErrorActionPreference = 'Stop'
$ast = [Management.Automation.Language.Parser]::ParseFile($Source, [ref]$null, [ref]$null)
$fn = $ast.Find({param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Assert-MatrixInstall'}, $true)
. ([scriptblock]::Create($fn.Extent.Text))
. (Join-Path (Split-Path $Source) 'installed-channel.ps1')
$uninstallKey = 'mock'
$location = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
$location = [IO.Path]::TrimEndingDirectorySeparator($location)
function Get-ItemProperty { @{DisplayVersion='1.4.1';InstallLocation=$location} }
function Get-Item { if ($fault -ne 'missing-exe') { @{VersionInfo=@{ProductVersion=$mockProductVersion}} } }
function Get-FileHash { @{Hash=$observedSha} }
function Test-MatrixAppLaunch { $fault -ne 'no-start' }
function Start-Process($FilePath,$ArgumentList) {
    if ($ArgumentList -ne '--check-update-channel' -or $observedSha -ne 'expected') { throw 'unexpected probe' }
    $status = if ($fault -eq 'wrong-channel') { 41 } elseif ($UpdateMode -eq 'manual') { 43 } else { 40 }
    $p = [pscustomobject]@{ ExitCode = $status }
    $p | Add-Member ScriptMethod WaitForExit { $fault -ne 'timeout' -or $script:stopped }
    $p | Add-Member ScriptMethod Kill { $script:stopped = $true }
    $p | Add-Member ScriptMethod Dispose { }
    $p
}
function Assert-MatrixResult($Step, $Condition, $Detail) { if (-not $Condition) { throw $Step } }
foreach ($fault in @('wrong-version','missing-exe','wrong-hash','no-start','wrong-channel','timeout','manual','healthy')) {
    $UpdateMode = if ($fault -eq 'manual') { 'manual' } else { 'signed' }
    $script:stopped = $false
    $mockProductVersion = if ($fault -eq 'wrong-version') { '1.4.0' } else { '1.4.1' }
    $observedSha = if ($fault -eq 'wrong-hash') { 'wrong' } else { 'expected' }
    $failed = ''
    try { Assert-MatrixInstall 'upgrade' $location '1.4.1' 'expected' } catch { $failed = $_.Exception.Message }
    $expected = switch ($fault) {
        'wrong-version' { 'upgrade-version' }
        'missing-exe' { 'upgrade-version' }
        'wrong-hash' { 'upgrade-exe-sha256' }
        'no-start' { 'upgrade-launches' }
        'wrong-channel' { 'upgrade-update-channel' }
        'manual' { '' }
        'timeout' { 'Installed channel check timed out.' }
        'healthy' { '' }
    }
    if ($script:stopped -ne ($fault -eq 'timeout')) { throw "Unexpected process cleanup for $fault" }
    if ($failed -ne $expected) { throw "$fault expected '$expected', got '$failed'" }
}
`);
  const result = run(probe, [script]);
  assert.equal(result.status, 0, resultText(result));

  const fake = mockRunner(root, "run-install-matrix.ps1", fakeWindows + String.raw`
function Get-Process { }
function Start-Process { @{ExitCode=17} }
`);
  const files = ["old.exe", "candidate.exe", "ai-config.json", "history.jsonl"].map((name) => join(root, name));
  for (const file of files) writeFileSync(file, "fixture");
  const out = join(root, "out");
  // Pass an array through a PowerShell invocation so -FixtureFiles remains two values.
  const wrapper = join(root, "matrix-main-probe.ps1");
  writeFileSync(wrapper, String.raw`
param([string]$Script,[string]$Root,[string]$Digest)
& $Script -Installer140 (Join-Path $Root 'old.exe') -CandidateInstaller (Join-Path $Root 'candidate.exe') -CandidateVersion '1.5.0' -InstallDir (Join-Path $Root 'install') -CandidateExeSha256 $Digest -Out (Join-Path $Root 'out') -FixtureFiles @((Join-Path $Root 'ai-config.json'),(Join-Path $Root 'history.jsonl')) -ConfirmReplaceInstalledApp
exit $LASTEXITCODE
`);
  const failed = run(wrapper, [fake, root, exeSha], { TEST_ACCEPTANCE_ELEVATED: "" });
  assert.equal(failed.status, 1, resultText(failed));
  const summary = readJson(join(out, "install-matrix.json"));
  assert.equal(summary.passed, false);
  assert.equal(summary.candidate_version, "1.5.0");
  assert.equal(summary.snapshot_rollback_required, true);
  assert.deepEqual(summary.steps.map(({ step, ok }) => [step, ok]),
    [["preflight", true], ["install-1.4.0", false], ["matrix-stopped", false]]);
});

test("the install matrix runs the selected previous release and rejects an incorrect upgrade", { skip: !hasPwsh }, (t) => {
  const root = fixture(t);
  const fake = mockRunner(root, "run-install-matrix.ps1", fakeWindows + String.raw`
$script:installed = $false
function Get-Process { }
function Start-Process($FilePath, $ArgumentList) {
    if ($ArgumentList -eq '--check-update-channel') {
        $p = [pscustomobject]@{ ExitCode = 40 }
        $p | Add-Member ScriptMethod WaitForExit { $true }
        $p | Add-Member ScriptMethod Dispose { }
        return $p
    }
    $script:installed = -not $FilePath.EndsWith('uninstall.exe')
    if (!$script:installed -and $env:TEST_CHANGED_HISTORY) {
        Set-Content -LiteralPath $FixtureFiles[1] -Value 'changed during uninstall'
    }
    if ($FilePath.EndsWith('old.exe')) { $script:installedVersion = '1.5.0' }
    if ($FilePath.EndsWith('candidate.exe')) {
        $script:installedVersion = if ($env:TEST_WRONG_UPGRADE) { '1.5.0' } else { '1.5.1' }
    }
    @{ ExitCode = 0; Id = 1234 }
}
function Wait-RemovaUiReady { $true }
function Close-RemovaTestProcess { }
function Get-ItemProperty { @{ DisplayVersion=$script:installedVersion; InstallLocation=$InstallDir; DisplayName='Remova' } }
function Get-Item([string]$LiteralPath) {
    if ($LiteralPath.EndsWith('remova.exe')) { @{VersionInfo=@{ProductVersion=$script:installedVersion}} }
    else { Microsoft.PowerShell.Management\Get-Item -LiteralPath $LiteralPath }
}
function Get-FileHash([string]$LiteralPath) {
    if ($LiteralPath.EndsWith('remova.exe')) { @{Hash=$CandidateExeSha256} }
    else { Microsoft.PowerShell.Utility\Get-FileHash -LiteralPath $LiteralPath }
}
function Test-Path([string]$LiteralPath) {
    if ($LiteralPath.StartsWith('HKCU:')) { $script:installed }
    else { Microsoft.PowerShell.Management\Test-Path -LiteralPath $LiteralPath }
}
function Get-ChildItem([string]$Path,[string]$LiteralPath) {
    if ($Path.StartsWith('HKCU:')) { @{PSPath='fixture-key'} }
    elseif (Microsoft.PowerShell.Management\Test-Path -LiteralPath $LiteralPath) { Microsoft.PowerShell.Management\Get-ChildItem -LiteralPath $LiteralPath }
}
`);
  for (const name of ["old.exe", "candidate.exe", "ai-config.json", "history.jsonl"]) writeFileSync(join(root, name), "fixture");
  const wrapper = join(root, "matrix-version-probe.ps1");
  writeFileSync(wrapper, String.raw`
param($Script,$Root,$Digest,$Out)
& $Script -PreviousInstaller (Join-Path $Root 'old.exe') -PreviousVersion '1.5.0' -CandidateInstaller (Join-Path $Root 'candidate.exe') -CandidateVersion '1.5.1' -InstallDir (Join-Path $Root 'install') -CandidateExeSha256 $Digest -Out $Out -FixtureFiles @((Join-Path $Root 'ai-config.json'),(Join-Path $Root 'history.jsonl')) -ConfirmReplaceInstalledApp
exit $LASTEXITCODE
`);
  for (const scenario of ["good-upgrade", "wrong-upgrade", "changed-history"]) {
    const out = join(root, scenario);
    const pass = scenario === "good-upgrade";
    const result = run(wrapper, [fake, root, exeSha, out], {
      TEST_ACCEPTANCE_ELEVATED: "", TEST_WRONG_UPGRADE: scenario === "wrong-upgrade" ? "1" : "",
      TEST_CHANGED_HISTORY: scenario === "changed-history" ? "1" : "",
    });
    assert.equal(result.status, pass ? 0 : 1, resultText(result));
    const summary = readJson(join(out, "install-matrix.json"));
    assert.equal(summary.previous_version, "1.5.0");
    assert.equal(summary.candidate_version, "1.5.1");
    assert.equal(summary.passed, pass);
    if (scenario === "changed-history") assert.match(summary.error, /uninstall-keeps-fixture failed/);
    else if (!pass) assert.match(summary.error, /upgrade-1\.5\.1-version failed/);
    else for (const name of ["install-1.5.0", "upgrade-1.5.1", "upgrade-1.5.1-update-channel", "rollback-1.5.0", "reinstall-1.5.1", "reinstall-1.5.1-update-channel", "uninstall-1.5.1"]) {
      assert(summary.steps.some(({ step, ok }) => step === name && ok));
    }
  }
});

test("the performance gate requires six limits, matching identities and three real readiness samples", { skip: !hasPwsh }, (t) => {
  const root = fixture(t);
  const startupFile = join(root, "startup.json");
  const componentsFile = join(root, "components.json");
  const limitFile = join(root, "thresholds.md");
  const thresholdText = readFileSync(thresholds, "utf8");
  const environment = { machine_sha256: "e".repeat(64), os_version: "10.0.26200", architecture: "x64", webview2_version: "143.0.1.1", elevated: false };
  const common = { schema_version: 1, candidate_commit: commit, sha256: exeSha, environment, thresholds_sha256: sha(thresholdText) };
  const startup = { ...common, kind: "remova-startup", measurement_mode: "cold", runs: [1, 2, 3].map((run) => ({
    run, boot_sha256: String(run).repeat(64), ready_observed: true, startup_ms: 100, working_set_mb: 10,
  })) };
  const components = {
    ...common, kind: "remova-components", fixture: { walk_entries: 4040, analyze_files: 200, backup_bytes: 1073741824 },
    metrics: { walk_worst_ms: 10, analyze_worst_ms: 10, cancel_worst_ms: 10, backup_ms: 10 },
  };
  const variants = [
    ["complete", 0, () => {}],
    ["over-limit", 1, (s, c) => { c.metrics.backup_ms = 60001; }],
    ["cold-startup-over-limit", 1, (s) => { s.runs[0].startup_ms = 3038.4494; }],
    ["warm-startup", 2, (s) => { s.measurement_mode = "warm"; }],
    ["same-boot", 2, (s) => { s.runs[1].boot_sha256 = s.runs[0].boot_sha256; }],
    ["empty-startup", 2, (s) => { s.runs = []; }],
    ["false-ready", 2, (s) => { s.runs[0].ready_observed = false; }],
    ["bogus-ready", 2, (s) => { s.runs[0].ready_observed = "false"; }],
    ["missing-startup", 2, (s) => { delete s.runs[0].startup_ms; }],
    ["missing-component", 2, (s, c) => { c.metrics.backup_ms = null; }],
    ["different-commit", 2, (s, c) => { c.candidate_commit = "f".repeat(40); }],
    ["different-exe", 2, (s, c) => { c.sha256 = "f".repeat(64); }],
    ["different-machine", 2, (s, c) => { c.environment.machine_sha256 = "f".repeat(64); }],
    ["different-elevation", 2, (s, c) => { c.environment.elevated = true; }],
    ["missing-elevation", 2, (s) => { delete s.environment.elevated; }],
    ["elevation-must-be-boolean", 2, (s, c) => { c.environment.elevated = "false"; }],
    ["both-elevated", 0, (s, c) => { s.environment.elevated = c.environment.elevated = true; }],
    ["empty-limits", 2, () => ""],
    ["duplicate-limit", 2, () => thresholdText + "\n| Duplicate | backup_ms | 60000 |\n"],
  ];
  for (const [label, code, change] of variants) {
    const s = structuredClone(startup);
    const c = structuredClone(components);
    const text = change(s, c) ?? thresholdText;
    writeFileSync(startupFile, JSON.stringify(s));
    writeFileSync(componentsFile, JSON.stringify(c));
    writeFileSync(limitFile, text);
    const result = run(join(source, "measure-components.ps1"), [
      "-Startup", startupFile, "-Components", componentsFile, "-Thresholds", limitFile,
      "-CandidateCommit", commit, "-CandidateExeSha256", exeSha, "-AllowPartial",
    ]);
    assert.equal(result.status, code, label + "\n" + resultText(result));
  }
});
