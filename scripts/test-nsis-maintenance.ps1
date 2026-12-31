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
$installSection = [regex]::new('(?ms)^Section Install\r?\n(.*?)^SectionEnd').Match($template).Groups[1].Value
$directoryCheck = $installSection.IndexOf('Call RemovaDirectoryTakenByMachine', [StringComparison]::Ordinal)
$firstWrite = $installSection.IndexOf('SetOutPath $INSTDIR', [StringComparison]::Ordinal)
if ($directoryCheck -lt 0 -or $firstWrite -le $directoryCheck) {
    throw 'The installer must refuse the machine-wide folder before its first write.'
}
if ($template -notmatch '(?m)^\s*!define MUI_PAGE_CUSTOMFUNCTION_LEAVE RemovaRefuseMachineDirectory\r?$') {
    throw 'The directory page must refuse the machine-wide folder while the choice can still be changed.'
}
# The folder record may be dropped only outside an update and only for the
# folder just uninstalled. Matched loosely on purpose: the rendered template's
# line endings and indentation differ between a local build and a checkout.
$recordDrop = [regex]::new('(?s)\$\{If\}\s+\$UpdateMode\s+<>\s+1\s+ReadRegStr\s+\$R0\s+SHCTX\s+"\$\{MANUPRODUCTKEY\}"\s+""\s+\$\{If\}\s+\$R0\s+==\s+\$INSTDIR\s+DeleteRegValue\s+SHCTX\s+"\$\{MANUPRODUCTKEY\}"\s+""')
if (!$recordDrop.IsMatch($uninstallSection)) {
    throw 'The uninstaller must drop the folder record only outside an update and only for its own folder.'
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

# The runner can use a short TEMP alias. Record the same expanded folder
# spelling that setup resolves from the installed uninstaller handle.
$parent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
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

function Build-Setup([string]$FileName, [string]$Version, [switch]$PrepareUninstaller, [switch]$ProbeRunningCancel,
    [switch]$MachineDirectoryInUserHive) {
    $exe = Join-Path $lab $FileName
    $defines = @{
        PRODUCTNAME = $product; MANUFACTURER = $product; BUNDLEID = $product; STARTMENUFOLDER = $product
        OUTFILE = $exe; VERSION = $Version; VERSIONWITHBUILD = "$Version.0"
        MAINBINARYSRCPATH = $payload
        INSTALLWEBVIEW2MODE = 'skip'; DISPLAYLANGUAGESELECTOR = 'false'
    }
    $script = $template
    if ($MachineDirectoryInUserHive) {
        # The lab can only write a registration under its own product name and
        # account, so the lookup of the machine folder is redirected there.
        $lookup = 'HKLM "${MANUPRODUCTKEY}\MSI"'
        if ([regex]::Matches($script, [regex]::Escape($lookup)).Count -ne 1) {
            throw 'Cannot redirect the lookup of the machine-wide folder.'
        }
        $script = $script.Replace($lookup, 'HKCU "${MANUPRODUCTKEY}\MSI"')
    }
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
        # Seed an installation on elevated CI hosts, where the per-user token
        # check would stop the installer. Only the installer's own check is
        # lifted: the uninstaller it writes must still refuse an elevated
        # token, which is what the elevated branch asserts.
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
    if ($remains) { throw 'User uninstall left its executable, channel marker or registration behind.' }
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
    $canonical = Join-Path $lab "Remova_$($NextVersion)_x64-setup.exe"
    Copy-Item -LiteralPath $next -Destination $canonical
    $null = & $Node $signer signer sign --private-key-path $key --password $password --app-version $NextVersion $canonical 2>&1
    if ($LASTEXITCODE -ne 0) { throw "Could not sign the updater fixture (exit $LASTEXITCODE)." }
    Copy-Item -LiteralPath "$canonical.sig" -Destination "$next.sig"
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
        . (Join-Path $PSScriptRoot 'test-machine-navigation.ps1')
        Test-MachineNavigation $machineExe $currentVersion $node
    }

    $web = @'
const http = require("node:http");
const fs = require("node:fs");
const assets = new Map();
for (const outcome of ["equal", "older", "truncated", "reject", "mismatch", "install"]) {
  const manifest = "release-" + outcome + ".json";
  assets.set("/" + manifest, manifest);
}
const server = http.createServer((req, res) => {
  if (req.method === "GET" && req.url === "/release-offline.json") return req.socket.destroy();
  const packagePath = req.url.match(/^\/(install|reject|mismatch|truncated)\/download\/v([\d.]+)\/Remova_\2_x64-setup\.exe$/);
  const outcome = packagePath?.[1];
  if (req.method === "GET" && outcome === "truncated") {
    const bytes = fs.readFileSync("asset.exe");
    res.writeHead(200, { "Content-Length": bytes.length, "Connection": "close" });
    return res.end(bytes.subarray(0, Math.floor(bytes.length / 2)));
  }
  const file = outcome ? (outcome === "reject" ? "modified.exe" : "asset.exe") : assets.get(req.url);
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
        $installedHash = (Get-FileHash -LiteralPath $binary).Hash
        $signature = (Get-Content -Raw -LiteralPath "$next.sig").Trim()
        $modified = Join-Path $lab 'modified.exe'
        Copy-Item -LiteralPath $next -Destination $modified
        [IO.File]::AppendAllText($modified, 'changed after signing')
        foreach ($case in @(
            @{ Outcome = 'offline'; Version = $nextVersion },
            @{ Outcome = 'older'; Version = '0.0.1' },
            @{ Outcome = 'truncated'; Version = $nextVersion },
            @{ Outcome = 'equal'; Version = $currentVersion },
            @{ Outcome = 'reject'; Version = $nextVersion },
            @{ Outcome = 'mismatch'; Version = "$($parts.Major).$($parts.Minor).$($parts.Build + 2)" },
            @{ Outcome = 'install'; Version = $nextVersion }
        )) {
            @{ version = $case.Version; platforms = @{ 'windows-x86_64-nsis' = @{
                url = "http://127.0.0.1:${port}/$($case.Outcome)/download/v$($case.Version)/Remova_$($case.Version)_x64-setup.exe"; signature = $signature
            } } } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $lab ("release-{0}.json" -f $case.Outcome)) -Encoding utf8NoBOM
            & $Probe $port $publicKey $case.Outcome $install $product
            if ($LASTEXITCODE -ne 0) { throw "Updater probe failed: $($case.Outcome) (exit $LASTEXITCODE)." }
            if ($case.Outcome -ne 'install') {
                Assert-Installed $currentVersion
                if ((Get-FileHash -LiteralPath $binary).Hash -cne $installedHash) { throw 'Rejected update changed the application.' }
                Write-Host "Updater case $($case.Outcome) retained the version, folder, binary and sentinel."
            }
        }
        $timer.Restart()
        while ((Get-ItemProperty -LiteralPath $uninstallKey -ErrorAction SilentlyContinue).DisplayVersion -cne $nextVersion -and
            $timer.Elapsed.TotalSeconds -lt 30) {
            Start-Sleep -Milliseconds 200
        }
        Assert-Installed $nextVersion
        # An equal-version check must first pass the full installed-layout gate.
        & $Probe $port $publicKey 'equal' $install $product
        if ($LASTEXITCODE -ne 0) { throw 'The upgraded copy cannot check for another update.' }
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
        $markerPath = Join-Path $install '.remova-install-channel'
        $channel = [IO.File]::ReadAllText($markerPath)
        foreach ($invalidMarker in @('', "$channel`n", "$channel`r`n", " $channel", $channel.ToUpperInvariant(), "$channel`0", ($channel + (' ' * 65536)))) {
            [IO.File]::WriteAllText($markerPath, $invalidMarker)
            Invoke-Setup $current '/S /NS /UPDATE' 5
            Assert-Installed '1.4.0'
        }
        [IO.File]::WriteAllText($markerPath, $channel)
        Invoke-Setup $current '/S /NS /UPDATE'
        Assert-Installed '1.4.1'
        if ((Get-Item -LiteralPath $appKey).GetValue('') -ine $install) {
            throw 'The update lost the record of the installed folder.'
        }
        Invoke-Setup $current '/S /NS'
        Assert-Installed '1.4.1'
        Invoke-Setup $current '/S /MAINTPROBE'
        if ((Test-Path -LiteralPath $binary) -or (Test-Path -LiteralPath $uninstallKey) -or
            (Get-Item -LiteralPath $appKey).GetValue('')) {
            throw 'Validated maintenance did not uninstall the fixture, or kept its folder record.'
        }
        Invoke-Setup $current "/S /NS /D=$install"
        # An update runs the uninstaller first. When nothing follows it, the
        # record of the folder must survive; the installer registers itself again.
        Invoke-Setup $uninstaller "/S /UPDATE _?=$install"
        if ((Test-Path -LiteralPath $binary) -or (Get-Item -LiteralPath $appKey).GetValue('') -ine $install) {
            throw 'An update that stopped at the uninstaller lost the folder record.'
        }
        Invoke-Setup $current "/S /NS /D=$install"
        Invoke-Setup $uninstaller '/S'
        if ((Test-Path -LiteralPath $binary) -or (Test-Path -LiteralPath $uninstallKey) -or
            (Get-Content -Raw -LiteralPath $sentinel) -cne 'keep' -or
            (Get-Item -LiteralPath $appKey -ErrorAction SilentlyContinue).GetValue('')) {
            throw 'Uninstall did not preserve the unrelated file, left the fixture installed or kept its folder record.'
        }
        Write-Host 'NSIS fixture passed: standard setup, upgrade, reinstall, validated maintenance and uninstall'
        Write-Host 'NSIS fixture passed: invalid paths and commands refused, unrelated file preserved'
        Write-Host 'NSIS fixture passed: the folder record survives a stopped update and ends with a finished uninstall'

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

        # A folder registered for the machine-wide copy is refused before
        # anything is written, however it is spelled. Another folder is
        # accepted and leaves the registered folder as it was.
        $aware = Build-Setup 'machine-aware.exe' '1.4.1' -MachineDirectoryInUserHive
        $machineKey = "HKCU:\Software\$product\$product\MSI"
        $machine = Join-Path $lab 'machine folder'
        $machineCopy = Join-Path $machine 'machine copy.txt'
        $default = Join-Path $env:LOCALAPPDATA $product
        $null = New-Item -ItemType Directory -Path $machine
        [IO.File]::WriteAllText($machineCopy, 'machine copy')
        [IO.Directory]::Delete($alias)
        New-Item -ItemType Junction -Path $alias -Target $machine | Out-Null
        $short = (New-Object -ComObject Scripting.FileSystemObject).GetFolder($machine).ShortPath
        $spellings = @(
            $machine, $machine.ToUpperInvariant(), "$machine\", "$machine\.\.", (Join-Path $alias '.'), $short
        )
        function Assert-MachineFolderUntouched([string]$Case) {
            if ((Get-Content -Raw -LiteralPath $machineCopy) -cne 'machine copy' -or
                @(Get-ChildItem -Force -LiteralPath $machine).Count -ne 1) {
                throw "Setup wrote into the machine-wide folder ($Case)."
            }
        }
        try {
            $null = New-Item -Path $machineKey -Force
            Set-ItemProperty -LiteralPath $machineKey -Name InstallDir -Value $machine
            foreach ($spelling in $spellings) {
                Invoke-Setup $aware "/S /NS /D=$spelling" 6
                if (Test-Path -LiteralPath $uninstallKey) { throw "Refused setup registered itself ($spelling)." }
                Assert-MachineFolderUntouched $spelling
            }
            Invoke-Setup $aware "/S /NS /D=$install"
            Assert-Installed '1.4.1'
            Assert-MachineFolderUntouched 'another folder'
            Invoke-Setup $uninstaller '/S'
            Assert-UserRemoved

            # NSIS ignores a command-line folder spelled with forward slashes
            # and falls back to the default per-user folder. The refusal still
            # applies to the folder actually used, so the machine-wide folder
            # stays untouched; the fallback install is removed again here.
            if (Test-Path -LiteralPath $default) { throw 'The default folder was already in use before the fixture.' }
            Invoke-Setup $aware "/S /NS /D=$($machine.Replace('\', '/'))" 0
            Assert-MachineFolderUntouched 'forward slashes'
            $fallbackUninstaller = Join-Path $default 'uninstall.exe'
            if (!(Test-Path -LiteralPath $fallbackUninstaller) -or
                (Test-Path -LiteralPath (Join-Path $machine 'uninstall.exe'))) {
                throw 'The fallback install did not use the default per-user folder.'
            }
            Invoke-Setup $fallbackUninstaller '/S'
            if ((Test-Path -LiteralPath $default) -and @(Get-ChildItem -Force -LiteralPath $default).Count) {
                throw 'The fallback install left files in the default per-user folder.'
            }
        } finally {
            Remove-Item -LiteralPath $machineKey -Force -ErrorAction SilentlyContinue
            if ((Test-Path -LiteralPath $default) -and [IO.Path]::GetFileName($default) -cmatch '^RemovaSetupFixture-[a-f0-9]{32}$') {
                Remove-Item -LiteralPath $default -Recurse -Force
            }
        }
        Write-Host "NSIS fixture passed: the machine-wide folder is refused in $($spellings.Count) spellings, another folder is accepted, and an ignored folder spelling never reaches the machine-wide folder"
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
