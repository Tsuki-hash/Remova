# Export a single version using the reviewed WinGet metadata as the template.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ReleaseDirectory,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [string]$Version = (Get-Content -Raw -LiteralPath "$PSScriptRoot/../package.json" | ConvertFrom-Json).version,
    [string]$ReleaseDate
)

$ErrorActionPreference = 'Stop'
if ($Version -cnotmatch '\A[0-9]+\.[0-9]+\.[0-9]+\z') { throw 'Expected a stable release version.' }
if ($ReleaseDate) {
    $null = [datetime]::ParseExact($ReleaseDate, 'yyyy-MM-dd', [cultureinfo]::InvariantCulture)
}
$id = 'Tsuki-hash.Remova'
$installer = "Remova_${Version}_x64-setup.exe"
$setup = Join-Path $ReleaseDirectory $installer
$checksums = Join-Path $ReleaseDirectory 'SHA256SUMS.txt'
$pattern = '^([a-fA-F0-9]{64})\s+\*?' + [regex]::Escape($installer) + '$'
$entry = @(Select-String -LiteralPath $checksums -Pattern $pattern -CaseSensitive)
if ($entry.Count -ne 1) { throw "Expected exactly one checksum for $installer." }
$sha = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash
if ($entry[0].Matches[0].Groups[1].Value -ine $sha) { throw "Checksum mismatch: $installer." }

# Keep static fields and translations in the actual manifest set. Only the
# versioned URLs, ARP version, date and installer hash vary between releases.
$baseVersion = '1.6.0'
$source = Join-Path $PSScriptRoot "../manifests/t/Tsuki-hash/Remova/$baseVersion"
$out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $out) { throw 'Choose a new directory for the manifest files.' }
$files = @{}
foreach ($suffix in '', '.installer', '.locale.en-US', '.locale.zh-CN') {
    $name = "$id$suffix.yaml"
    $lines = foreach ($line in Get-Content -LiteralPath (Join-Path $source $name) -Encoding utf8) {
        switch -CaseSensitive -Regex ($line) {
            '^PackageVersion: '     { "PackageVersion: $Version" }
            '^    DisplayVersion: ' { "    DisplayVersion: $Version" }
            '^  InstallerSha256: '  { "  InstallerSha256: $sha" }
            '^ReleaseDate: '        { if ($ReleaseDate) { "ReleaseDate: '$ReleaseDate'" } }
            '^(  InstallerUrl|LicenseUrl|ReleaseNotesUrl): ' { $line.Replace($baseVersion, $Version) }
            default { $line }
        }
    }
    $files[$name] = ($lines -join "`r`n") + "`r`n"
}
New-Item -ItemType Directory -Path $out | Out-Null
foreach ($file in $files.GetEnumerator()) {
    [IO.File]::WriteAllText((Join-Path $out $file.Key), $file.Value, [Text.UTF8Encoding]::new($false))
}
Write-Host "Created WinGet manifests for $Version in $out."
