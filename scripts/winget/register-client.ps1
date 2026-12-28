# Run with Windows PowerShell for the inbox Appx module on the hosted VM.
$ErrorActionPreference = 'Stop'
if ($env:HOST_TYPE -cne 'github-hosted' -or $env:GITHUB_ACTIONS -cne 'true') {
    throw 'Only run on an isolated GitHub-hosted runner.'
}
$package = Get-AppxPackage -Name Microsoft.DesktopAppInstaller
if (!$package -or [version]$package.Version -lt [version]'1.30.320.0') {
    $deps = @(Get-ChildItem -LiteralPath "$PSScriptRoot\deps\x64" -File |
        Where-Object { $_.Extension -in '.appx', '.msix' } | ForEach-Object { $_.FullName })
    if (!$deps.Count) { throw 'WinGet dependencies were not found.' }
    Add-AppxPackage -Path "$PSScriptRoot\app.msixbundle" -DependencyPath $deps
    $package = Get-AppxPackage -Name Microsoft.DesktopAppInstaller
}
if ($package.PackageFamilyName -cne 'Microsoft.DesktopAppInstaller_8wekyb3d8bbwe') {
    throw 'Unexpected WinGet package identity.'
}
# Use the registered app execution alias. Only the elevated host can
# directly start binaries under the protected Program Files package root.
$aliasPath = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\winget.exe'
if (!(Test-Path -LiteralPath $aliasPath -PathType Leaf)) { throw 'WinGet execution alias missing.' }
$aliasPath
