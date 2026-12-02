# Exercise the rendered installer with isolated product and registry names.
[CmdletBinding()]
param(
    [string]$MakeNsis = (Join-Path $env:LOCALAPPDATA 'tauri/NSIS/makensis.exe'),
    [string]$TemplateDirectory = (Join-Path $PSScriptRoot '../src-tauri/target/release/nsis/x64'),
    [ValidateSet('Standard', 'Elevated')][string]$ExpectedToken,
    [switch]$VerifyElevation,
    [string]$UpdaterProbe,
    [string]$NodeExecutable,
    [string]$PrepareUpdaterAssetsIn,
    [string]$UpdaterAssets,
    [string]$MachineFixture
)

$ErrorActionPreference = 'Stop'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$elevated = [Security.Principal.WindowsPrincipal]::new($identity).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if ($ExpectedToken -and ($elevated -ne ($ExpectedToken -eq 'Elevated'))) {
    throw "NSIS fixture expected a $ExpectedToken Windows token."
}
if ($UpdaterProbe -and ($elevated -or $VerifyElevation)) {
    throw 'Run the updater fixture with a normal Windows token.'
}
if (($PrepareUpdaterAssetsIn -and ($UpdaterProbe -or $UpdaterAssets)) -or ($UpdaterAssets -and !$UpdaterProbe)) {
    throw 'Prepare updater assets separately from running the updater probe.'
}
$source = (Resolve-Path -LiteralPath $TemplateDirectory).Path
$template = Get-Content -Raw -LiteralPath (Join-Path $source 'installer.nsi')
$uninstall = $template.IndexOf('Section Uninstall', [StringComparison]::Ordinal)
if ($uninstall -lt 0) { throw 'Missing rendered uninstaller section.' }
$uninstallSection = $template.Substring($uninstall)
$runningCheck = $uninstallSection.IndexOf('!insertmacro CheckIfAppIsRunning ', [StringComparison]::Ordinal)
$removeMarker = $uninstallSection.IndexOf('!insertmacro NSIS_HOOK_PREUNINSTALL', [StringComparison]::Ordinal)
if ($runningCheck -lt 0 -or $removeMarker -lt 0 -or $removeMarker -le $runningCheck) {
    throw 'The uninstaller must finish the running-app confirmation before removing the channel marker.'
}
$MakeNsis = (Resolve-Path -LiteralPath $MakeNsis).Path

function Invoke-Setup([string]$Exe, [string]$Arguments, [int]$Expected = 0) {
    $process = Start-Process -FilePath $Exe -ArgumentList $Arguments -Wait -PassThru -WindowStyle Hidden
    try {
        if ($process.ExitCode -ne $Expected) {
            throw "$([IO.Path]::GetFileName($Exe)) $Arguments exited $($process.ExitCode), expected $Expected."
        }
    } finally { $process.Dispose() }
}

$parent = (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).Path
$labName = 'RemovaSetupFixture-' + [guid]::NewGuid().ToString('N')
$product = if ($UpdaterAssets) {
    $UpdaterAssets = (Resolve-Path -LiteralPath $UpdaterAssets).Path
    Split-Path -Leaf $UpdaterAssets
} else {
    $labName
}
if ($product -cnotmatch '^RemovaSetupFixture-[a-f0-9]{32}$') { throw 'Invalid updater fixture identity.' }
$lab = (New-Item -ItemType Directory -Path (Join-Path $parent $labName)).FullName
$payload = Join-Path $lab 'remova.exe'
$install = Join-Path $lab 'custom install'
$uninstaller = Join-Path $install 'uninstall.exe'
$binary = Join-Path $install 'remova.exe'
$sentinel = Join-Path $lab 'keep.txt'
$marker = Join-Path $lab 'unexpected-child.txt'
$alias = Join-Path $lab 'directory alias'
$vendorKey = "HKCU:\Software\$product"
$appKey = Join-Path $vendorKey $product
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$product"

function Build-Setup([string]$FileName, [string]$Version, [switch]$PrepareUninstaller, [switch]$ProbeRunningCancel) {
    $exe = Join-Path $lab $FileName
    $defines = @{
        PRODUCTNAME = $product; MANUFACTURER = $product; BUNDLEID = $product; STARTMENUFOLDER = $product
        OUTFILE = $exe; VERSION = $Version; VERSIONWITHBUILD = "$Version.0"
        MAINBINARYSRCPATH = $payload
        INSTALLWEBVIEW2MODE = 'skip'; DISPLAYLANGUAGESELECTOR = 'false'
    }
    $script = $template
    if ($ProbeRunningCancel) {
        # Keep Restart Manager detection and the real cancel branch. Select
        # Cancel at the message box decision point on the headless runner.
        $utils = Get-Content -LiteralPath (Join-Path $source 'utils.nsh') -Raw
        $before = '        IfSilent kill_${UniqueID} 0'
        if (!$utils.Contains($before)) { throw 'Running-app probe cannot find the cancel decision.' }
        $probe = @'
        ${GetOptions} $CMDLINE "/CANCELRUNNINGPROBE" $9
        ${IfNot} ${Errors}
          SetErrorLevel 7
          Goto cancel_${UniqueID}
        ${EndIf}
'@
        $probeUtils = Join-Path $lab 'running-probe-utils.nsh'
        $utils.Replace($before, $probe + "`n" + $before) | Set-Content -LiteralPath $probeUtils -Encoding utf8BOM
        $script = $script.Replace('!include "utils.nsh"', ('!include "{0}"' -f $probeUtils))
    }
    foreach ($name in $defines.Keys) {
        $pattern = [regex]::new('(?m)^!define ' + $name + ' "[^"\r\n]*"(?=\r?$)')
        if ($pattern.Matches($script).Count -ne 1) { throw "Missing or repeated NSIS define: $name" }
        $script = $pattern.Replace($script, [System.Text.RegularExpressions.MatchEvaluator]{
            param($match)
            '!define ' + $name + ' "' + $defines[$name] + '"'
        })
    }
    if ($script -notmatch '(?m)^!define INSTALLMODE "currentUser"\r?$' -or
        $script -notmatch '(?m)^!define MAINBINARYNAME "remova"\r?$' -or
        $script -match '(?im)^\s*(?:ReadRegStr|ReadRegExpandStr)\s+[^\r\n]+"MainBinaryName"') {
        throw 'Unexpected per-user NSIS package configuration.'
    }

    $init = [regex]::new('(?ms)^Function \.onInit\r?\n(.*?)^FunctionEnd')
    $original = $init.Match($script).Groups[1].Value
    $guard = '    !insertmacro RemovaRequireCurrentUserToken'
    if (!$original.Replace("`r", '').StartsWith(('  !if "${INSTALLMODE}" == "currentUser"' + "`n" + $guard))) {
        throw 'Expected the installer to check elevation before its other initialization.'
    }
    if ($PrepareUninstaller) {
        # Seed an uninstaller on elevated CI hosts. Its own initialization is unmodified.
        $updated = $original.Replace($guard, '')
    } else {
        # Exercise the real command builder without automating the interactive page.
        $probe = @'
  ${GetOptions} $CMDLINE "/MAINTPROBE" $0
  ${IfNot} ${Errors}
    !insertmacro RemovaPrepareUserUninstall
    ExecWait '$R1 /S _?=$4' $0
    IfErrors 0 +2
      StrCpy $0 2
    SetErrorLevel $0
    Quit
  ${EndIf}
'@
        $updated = $original.Replace('  !insertmacro SetContext', "  !insertmacro SetContext`n$probe")
        if ($updated -ceq $original) { throw 'Cannot insert the maintenance fixture.' }
    }
    $script = $init.Replace($script, [System.Text.RegularExpressions.MatchEvaluator]{
        param($match)
        "Function .onInit`n${updated}FunctionEnd"
    }, 1)
    $scriptPath = Join-Path $lab "$FileName.nsi"
    $script | Set-Content -LiteralPath $scriptPath -Encoding utf8BOM
    & $MakeNsis /V2 $scriptPath | Out-Host
    if ($LASTEXITCODE) { throw "Could not compile $FileName." }
    return $exe
}

function Assert-UserRemoved([int]$TimeoutMs = 15000) {
    $deadline = [Diagnostics.Stopwatch]::StartNew()
    do {
        $remains = (Test-Path -LiteralPath $binary) -or (Test-Path -LiteralPath (Join-Path $install '.remova-install-channel')) -or
            (Test-Path -LiteralPath $uninstallKey)
        if ($remains -and $TimeoutMs -gt 0) { Start-Sleep -Milliseconds 150 }
    } while ($remains -and $deadline.ElapsedMilliseconds -lt $TimeoutMs)
    if ($remains -and $TimeoutMs -gt 0) { throw 'User uninstall left its executable, channel marker or registration behind.' }
}

function Assert-Installed([string]$Version) {
    if ((Get-ItemProperty -LiteralPath $uninstallKey).DisplayVersion -cne $Version -or
        !(Test-Path -LiteralPath $binary -PathType Leaf) -or
        !(Test-Path -LiteralPath $uninstaller -PathType Leaf) -or
        (Get-Content -Raw -LiteralPath $sentinel) -cne 'keep') {
        throw "Expected version $Version at the original directory, with the unrelated file intact."
    }
}

function New-UpdaterAssets([string]$Node, [string]$CurrentVersion, [string]$NextVersion) {
    $signer = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../node_modules/@tauri-apps/cli/tauri.js')).Path
    $null = Build-Setup 'updater-seed.exe' $CurrentVersion
    [IO.File]::WriteAllText($payload, 'upgraded fixture')
    $next = Build-Setup 'asset.exe' $NextVersion
    $key = Join-Path $lab 'fixture.key'
    $password = 'temporary-installer-fixture'
    $null = & $Node $signer signer generate --ci --password $password --write-keys $key 2>&1
    if ($LASTEXITCODE -ne 0) { throw "Could not generate a temporary updater key (exit $LASTEXITCODE)." }
    $null = & $Node $signer signer sign --private-key-path $key --password $password --app-version $NextVersion $next 2>&1
    if ($LASTEXITCODE -ne 0) { throw "Could not sign the updater fixture (exit $LASTEXITCODE)." }
}

function Test-Updater([string]$Probe, [string]$Node, [string]$CurrentVersion, [string]$NextVersion) {
    $parts = [Version]$CurrentVersion
    $prior = Join-Path $lab 'updater-seed.exe'
    $next = Join-Path $lab 'asset.exe'
    $publicKey = Join-Path $lab 'fixture.key.pub'
    Invoke-Setup $prior "/S /NS /D=$install"
    Assert-Installed $CurrentVersion

    if ($MachineFixture) {
        Set-Content (Join-Path $MachineFixture 'user-installed') $install
        $ready = Join-Path $MachineFixture 'machine-ready'
        $wait = [Diagnostics.Stopwatch]::StartNew()
        while (!(Test-Path -LiteralPath $ready) -and $wait.Elapsed.TotalSeconds -lt 120) {
            Start-Sleep -Milliseconds 200
        }
        if (!(Test-Path -LiteralPath $ready)) { throw 'Machine installation did not finish.' }
        $machineExe = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) "$product\remova.exe"
        $machineHash = (Get-FileHash -LiteralPath $machineExe).Hash
        . (Join-Path $PSScriptRoot 'acceptance/acceptance-common.ps1')
        $observed = Get-AcceptanceLaunchObservation $machineExe $currentVersion $machineHash.ToLowerInvariant() -ObserveToken
        if (!$observed.uia_ready -or $observed.elevated) { throw 'Second account did not render the installed application.' }
        Write-Host "Standard account observed installed Remova WebView2 navigation: $($observed.sha256)"
    }

    $web = @'
const http = require("node:http");
const fs = require("node:fs");
const assets = new Map([["/asset.exe", "asset.exe"], ["/modified.exe", "modified.exe"]]);
for (const outcome of ["equal", "reject", "mismatch", "install"]) {
  const manifest = "release-" + outcome + ".json";
  assets.set("/" + manifest, manifest);
}
const server = http.createServer((req, res) => {
  const file = assets.get(req.url);
  if (req.method !== "GET" || !file || !fs.existsSync(file)) return res.writeHead(404).end();
  res.setHeader("Content-Length", fs.statSync(file).size);
  fs.createReadStream(file).pipe(res);
});
server.listen(0, "127.0.0.1", () => fs.writeFileSync("port", String(server.address().port)));
'@
    Set-Content -LiteralPath (Join-Path $lab 'fixture.cjs') -Value $web -Encoding utf8NoBOM
    $server = Start-Process -FilePath $node -ArgumentList 'fixture.cjs' -WorkingDirectory $lab -WindowStyle Hidden -PassThru
    try {
        $portFile = Join-Path $lab 'port'
        $timer = [Diagnostics.Stopwatch]::StartNew()
        while (!(Test-Path -LiteralPath $portFile) -and !$server.HasExited -and $timer.Elapsed.TotalSeconds -lt 10) {
            Start-Sleep -Milliseconds 100
        }
        $port = [int](Get-Content -Raw -LiteralPath $portFile)
        $signature = (Get-Content -Raw -LiteralPath "$next.sig").Trim()
        $modified = Join-Path $lab 'modified.exe'
        Copy-Item -LiteralPath $next -Destination $modified
        [IO.File]::AppendAllText($modified, 'changed after signing')
        foreach ($case in @(
            @{ Outcome = 'equal'; Version = $currentVersion; Asset = 'asset.exe' },
            @{ Outcome = 'reject'; Version = $nextVersion; Asset = 'modified.exe' },
            @{ Outcome = 'mismatch'; Version = "$($parts.Major).$($parts.Minor).$($parts.Build + 2)"; Asset = 'asset.exe' },
            @{ Outcome = 'install'; Version = $nextVersion; Asset = 'asset.exe' }
        )) {
            @{ version = $case.Version; platforms = @{ 'windows-x86_64-nsis' = @{
                url = "http://127.0.0.1:${port}/$($case.Asset)"; signature = $signature
            } } } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $lab ("release-{0}.json" -f $case.Outcome)) -Encoding utf8NoBOM
            & $Probe $port $publicKey $case.Outcome
            if ($LASTEXITCODE -ne 0) { throw "Updater probe failed: $($case.Outcome) (exit $LASTEXITCODE)." }
            if ($case.Outcome -ne 'install') { Assert-Installed $currentVersion }
        }
        $timer.Restart()
        while ((Get-ItemProperty -LiteralPath $uninstallKey -ErrorAction SilentlyContinue).DisplayVersion -cne $nextVersion -and
            $timer.Elapsed.TotalSeconds -lt 30) {
            Start-Sleep -Milliseconds 200
        }
        Assert-Installed $nextVersion
        if ((Get-Content -Raw -LiteralPath $binary) -cne 'upgraded fixture') {
            throw 'Upgrade did not replace the installed program.'
        }
        if ($MachineFixture) {
            if ((Get-FileHash -LiteralPath $machineExe).Hash -cne $machineHash) { throw 'User update changed the machine binary.' }
            Set-Content (Join-Path $MachineFixture 'user-updated') $install
            $ready = Join-Path $MachineFixture 'machine-maintained'
            $wait = [Diagnostics.Stopwatch]::StartNew()
            while (!(Test-Path -LiteralPath $ready) -and $wait.Elapsed.TotalSeconds -lt 120) { Start-Sleep -Milliseconds 200 }
            if (!(Test-Path -LiteralPath $ready)) { throw 'Machine maintenance did not finish.' }
            Assert-Installed $nextVersion
            if ((Get-Content -Raw -LiteralPath $binary) -cne 'upgraded fixture') { throw 'Machine maintenance changed the user payload.' }
        }
        $detected = $false
        try { Assert-UserRemoved 0 } catch {
            if ($_.Exception.Message -notlike 'User uninstall left *') { throw }
            $detected = $true
        }
        if (!$detected) { throw 'Uninstall check accepted an installed user package.' }
        Invoke-Setup $uninstaller '/S'
        Assert-UserRemoved
        Write-Host "Updater fixture passed: $currentVersion to $nextVersion in the original directory; same, changed and mislabeled updates refused."
    } finally {
        if (!$server.HasExited) { $server.Kill() }
        $server.Dispose()
    }
}

try {
    foreach ($include in 'utils.nsh', 'FileAssociation.nsh', 'English.nsh', 'SimpChinese.nsh') {
        Copy-Item -LiteralPath (Join-Path $source $include) -Destination $lab
    }
    [IO.File]::WriteAllText($payload, 'NSIS maintenance fixture')
    [IO.File]::WriteAllText($sentinel, 'keep')
    if ($UpdaterProbe -or $PrepareUpdaterAssetsIn) {
        $node = if ($NodeExecutable) { (Resolve-Path -LiteralPath $NodeExecutable).Path } else { (Get-Command node.exe).Source }
        $null = & $node --version
        if ($LASTEXITCODE -ne 0) { throw "Could not start the fixture Node executable (exit $LASTEXITCODE)." }
        $currentVersion = (Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '../package.json') | ConvertFrom-Json).version
        $parts = [Version]$currentVersion
        $nextVersion = '{0}.{1}.{2}' -f $parts.Major, $parts.Minor, ($parts.Build + 1)
        $publicAssets = 'updater-seed.exe', 'asset.exe', 'asset.exe.sig', 'fixture.key.pub'
        if ($UpdaterAssets) {
            foreach ($name in $publicAssets) {
                Copy-Item -LiteralPath (Join-Path $UpdaterAssets $name) -Destination $lab
            }
        } else {
            New-UpdaterAssets $node $currentVersion $nextVersion
        }
        if ($PrepareUpdaterAssetsIn) {
            $output = (Resolve-Path -LiteralPath $PrepareUpdaterAssetsIn).Path
            $prepared = (New-Item -ItemType Directory -Path (Join-Path $output $product)).FullName
            foreach ($name in $publicAssets) {
                Copy-Item -LiteralPath (Join-Path $lab $name) -Destination $prepared
            }
            # Seed the build account's real registry and files on an elevated test host.
            $sameAccountSeed = Build-Setup 'same-account-seed.exe' $currentVersion -PrepareUninstaller
            Copy-Item -LiteralPath $sameAccountSeed -Destination $prepared
            $prepared
        } else {
            Test-Updater (Resolve-Path -LiteralPath $UpdaterProbe).Path $node $currentVersion $nextVersion
        }
        return
    }
    $current = Build-Setup 'current.exe' '1.4.1'
    if ($elevated) {
        Invoke-Setup $current "/S /NS /D=$install" 5
        if ((Test-Path -LiteralPath $install) -or (Test-Path -LiteralPath $vendorKey) -or
            (Test-Path -LiteralPath $uninstallKey)) {
            throw 'Elevated setup wrote installation state.'
        }
        $seed = Build-Setup 'seed.exe' '1.4.0' -PrepareUninstaller
        Invoke-Setup $seed "/S /NS /D=$install"
    } else {
        $prior = Build-Setup 'prior.exe' '1.4.0'
        Invoke-Setup $prior "/S /NS /D=$install"
    }
    Assert-Installed '1.4.0'

    $validCommand = '"{0}"' -f $uninstaller
    if ($elevated) {
        Set-ItemProperty -LiteralPath $uninstallKey -Name 'UninstallString' -Value "$validCommand /unexpected"
        Set-ItemProperty -LiteralPath $uninstallKey -Name 'MainBinaryName' -Value '..\keep.txt'
        Invoke-Setup $current '/S /NS' 5
        Invoke-Setup $current '/S /MAINTPROBE' 5
        Invoke-Setup $uninstaller "/S _?=$install" 5
        Assert-Installed '1.4.0'
        if ((Get-ItemProperty -LiteralPath $uninstallKey).UninstallString -cne "$validCommand /unexpected") {
            throw 'Elevated maintenance changed existing installation state.'
        }
        Write-Host 'NSIS fixture passed: elevated fresh setup, maintenance and uninstall refused'
    } else {
        $child = @'
Unicode true
Name "Alternate uninstaller fixture"
OutFile "${OUTPUT}"
RequestExecutionLevel user
SilentInstall silent
Section
  FileOpen $0 "${MARKER}" w
  FileWrite $0 "unexpected execution"
  FileClose $0
SectionEnd
'@
        $alternate = Join-Path $lab 'alternate.exe'
        $childScript = Join-Path $lab 'alternate.nsi'
        $child | Set-Content -LiteralPath $childScript -Encoding utf8
        & $MakeNsis /V2 "/DOUTPUT=$alternate" "/DMARKER=$marker" $childScript | Out-Host
        if ($LASTEXITCODE) { throw 'Could not compile alternate uninstaller.' }

        New-Item -ItemType Junction -Path $alias -Target $install | Out-Null
        $invalid = @(
            @{ Directory = $install; Command = ('"{0}"' -f $alternate) },
            @{ Directory = $install; Command = "$validCommand /unexpected" },
            @{ Directory = $alias; Command = ('"{0}\uninstall.exe"' -f $alias) },
            @{ Directory = "$install\..\custom install"; Command = ('"{0}\..\custom install\uninstall.exe"' -f $install) }
        )
        foreach ($case in $invalid) {
            Set-Item -LiteralPath $appKey -Value $case.Directory
            Set-ItemProperty -LiteralPath $uninstallKey -Name 'UninstallString' -Value $case.Command
            Invoke-Setup $current '/S /MAINTPROBE' 5
            Assert-Installed '1.4.0'
        }
        if (Test-Path -LiteralPath $marker) { throw 'An alternate command was executed.' }
        Set-Item -LiteralPath $appKey -Value $install
        Set-ItemProperty -LiteralPath $uninstallKey -Name 'UninstallString' -Value $validCommand
        Set-ItemProperty -LiteralPath $uninstallKey -Name 'MainBinaryName' -Value '..\keep.txt'
        Invoke-Setup $current '/S /NS /UPDATE'
        Assert-Installed '1.4.1'
        Invoke-Setup $current '/S /NS'
        Assert-Installed '1.4.1'
        Invoke-Setup $current '/S /MAINTPROBE'
        if ((Test-Path -LiteralPath $binary) -or (Test-Path -LiteralPath $uninstallKey)) {
            throw 'Validated maintenance did not uninstall the fixture.'
        }
        Invoke-Setup $current "/S /NS /D=$install"
        Invoke-Setup $uninstaller '/S'
        if ((Test-Path -LiteralPath $binary) -or (Test-Path -LiteralPath $uninstallKey) -or
            (Get-Content -Raw -LiteralPath $sentinel) -cne 'keep') {
            throw 'Uninstall did not preserve the unrelated file or left the fixture installed.'
        }
        Write-Host 'NSIS fixture passed: standard setup, upgrade, reinstall, validated maintenance and uninstall'
        Write-Host 'NSIS fixture passed: invalid paths and commands refused, unrelated file preserved'

        $runner = @'
Unicode true
Name "Running app fixture"
OutFile "${OUTPUT}"
RequestExecutionLevel user
SilentInstall silent
Section
  Sleep 30000
SectionEnd
'@
        $runnerScript = Join-Path $lab 'running-app.nsi'
        $runner | Set-Content -LiteralPath $runnerScript -Encoding utf8
        & $MakeNsis /V2 "/DOUTPUT=$payload" $runnerScript | Out-Host
        if ($LASTEXITCODE) { throw 'Could not build a running-app fixture.' }
        $probeSetup = Build-Setup 'cancel-running.exe' '1.4.1' -ProbeRunningCancel
        Invoke-Setup $probeSetup "/S /NS /D=$install"
        $channelMarker = Join-Path $install '.remova-install-channel'
        $before = Get-Content -LiteralPath $channelMarker -Raw
        $app = Start-Process -FilePath $binary -WindowStyle Hidden -PassThru
        try {
            Invoke-Setup $uninstaller "/S /CANCELRUNNINGPROBE _?=$install" 7
            Assert-Installed '1.4.1'
            if ((Get-Content -LiteralPath $channelMarker -Raw) -cne $before -or $app.HasExited) {
                throw 'Canceling the running-app prompt changed the installation or stopped the app.'
            }
        } finally {
            if (!$app.HasExited) { $app.Kill(); $app.WaitForExit() }
            $app.Dispose()
        }
        Invoke-Setup $uninstaller '/S'
        if (Test-Path -LiteralPath $channelMarker) { throw 'Normal uninstall kept the channel marker.' }
        Write-Host 'NSIS fixture passed: running-app cancellation preserved the install channel'
    }

    if ($VerifyElevation -and !$elevated) {
        $log = Join-Path $lab 'elevated.log'
        $command = "& '$($PSCommandPath.Replace("'", "''"))' -ExpectedToken Elevated -MakeNsis '$($MakeNsis.Replace("'", "''"))' -TemplateDirectory '$($source.Replace("'", "''"))' *> '$($log.Replace("'", "''"))'"
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($command))
        $process = Start-Process -FilePath (Get-Process -Id $PID).Path -Verb RunAs -WindowStyle Hidden -PassThru -Wait -ArgumentList '-NoProfile', '-EncodedCommand', $encoded
        try {
            $result = Get-Content -LiteralPath $log -Raw
            Write-Host $result.Trim()
            if ($process.ExitCode -ne 0 -or $result -notmatch 'fixture passed: elevated fresh setup') {
                throw 'Elevated setup fixture failed.'
            }
        } finally { $process.Dispose() }
    }
} finally {
    foreach ($key in @($uninstallKey, $vendorKey)) {
        if (Test-Path -LiteralPath $key) { Remove-Item -LiteralPath $key -Recurse -Force }
    }
    $actual = Get-Item -LiteralPath $lab
    if ($actual.Parent.FullName -eq $parent -and $actual.Name -cmatch '^RemovaSetupFixture-[a-f0-9]{32}$' -and
        -not ($actual.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        if (Test-Path -LiteralPath $alias) { [IO.Directory]::Delete($alias) }
        Remove-Item -LiteralPath $actual.FullName -Recurse -Force
    }
}
