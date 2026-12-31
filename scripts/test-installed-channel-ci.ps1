# Only the disposable Windows packaging VM owns this workspace and its test profiles.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{64}$')][string]$PackageHash,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{64}$')][string]$ExeHash,
    [Parameter(Mandatory)][hashtable]$References,
    [Parameter(Mandatory)][ValidateSet('true','false')][string]$UpdateMode
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:REMOVA_RUNNER -cne 'github-hosted' -or
    $env:RUNNER_OS -cne 'Windows') { throw 'A disposable GitHub-hosted Windows runner is required.' }
$version = (Get-Content -Raw -LiteralPath "$PSScriptRoot/../package.json" | ConvertFrom-Json).version
if ((Split-Path -Leaf $Installer) -cne "Remova_$($version)_x64-setup.exe" -or
    (Get-FileHash -LiteralPath $Installer).Hash -ine $PackageHash) { throw 'Unexpected package input.' }

# Use the shared application-data directory as in the maintenance fixture, not the runner profile.
$parent = [Environment]::GetFolderPath('CommonApplicationData')
$stage = (New-Item -ItemType Directory -Path (Join-Path $parent "remova-channel-$([guid]::NewGuid())")).FullName
Copy-Item -LiteralPath $Installer -Destination "$stage/candidate.exe"
Copy-Item -LiteralPath (Get-Command node.exe).Source -Destination "$stage/node.exe"
$helpers = New-Item -ItemType Directory -Path "$stage/acceptance"
Copy-Item -LiteralPath "$PSScriptRoot/acceptance/acceptance-common.ps1" -Destination $helpers.FullName
foreach ($file in 'test-machine-navigation.ps1','test-installed-navigation.mjs','test-installed-channel-user.ps1','acceptance/installed-channel.ps1') {
    Copy-Item -LiteralPath "$PSScriptRoot/$file" -Destination $stage
}
. "$PSScriptRoot/acceptance/installed-channel.ps1"
. "$PSScriptRoot/test-machine-install.ps1"
$manual, $previous = Get-UpgradeSources $version
foreach ($source in $manual, $previous) {
    foreach ($kind in 'exe', 'msi', 'zip') {
        $asset = $source[$kind]
        if (!$asset) { continue }
        $path = Join-Path $stage $asset.name
        $url = "https://github.com/Tsuki-hash/Remova/releases/download/v$($source.version)/$($asset.name)"
        Invoke-WebRequest $url -OutFile $path -MaximumRetryCount 2
        if ((Get-FileHash -LiteralPath $path).Hash -ine $asset.hash) { throw "Unexpected source $($asset.name)." }
        Write-Host "Verified $($asset.name) $($asset.hash)"
    }
}
$bundle = Split-Path -Parent $Installer
$msi = Join-Path $bundle "Remova_$($version)_x64_zh-CN.msi"
$portable = Join-Path $bundle "Remova_$($version)_x64-portable.zip"
$machine = Join-Path $env:ProgramFiles 'Remova Channel Test'
if ((Test-Path -LiteralPath $machine) -or (Test-Path 'HKLM:\Software\remova\Remova\MSI')) { throw 'Expected an unused machine scope.' }
if ((Get-FileHash $msi).Hash -ine $References.msi.package_sha256 -or
    (Get-FileHash $portable).Hash -ine $References.portable.package_sha256) { throw 'Unexpected distribution input.' }
Copy-Item -LiteralPath $portable -Destination "$stage/portable.zip"
$template = (Get-Item -LiteralPath "$PSScriptRoot/../src-tauri/windows/PORTABLE.txt").FullName
Assert-PortableLayout (Join-Path $stage $previous.zip.name) $previous.version $template
Assert-PortableLayout $portable $version $template

function Install-MachineBuild($Package, $Digest, $ExpectedVersion, $Payload, $Directory) {
    if ((Get-FileHash -LiteralPath $Package).Hash -ine $Digest) { throw 'Machine installer changed.' }
    $arguments = Get-MachineSetupArguments /i $Package -InstallDir $Directory
    $exitCode = Invoke-ChannelProcess "$env:SystemRoot/System32/msiexec.exe" $arguments 180000 'MSI installation'
    if ($exitCode -ne 0) { throw "MSI $ExpectedVersion failed with exit code $exitCode." }
    $record = Get-ItemPropertyValue -LiteralPath 'HKLM:\Software\remova\Remova\MSI' -Name InstallDir
    if ($record.TrimEnd('\') -ine $machine) { throw 'Machine upgrade changed the installation directory.' }
    $file = Get-Item -LiteralPath "$machine/remova.exe"
    if ($file.VersionInfo.ProductVersion -notin @($ExpectedVersion, "$ExpectedVersion.0")) { throw 'Unexpected MSI version.' }
    $actual = (Get-FileHash -LiteralPath $file.FullName).Hash
    if ($Payload -and $actual -ine $Payload) { throw 'Unexpected MSI executable.' }
    Write-Host "Installed MSI $ExpectedVersion $actual"
}
function Install-SourceMsi($Source) {
    Install-MachineBuild (Join-Path $stage $Source.msi.name) $Source.msi.hash $Source.version $Source.msi.executable $machine
}
function Update-TestMsi {
    Install-MachineBuild $msi $References.msi.package_sha256 $version $References.msi.executable_sha256 $null
}
function Reset-TestMsi {
    # Only the candidate just installed by this job can be removed.
    $key = 'HKLM:\Software\remova\Remova\MSI'
    if ((Get-ItemPropertyValue -LiteralPath $key -Name InstallDir).TrimEnd('\') -ine $machine -or
        (Get-FileHash -LiteralPath "$machine/remova.exe").Hash -ine $References.msi.executable_sha256 -or
        (Get-FileHash -LiteralPath $msi).Hash -ine $References.msi.package_sha256) { throw 'Machine fixture changed.' }
    $arguments = Get-MachineSetupArguments /x $msi
    $code = Invoke-ChannelProcess "$env:SystemRoot/System32/msiexec.exe" $arguments 180000 'MSI fixture reset'
    if ($code -ne 0 -or (Test-Path -LiteralPath "$machine/remova.exe") -or
        (Get-ItemPropertyValue -LiteralPath $key -Name InstallDir -ErrorAction SilentlyContinue)) {
        throw 'Cannot isolate the second machine upgrade.'
    }
}
@{manual=$manual; previous=$previous; package=$PackageHash; executable=$ExeHash; version=$version; signed=($UpdateMode -ceq 'true')
    machine=$machine; msi=$References.msi.executable_sha256; portable=$References.portable.executable_sha256; zip=$References.portable.package_sha256} |
    ConvertTo-Json -Depth 5 | Set-Content -LiteralPath "$stage/inputs.json"
$output = (New-Item -ItemType Directory -Path "$stage/output").FullName
function Invoke-UserCheck([string]$Check) {
    $worker = Join-Path $stage 'test-installed-channel-user.ps1'
    $arguments = @('-NoProfile','-NonInteractive','-File',('"{0}"' -f $worker),$sid,$check)
    $process = Start-Process -FilePath "$PSHOME/pwsh.exe" -Credential $credential -LoadUserProfile -WorkingDirectory $stage -WindowStyle Hidden -PassThru -ArgumentList $arguments
    try {
        if (!$process.WaitForExit(720000)) {
            $process.Kill($true)
            $null = $process.WaitForExit(10000)
            throw "Timed out checking $check."
        }
        $log = Get-Content -Raw -LiteralPath "$output/$check.log"
        Write-Host $log.Trim()
        if ($check -in 'msiCandidate', 'msiRollback') {
            if ($process.ExitCode -ne 0 -or !$log.Contains("Reopened $check with the original reminder")) {
                throw "Machine rollback check failed for $check."
            }
            return
        }
        $expected = if ($UpdateMode -ceq 'true') { 'signed status=40/45/40' } else { 'manual status=43' }
        if ($check -eq 'other') {
            $expected = if ($UpdateMode -ceq 'true') { 'msi=46 portable=47' } else { 'msi=43 portable=43' }
        }
        if ($check -eq 'upgrade163' -and !$log.Contains('Reopened EXE and portable rollback with the original reminder')) {
            throw 'Missing profile and rollback evidence.'
        }
        if ($process.ExitCode -ne 0 -or !$log.Contains("Installed $check $version $expected") -or
            ($check -eq 'upgrade163' -and !$log.Contains("Verified $($previous.version) exe=40 msi=46 portable=47")) -or
            ($check -eq 'upgrade' -and $UpdateMode -ceq 'true' -and !$log.Contains("Update-mode reinstall $expected"))) {
            throw "Installed update check failed for $check."
        }
    } finally { $process.Dispose() }
}
foreach ($scenario in 'fresh', 'upgrade', 'upgrade163', 'other') {
    if ($scenario -eq 'upgrade163') {
        Install-SourceMsi $manual
        Update-TestMsi
        Reset-TestMsi
        Install-SourceMsi $previous
    }
    if ($scenario -eq 'other') { Update-TestMsi }
    $name = 'RemovaTest' + [guid]::NewGuid().ToString('N').Substring(0,8)
    $password = ConvertTo-SecureString (([guid]::NewGuid().ToString('N')) + '!aB7') -AsPlainText -Force
    $account = New-LocalUser -Name $name -Password $password -Description 'Disposable installed updater verification'
    try {
        Add-LocalGroupMember -SID ([Security.Principal.SecurityIdentifier]::new('S-1-5-32-545')) -Member $account
        $sid = $account.SID.Value
        & icacls.exe $stage /grant "*$($sid):(OI)(CI)(RX)" | Out-Null
        if ($LASTEXITCODE) { throw 'Cannot grant access to the package.' }
        & icacls.exe $output /grant "*$($sid):(OI)(CI)(M)" | Out-Null
        if ($LASTEXITCODE) { throw 'Cannot grant access to the result directory.' }
        $credential = [pscredential]::new("$env:COMPUTERNAME\$name", $password)
        Invoke-UserCheck $scenario
        if ($scenario -eq 'upgrade163') {
            # Keep this account and its original profile for both MSI transitions.
            Update-TestMsi
            Invoke-UserCheck 'msiCandidate'
            Reset-TestMsi
            Install-SourceMsi $previous
            Invoke-UserCheck 'msiRollback'
        }
    } finally {
        Remove-LocalUser -SID $account.SID
        $password.Dispose()
    }
}
if ((Get-FileHash -LiteralPath $Installer).Hash -ine $PackageHash) { throw 'The original installer changed.' }
