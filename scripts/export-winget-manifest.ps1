# Export a single version using the reviewed WinGet metadata as the template.
# WinGet submission is paused after two validation failures (NSIS elevation guard conflict, MSI root cause undetermined).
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
$installer = "Remova_${Version}_x64_zh-CN.msi"
$setup = Join-Path $ReleaseDirectory $installer
$checksums = Join-Path $ReleaseDirectory 'SHA256SUMS.txt'
$pattern = '^([a-fA-F0-9]{64})\s+\*?' + [regex]::Escape($installer) + '$'
$entry = @(Select-String -LiteralPath $checksums -Pattern $pattern -CaseSensitive)
if ($entry.Count -ne 1) { throw "Expected exactly one checksum for $installer." }
$sha = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash
if ($entry[0].Matches[0].Groups[1].Value -ine $sha) { throw "Checksum mismatch: $installer." }

# WiX generates a new ProductCode for each package. Read the actual, verified
# release database without starting an installer session or running actions.
function Read-WinGetMsiIdentity([string]$Path) {
    $engine = New-Object -ComObject WindowsInstaller.Installer
    $database = $engine.OpenDatabase($Path, 0)
    $view = $database.OpenView('SELECT * FROM Property')
    $fields = @{}
    try {
        $view.Execute()
        while ($record = $view.Fetch()) {
            $fields[$record.StringData(1)] = $record.StringData(2)
        }
    } finally { $view.Close() }

    if ($database.SummaryInformation(0).Property(7) -notmatch '^x64;' -or
        $fields.ProductName -cne 'Remova' -or $fields.Manufacturer -cne 'remova' -or
        $fields.ProductVersion -cne $Version -or $fields.ProductLanguage -cne '2052' -or
        $fields.ALLUSERS -cne '1' -or $fields.ARPSYSTEMCOMPONENT -eq '1' -or
        $fields.UpgradeCode -cne '{AC8D7886-974F-5F69-9E26-3D9A91851DAB}' -or
        $fields.ProductCode -cnotmatch '\A\{[0-9A-F]{8}(?:-[0-9A-F]{4}){3}-[0-9A-F]{12}\}\z' -or
        $fields.ProductCode -eq $fields.UpgradeCode -or [guid]$fields.ProductCode -eq [guid]::Empty) {
        throw 'MSI metadata does not match the expected Remova machine installer.'
    }
    return $fields
}
$identity = Read-WinGetMsiIdentity (Get-Item -LiteralPath $setup).FullName
if ((Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash -cne $sha) { throw 'MSI changed during verification.' }

# Keep static fields and translations in the reviewed manifest set.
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
            '^(  |    )ProductCode: ' { "$($Matches[1])ProductCode: '$($identity.ProductCode)'" }
            '^    UpgradeCode: '    { "    UpgradeCode: '$($identity.UpgradeCode)'" }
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
