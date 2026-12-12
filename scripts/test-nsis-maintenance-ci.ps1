# Run both real NSIS maintenance branches on the Windows packaging runner.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$fixture = Join-Path $PSScriptRoot 'test-nsis-maintenance.ps1'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$source = (Resolve-Path (Join-Path $repo 'src-tauri/target/release/nsis/x64')).Path
$toolDir = (Resolve-Path (Join-Path $env:LOCALAPPDATA 'tauri/NSIS')).Path
& (Join-Path $PSScriptRoot 'test-msi-webview2.ps1') -Package (Get-Item (Join-Path $repo 'src-tauri/target/release/bundle/msi/*_x64_zh-CN.msi')).FullName
& $fixture -ExpectedToken Elevated -TemplateDirectory $source

# The separate standard account needs a working directory it can resolve.
$parent = (Resolve-Path -LiteralPath ([Environment]::GetFolderPath('CommonApplicationData'))).Path
$nonce = [guid]::NewGuid().ToString('N')
$stage = Join-Path $parent "remova-nsis-token-$nonce"
$userName = 'RemovaTest' + $nonce.Substring(0, 8)
$password = ConvertTo-SecureString (([guid]::NewGuid().ToString('N')) + '!aB7') -AsPlainText -Force
$account = $null
$installedMsi = $null
$userVendorKey = $null
$userUninstallKey = $null
. (Join-Path $PSScriptRoot 'test-machine-install.ps1')
try {
    $null = New-Item -ItemType Directory -Path $stage
    $account = New-LocalUser -Name $userName -Password $password -Description 'Temporary NSIS test account'
    Add-LocalGroupMember -SID ([Security.Principal.SecurityIdentifier]::new('S-1-5-32-545')) -Member $account
    $output = (New-Item -ItemType Directory -Path (Join-Path $stage 'output')).FullName
    $stagedScripts = (New-Item -ItemType Directory -Path (Join-Path $stage 'scripts')).FullName
    $build = (New-Item -ItemType Directory -Path (Join-Path $stage 'src-tauri/target/release') -Force).FullName
    $template = (New-Item -ItemType Directory -Path (Join-Path $build 'nsis/x64') -Force).FullName
    foreach ($file in 'installer.nsi', 'utils.nsh', 'FileAssociation.nsh', 'English.nsh', 'SimpChinese.nsh') {
        Copy-Item -LiteralPath (Join-Path $source $file) -Destination $template
    }
    foreach ($binary in 'list_apps.exe', 'verify_update.exe') {
        Copy-Item -LiteralPath (Join-Path $repo "src-tauri/target/release/$binary") -Destination $build
    }
    Copy-Item -LiteralPath (Join-Path $repo 'src-tauri/target/release/examples/update_install_fixture.exe') -Destination $build
    Copy-Item -LiteralPath (Get-Command node.exe).Source -Destination (Join-Path $stage 'node.exe')
    # Create the signed installer as the build account. The updater consumes
    # only the installer, its signature and the public key.
    $updaterAssets = & $fixture -TemplateDirectory $source -PrepareUpdaterAssetsIn $stage
    $product = Split-Path -Leaf $updaterAssets
    New-MachinePackages $repo $stage $product
    $seedMsi = Join-Path $stage 'machine-1.0.0.msi'
    $nextMsi = Join-Path $stage 'machine-1.1.0.msi'
    Copy-Item -LiteralPath $toolDir -Destination (Join-Path $stage 'NSIS') -Recurse
    Copy-Item -LiteralPath $fixture, (Join-Path $PSScriptRoot 'test-machine-navigation.ps1'),
        (Join-Path $PSScriptRoot 'test-installed-navigation.mjs') -Destination $stagedScripts
    $checks = (New-Item -ItemType Directory -Path (Join-Path $stagedScripts 'acceptance')).FullName
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'acceptance/acceptance-common.ps1') -Destination $checks
    Copy-Item -LiteralPath (Join-Path $repo 'package.json'), (Join-Path $repo 'LICENSE'), (Join-Path $repo 'THIRD-PARTY-NOTICES.md') -Destination $stage
    $static = Join-Path $stage 'src-tauri'
    Copy-Item -LiteralPath (Join-Path $repo 'src-tauri/windows'), (Join-Path $repo 'src-tauri/icons') -Destination $static -Recurse
    $rendered = Join-Path $template 'installer.nsi'
    $content = (Get-Content -Raw -LiteralPath $rendered).Replace($repo, $stage, [StringComparison]::OrdinalIgnoreCase)
    $content.Replace($toolDir, (Join-Path $stage 'NSIS'), [StringComparison]::OrdinalIgnoreCase) |
        Set-Content -LiteralPath $rendered -Encoding utf8BOM
    & icacls.exe $stage /grant "*$($account.SID.Value):(OI)(CI)(RX)" | Out-Null
    if ($LASTEXITCODE) { throw 'Cannot grant the NSIS test account access to the fixture.' }
    & icacls.exe $output /grant "*$($account.SID.Value):(OI)(CI)(M)" | Out-Null
    if ($LASTEXITCODE) { throw 'Cannot grant the NSIS test account access to the evidence folder.' }

    $worker = @'
param([string]$Root, [string]$UpdaterAssets)
$ErrorActionPreference = 'Stop'
$env:TEMP = $env:TMP = Join-Path $Root 'output'
try {
    . "$Root/scripts/test-machine-navigation.ps1"
    Initialize-TestUserEnvironment
    $fixture = "$Root/scripts/test-nsis-maintenance.ps1"
    $common = @{
        ExpectedToken = 'Standard'
        TemplateDirectory = "$Root/src-tauri/target/release/nsis/x64"
        MakeNsis = "$Root/NSIS/makensis.exe"
    }
    & $fixture @common *> "$Root/output/standard.log"
    & $fixture @common -UpdaterProbe "$Root/src-tauri/target/release/update_install_fixture.exe" `
        -NodeExecutable "$Root/node.exe" -UpdaterAssets $UpdaterAssets -MachineFixture "$Root/output" *>> "$Root/output/standard.log"
    exit 0
} catch {
    $_ | Out-String | Add-Content -LiteralPath "$Root/output/standard.log"
    exit 1
}
'@
    $worker | Set-Content -LiteralPath (Join-Path $stage 'run-standard.ps1') -Encoding utf8
    $credential = [pscredential]::new("$env:COMPUTERNAME\$userName", $password)
    $process = Start-Process -FilePath (Join-Path $PSHOME 'pwsh.exe') -Credential $credential -LoadUserProfile `
        -WorkingDirectory $stage -WindowStyle Hidden -PassThru `
        -ArgumentList '-NoProfile', '-NonInteractive', '-File', "`"$stage/run-standard.ps1`"", "`"$stage`"", "`"$updaterAssets`""
    try {
        Wait-UserInstallStep $process $output 'user-installed'
        # First install with the other account's NSIS already present.
        $folder = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) $product
        $probeKey = "Software\$product\RuntimeProbe"
        $userHive = [Microsoft.Win32.RegistryKey]::OpenBaseKey('CurrentUser', 'Registry32')
        $machineHive = [Microsoft.Win32.RegistryKey]::OpenBaseKey('LocalMachine', 'Registry32')
        try {
            $userProbe = $userHive.CreateSubKey($probeKey)
            try { $userProbe.SetValue('pv', '158.0.0.1') } finally { $userProbe.Dispose() }
            $runtimeLog = Join-Path $stage 'machine-runtime.log'
            Invoke-MachineSetup /i $seedMsi $runtimeLog
            $installedMsi = $seedMsi
            if (!(Select-String -LiteralPath $runtimeLog -Pattern 'CustomActionSchedule\(Action=InvokeBootstrapper,' -Quiet)) {
                throw 'The machine bootstrapper did not execute with only a per-user fixture registration.'
            }
            $actualRuntime = $machineHive.OpenSubKey('Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}')
            if (!$actualRuntime) { throw 'No machine WebView2 runtime is registered after setup.' }
            try { $version = [version]$actualRuntime.GetValue('pv') } finally { $actualRuntime.Dispose() }
            if ($version -le [version]'0.0.0.0') { throw 'The machine WebView2 registration is invalid.' }
            $machineProbe = $machineHive.CreateSubKey($probeKey)
            try { $machineProbe.SetValue('pv', $version.ToString()) } finally { $machineProbe.Dispose() }
        } finally { $userHive.Dispose(); $machineHive.Dispose() }
        $before = Read-MachineInstall $product '1.0.0'
        $detected = $false
        try { Assert-MachineRemoved $product $folder } catch {
            if ($_.Exception.Message -notlike 'Machine uninstall left *') { throw }
            $detected = $true
        }
        if (!$detected) { throw 'Uninstall check accepted an installed machine package.' }
        Invoke-MachineSetup /x $seedMsi
        Assert-MachineRemoved $product $folder
        $installedMsi = $null
        # Populate the MSI account's own HKCU from the same NSIS installer template.
        $userFolder = Join-Path $stage 'user-install'
        $userVendorKey = "HKCU:\Software\$product"
        $userUninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$product"
        $seed = Start-Process -FilePath (Join-Path $updaterAssets 'same-account-seed.exe') -WindowStyle Hidden -Wait -PassThru -ArgumentList "/S /NS /D=$userFolder"
        try { if ($seed.ExitCode) { throw "Same-account NSIS seed failed with exit code $($seed.ExitCode)." } } finally { $seed.Dispose() }
        $ownExe = Join-Path $userFolder 'remova.exe'
        $registryDir = (Get-Item -LiteralPath (Join-Path $userVendorKey $product)).GetValue('')
        if ($registryDir -ine $userFolder -or (Get-ItemPropertyValue -LiteralPath $userUninstallKey -Name InstallLocation).Trim('"') -ine $userFolder) {
            throw 'Same-account NSIS files and registration do not agree.'
        }
        $ownHash = (Get-FileHash -LiteralPath $ownExe).Hash
        Test-MachineDirectoryGuard $seedMsi $userFolder $stage
        Invoke-MachineSetup /i $seedMsi (Join-Path $stage 'same-directory.log') $userFolder -ExpectConflict
        if ((Get-FileHash -LiteralPath $ownExe).Hash -cne $ownHash -or
            (Get-Item -LiteralPath (Join-Path $userVendorKey $product)).GetValue('') -ine $userFolder) {
            throw 'Refused machine setup changed the user installation.'
        }
        Invoke-MachineSetup /i $seedMsi
        $installedMsi = $seedMsi
        if ((Read-MachineInstall $product '1.0.0') -cne $before) { throw 'User directory changed the MSI default.' }
        Set-Content (Join-Path $output 'machine-ready') 'ready'
        Wait-UserInstallStep $process $output 'user-updated'
        if ((Read-MachineInstall $product '1.0.0') -cne $before) { throw 'Signed NSIS update changed the MSI.' }
        Write-Host "Machine installation survived the signed user update: $before"
        Invoke-MachineSetup /i $nextMsi
        $installedMsi = $nextMsi
        $after = Read-MachineInstall $product '1.1.0'
        Invoke-MachineSetup /x $nextMsi
        Assert-MachineRemoved $product $folder
        $installedMsi = $null
        Invoke-MachineSetup /i $nextMsi
        $installedMsi = $nextMsi
        Set-Content (Join-Path $output 'machine-maintained') 'ready'
        if (!$process.WaitForExit(240000)) {
            $process.Kill($true)
            $process.WaitForExit()
            throw 'The standard-token NSIS fixture timed out.'
        }
        $log = Get-Content -Raw -LiteralPath (Join-Path $output 'standard.log')
        Write-Host $log.Trim()
        if ($process.ExitCode -ne 0 -or $log -notmatch 'fixture passed: standard setup' -or
            $log -notmatch 'fixture passed: invalid paths and commands refused' -or
            $log -notmatch 'Updater fixture passed:') {
            throw 'The standard-token NSIS fixture did not complete maintenance and updater checks.'
        }
        if ((Read-MachineInstall $product '1.1.0') -cne $after) { throw 'User uninstall changed the machine installation.' }
        if ((Get-FileHash -LiteralPath $ownExe).Hash -cne $ownHash -or !(Test-Path -LiteralPath $userUninstallKey)) {
            throw 'Machine maintenance changed the same-account NSIS installation.'
        }
        . (Join-Path $PSScriptRoot 'acceptance/acceptance-common.ps1')
        $exe = Join-Path $folder 'remova.exe'
        $appVersion = (Get-Content -Raw (Join-Path $repo 'package.json') | ConvertFrom-Json).version
        $observed = Get-AcceptanceLaunchObservation $exe $appVersion (Get-FileHash $exe).Hash.ToLowerInvariant() -ObserveToken
        if (!$observed.uia_ready -or !$observed.elevated) { throw 'Machine account did not render the installed application.' }
        Write-Host "Machine upgrade and independent uninstall checks passed: $after"
        Invoke-MachineSetup /x $nextMsi
        Assert-MachineRemoved $product $folder
        $installedMsi = $null
        $custom = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) "$product-custom"
        Invoke-MachineSetup /i $seedMsi -InstallDir $custom
        $installedMsi = $seedMsi
        $null = Read-MachineInstall $product '1.0.0' $custom
        Invoke-MachineSetup /i $nextMsi
        $installedMsi = $nextMsi
        $null = Read-MachineInstall $product '1.1.0' $custom
        Invoke-MachineSetup /x $nextMsi
        Assert-MachineRemoved $product $custom
        $installedMsi = $null
    } finally {
        if (!$process.HasExited) { $process.Kill($true); $process.WaitForExit() }
        $process.Dispose()
    }
} finally {
    if ($installedMsi) { Invoke-MachineSetup /x $installedMsi }
    if ($product -cmatch '^RemovaSetupFixture-[a-f0-9]{32}$') {
        if ($probeKey) {
            foreach ($kind in 'CurrentUser','LocalMachine') {
                $hive = [Microsoft.Win32.RegistryKey]::OpenBaseKey($kind, 'Registry32')
                try { $hive.DeleteSubKey($probeKey, $false) } finally { $hive.Dispose() }
            }
        }
        foreach ($key in @($userUninstallKey, $userVendorKey)) {
            if ($key -and (Test-Path -LiteralPath $key)) { Remove-Item -LiteralPath $key -Recurse -Force }
        }
    }
    if ($account) {
        $profile = Get-CimInstance Win32_UserProfile -Filter "SID='$($account.SID.Value)'"
        Remove-LocalUser -SID $account.SID
        if ($profile -and !$profile.Special -and !$profile.Loaded) { $profile | Remove-CimInstance }
    }
    $actual = Get-Item -LiteralPath $stage -ErrorAction SilentlyContinue
    if ($actual -and $actual.Parent.FullName -eq $parent -and $actual.Name -ceq "remova-nsis-token-$nonce" -and
        -not ($actual.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        Remove-Item -LiteralPath $actual.FullName -Recurse -Force
    }
}
