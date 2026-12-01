# Generate a WinGet manifest from the final staged installer and its checksum.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ReleaseDirectory,
    [Parameter(Mandatory)][string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
$repo = 'https://github.com/Tsuki-hash/Remova'
$id = 'Tsuki-hash.Remova'
$packageJson = Join-Path $PSScriptRoot '../package.json'
$version = (Get-Content -Raw -LiteralPath $packageJson | ConvertFrom-Json).version
if ($version -cnotmatch '^\d+\.\d+\.\d+$') { throw 'Expected a stable release version.' }
$installer = "Remova_${version}_x64-setup.exe"
$setup = Join-Path $ReleaseDirectory $installer
$checksums = Join-Path $ReleaseDirectory 'SHA256SUMS.txt'
$pattern = '^([a-fA-F0-9]{64})\s+\*?' + [regex]::Escape($installer) + '$'
$entry = @(Select-String -LiteralPath $checksums -Pattern $pattern -CaseSensitive)
if ($entry.Count -ne 1) { throw "Expected exactly one checksum for $installer." }
$sha = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash
if ($entry[0].Matches[0].Groups[1].Value -ine $sha) { throw "Checksum mismatch: $installer." }

$out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $out) { throw 'Choose a new directory for the manifest files.' }
New-Item -ItemType Directory -Path $out | Out-Null
$common = @"
PackageIdentifier: $id
PackageVersion: $version
"@
$schemaVersion = '1.6.0'
@"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.version.$schemaVersion.schema.json
$common
DefaultLocale: en-US
ManifestType: version
ManifestVersion: $schemaVersion
"@ | Set-Content -LiteralPath (Join-Path $out "$id.yaml") -Encoding utf8NoBOM

@"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.installer.$schemaVersion.schema.json
$common
InstallerType: nullsoft
Scope: user
InstallModes:
- interactive
- silent
Installers:
- Architecture: x64
  InstallerUrl: $repo/releases/download/v$version/$installer
  InstallerSha256: $sha
ManifestType: installer
ManifestVersion: $schemaVersion
"@ | Set-Content -LiteralPath (Join-Path $out "$id.installer.yaml") -Encoding utf8NoBOM

@"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.defaultLocale.$schemaVersion.schema.json
$common
PackageLocale: en-US
Publisher: Tsuki-hash
PackageName: Remova
PackageUrl: $repo
PublisherSupportUrl: $repo/issues
License: MIT
LicenseUrl: $repo/blob/v$version/LICENSE
ShortDescription: Windows app uninstaller and disk space analysis tool.
ManifestType: defaultLocale
ManifestVersion: $schemaVersion
"@ | Set-Content -LiteralPath (Join-Path $out "$id.locale.en-US.yaml") -Encoding utf8NoBOM

Write-Host "Created WinGet manifests for $version in $out."
