# Run both real NSIS maintenance branches on the Windows packaging runner.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$fixture = Join-Path $PSScriptRoot 'test-nsis-maintenance.ps1'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$source = (Resolve-Path (Join-Path $repo 'src-tauri/target/release/nsis/x64')).Path
$toolDir = (Resolve-Path (Join-Path $env:LOCALAPPDATA 'tauri/NSIS')).Path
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
    Copy-Item -LiteralPath $fixture -Destination $stagedScripts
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
        Invoke-MachineSetup /i $seedMsi
        $installedMsi = $seedMsi
        $before = Read-MachineInstall $product '1.0.0'
        Invoke-MachineSetup /x $seedMsi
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
        Write-Host "Machine upgrade and independent uninstall checks passed: $after"
    } finally {
        if (!$process.HasExited) { $process.Kill($true); $process.WaitForExit() }
        $process.Dispose()
    }
} finally {
    if ($installedMsi) { Invoke-MachineSetup /x $installedMsi }
    if ($product -cmatch '^RemovaSetupFixture-[a-f0-9]{32}$') {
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
