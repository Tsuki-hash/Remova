# This job only runs on a disposable Windows VM. Never install on a developer PC.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Manifest, [switch]$MsiOnly)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:HOST_TYPE -cne 'github-hosted' -or
    $env:GITHUB_REPOSITORY -cne 'Tsuki-hash/Remova' -or $env:GITHUB_REF -cne 'refs/heads/main') {
    throw 'The WinGet install test requires a GitHub-hosted release verification VM.'
}

$version = Split-Path -Leaf $Manifest
if ($version -cnotmatch '\A[0-9]+\.[0-9]+\.[0-9]+\z') { throw 'Invalid version.' }
$nonce = [guid]::NewGuid().ToString('N').Substring(0,12)
$stage = (New-Item -Type Directory -Path "$env:ProgramData\WinGet-$nonce").FullName
Copy-Item -LiteralPath $Manifest -Destination "$stage\manifest" -Recurse
Copy-Item -LiteralPath "$PSScriptRoot\register-client.ps1" -Destination $stage

# Pin both downloads so a change in the App Installer release stops the job.
function Get-WinGetTool([string]$Name, [string]$File, [string]$Hash) {
    Invoke-WebRequest "https://github.com/microsoft/winget-cli/releases/download/v1.30.320/$Name" -OutFile $File
    if ((Get-FileHash -LiteralPath $File).Hash -ine $Hash) { throw "Digest mismatch for $Name" }
}
Get-WinGetTool 'Microsoft.DesktopAppInstaller_8wekyb3d8bbwe.msixbundle' "$stage\app.msixbundle" 'b2e5161a4e767b18965712a709ddb1b9c01e277a315deb0e125637fa2e627a3c'
Get-WinGetTool 'DesktopAppInstaller_Dependencies.zip' "$stage\deps.zip" '30201a7a84d2204ec2f22729794f86f726cde5c6f33437d1e54a2bc113b500a0'
Expand-Archive -LiteralPath "$stage\deps.zip" -DestinationPath "$stage\deps"
$client = & powershell.exe -NoProfile -NonInteractive -File "$stage\register-client.ps1"
if ($LASTEXITCODE) { throw 'Cannot register WinGet in the VM.' }
& $client --version
& $client validate --manifest "$stage\manifest" --disable-interactivity
if ($LASTEXITCODE) { throw 'WinGet validation failed.' }
$metadata = Get-Content -Raw -LiteralPath "$stage\manifest\Tsuki-hash.Remova.installer.yaml"
if ($MsiOnly) {
    $package = "$env:RUNNER_TEMP\release\Remova_${version}_x64_zh-CN.msi"
    $sha = (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash
    foreach ($line in 'InstallerType: msi', 'Scope: machine', 'ElevationRequirement: elevationRequired',
        "  InstallerSha256: $sha", "  InstallerUrl: https://github.com/Tsuki-hash/Remova/releases/download/v$version/Remova_${version}_x64_zh-CN.msi") {
        if (($metadata -split '\r?\n') -cnotcontains $line) { throw "Missing expected MSI field: $line" }
    }
    & "$PSScriptRoot\..\test-msi-webview2.ps1" -Package $package
    Write-Host 'MSI manifest and runtime conditions verified. Installation is tested by the WinGet community pipeline.'
    return
}

# The existing per-user probe can only run against an explicit NSIS manifest.
if ($metadata -cnotmatch '(?m)^InstallerType: nullsoft\r?$' -or $metadata -cnotmatch '(?m)^Scope: user\r?$') {
    throw 'The standard-user installation probe requires a per-user NSIS manifest.'
}
$log = (New-Item -Type Directory -Path "$stage\result").FullName
Copy-Item -LiteralPath "$PSScriptRoot\test-user.ps1", "$PSScriptRoot\..\test-machine-navigation.ps1" -Destination $stage
Copy-Item -LiteralPath "$env:RUNNER_TEMP\release\Remova_${version}_x64-setup.exe" -Destination "$stage\setup.exe"
# Use a new account and its real profile. Neither the runner account nor the
# checkout is an installation target. The whole VM is discarded after the job.
$user = "Wg$nonce"
$password = ConvertTo-SecureString ([guid]::NewGuid().ToString('N') + '!aB7') -AsPlainText -Force
$policy = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\AppInstaller'
$policyAdded = $false
$account = New-LocalUser -Name $user -Password $password
try {
    # The CLI admin setting is stored per SID. Use the documented device
    # policy in the disposable VM so the test user never needs elevation.
    if (!(Test-Path -LiteralPath $policy)) { $null = New-Item -Path $policy -Force }
    $existing = (Get-Item -LiteralPath $policy).GetValue('EnableLocalManifestFiles')
    if ($null -eq $existing) {
        $null = New-ItemProperty -LiteralPath $policy -Name EnableLocalManifestFiles -PropertyType DWord -Value 1
        $policyAdded = $true
    } elseif ($existing -ne 1) { throw 'Local manifests are prohibited on this runner.' }
    Add-LocalGroupMember -SID ([Security.Principal.SecurityIdentifier]::new('S-1-5-32-545')) -Member $account
    & icacls.exe $stage /grant "*$($account.SID.Value):(OI)(CI)(RX)" | Out-Null
    if ($LASTEXITCODE) { throw 'Cannot grant read access to the account.' }
    & icacls.exe $log /grant "*$($account.SID.Value):(OI)(CI)(M)" | Out-Null
    if ($LASTEXITCODE) { throw 'Cannot grant write access to the result directory.' }
    $cred = [pscredential]::new("$env:COMPUTERNAME\$user", $password)
    $proc = Start-Process -FilePath "$PSHOME\pwsh.exe" -Credential $cred -LoadUserProfile -WindowStyle Hidden `
        -WorkingDirectory $stage -PassThru -ArgumentList '-NoProfile', '-NonInteractive', '-File',
        "`"$stage\test-user.ps1`"", $version, $account.SID.Value
    try {
        if (!$proc.WaitForExit(420000)) { $proc.Kill($true); throw 'Standard-user test timeout.' }
        if ($proc.ExitCode -ne 0) { throw "Standard-user test failed ($($proc.ExitCode))." }
    } finally {
        $proc.Dispose()
        if (Test-Path "$log\status.txt") { Get-Content "$log\status.txt" }
    }
} finally {
    if ($policyAdded) { Remove-ItemProperty -LiteralPath $policy -Name EnableLocalManifestFiles }
    Remove-LocalUser -SID $account.SID
}
