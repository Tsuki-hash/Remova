# Build the locked Windows bundle and record the tools and source inputs.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$EvidenceFile)

$ErrorActionPreference = 'Stop'
$evidence = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($EvidenceFile)
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
. (Join-Path $PSScriptRoot 'candidate-checkout.ps1')

function Invoke-BuildTool([string]$Tool, [string[]]$Arguments) {
    $result = & $Tool @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Tool exited $LASTEXITCODE." }
    $result
}

Push-Location $root
try {
    $commit = Invoke-BuildTool git @('rev-parse', 'HEAD')
    Assert-CandidateCheckout
    $inputs = [ordered]@{}
    foreach ($file in 'package-lock.json', 'src-tauri/Cargo.lock', 'src-tauri/tauri.conf.json', 'src-tauri/build.rs',
        'src-tauri/windows/installer.nsi', 'src-tauri/windows/installer-hooks.nsh', 'src-tauri/windows/installer.wxs', 'src-tauri/windows/install_guard.rs') {
        $inputs[$file] = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    & (Join-Path $PSScriptRoot 'check-windows-build-tools.ps1')
    $tools = [ordered]@{
        windows = [Environment]::OSVersion.VersionString
        runner_os = $env:RUNNER_OS
        runner_arch = $env:RUNNER_ARCH
        runner_image = $env:ImageOS
        runner_image_version = $env:ImageVersion
        node = Invoke-BuildTool node @('--version')
        npm = Invoke-BuildTool npm @('--version')
        rustc = @(Invoke-BuildTool rustc @('-Vv'))
        cargo = Invoke-BuildTool cargo @('--version')
        tauri = Invoke-BuildTool npm @('exec', '--offline', '--', 'tauri', '--version')
    }
    Invoke-BuildTool npm @('exec', '--offline', '--', 'tauri', 'build', '--', '--locked')
    Assert-CandidateCheckout
    # A shared checkout can be switched to another clean commit while the build
    # runs; the input digests above would not notice a commit that only
    # changed ordinary sources. Re-read HEAD before anything is recorded, so the
    # evidence can never describe the build of a different commit.
    $headAfter = Invoke-BuildTool git @('rev-parse', 'HEAD')
    if ($headAfter -ine $commit) {
        throw "The checkout moved to $headAfter while building $commit. Build from an isolated worktree and record that commit."
    }
    foreach ($file in $inputs.Keys) {
        if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ine $inputs[$file]) {
            throw "The build changed $file. Updated inputs must be committed before packaging."
        }
    }
    $tauriTools = Join-Path $env:LOCALAPPDATA 'tauri'
    $tools.nsis = Invoke-BuildTool (Join-Path $tauriTools 'NSIS/makensis.exe') @('/VERSION')
    $tools.wix = [ordered]@{}
    foreach ($exe in 'candle.exe', 'light.exe') {
        $tools.wix[$exe] = (Get-Item -LiteralPath (Join-Path $tauriTools "WixTools314/$exe")).VersionInfo.FileVersion
    }
    $version = (Get-Content -Raw -LiteralPath 'src-tauri/tauri.conf.json' | ConvertFrom-Json).version
    $outputs = [ordered]@{}
    foreach ($name in "remova.exe", "bundle/nsis/Remova_${version}_x64-setup.exe", "bundle/msi/Remova_${version}_x64_zh-CN.msi") {
        $file = Join-Path 'src-tauri/target/release' $name
        $outputs[$name] = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    # One more read right before the record is written: the tool probes above
    # are the last chance for a concurrent switch to slip in.
    if ((Invoke-BuildTool git @('rev-parse', 'HEAD')) -ine $commit) {
        throw "The checkout moved away from $commit before the build record was written."
    }
    [ordered]@{ schema_version = 2; commit = $commit; tools = $tools; inputs_sha256 = $inputs; outputs_sha256 = $outputs } |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $evidence -Encoding utf8
    Write-Host "Wrote build inputs and tool versions to $evidence."
} finally { Pop-Location }
