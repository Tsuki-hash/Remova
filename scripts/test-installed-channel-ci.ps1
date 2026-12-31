# Only the disposable Windows packaging VM owns this workspace and its test profiles.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{64}$')][string]$PackageHash,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{64}$')][string]$ExeHash,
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
foreach ($file in 'test-machine-navigation.ps1','test-installed-channel-user.ps1','acceptance/installed-channel.ps1') {
    Copy-Item -LiteralPath "$PSScriptRoot/$file" -Destination $stage
}
# Last published per-user installer affected by manual-only detection.
$previous = '377967e921d23951edc5a1d286cdaceeb48f41073b4b064fe1e1e106b7a0e8b2'
Invoke-WebRequest 'https://github.com/Tsuki-hash/Remova/releases/download/v1.6.2/Remova_1.6.2_x64-setup.exe' -OutFile "$stage/previous.exe" -MaximumRetryCount 2
if ((Get-FileHash -LiteralPath "$stage/previous.exe").Hash -ine $previous) { throw 'Unexpected previous installer.' }
@{previous=$previous; package=$PackageHash; executable=$ExeHash; version=$version; signed=($UpdateMode -ceq 'true')} |
    ConvertTo-Json | Set-Content -LiteralPath "$stage/inputs.json"
$output = (New-Item -ItemType Directory -Path "$stage/output").FullName
foreach ($scenario in 'fresh', 'upgrade') {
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
        $worker = Join-Path $stage 'test-installed-channel-user.ps1'
        $arguments = @('-NoProfile','-NonInteractive','-File',('"{0}"' -f $worker),$sid,$scenario)
        $process = Start-Process -FilePath "$PSHOME/pwsh.exe" -Credential $credential -LoadUserProfile -WorkingDirectory $stage -WindowStyle Hidden -PassThru -ArgumentList $arguments
        try {
            if (!$process.WaitForExit(480000)) {
                $process.Kill($true)
                $null = $process.WaitForExit(10000)
                throw "Timed out checking $scenario."
            }
            $log = Get-Content -Raw -LiteralPath "$output/$scenario.log"
            Write-Host $log.Trim()
            $expected = if ($UpdateMode -ceq 'true') { 'signed status=40/45/40' } else { 'manual status=43' }
            if ($process.ExitCode -ne 0 -or !$log.Contains("Installed $scenario $version $expected") -or
                ($scenario -eq 'upgrade' -and $UpdateMode -ceq 'true' -and !$log.Contains("Update-mode reinstall $expected"))) {
                throw "Installed update check failed for $scenario."
            }
        } finally { $process.Dispose() }
    } finally {
        Remove-LocalUser -SID $account.SID
        $password.Dispose()
    }
}
if ((Get-FileHash -LiteralPath $Installer).Hash -ine $PackageHash) { throw 'The original installer changed.' }
