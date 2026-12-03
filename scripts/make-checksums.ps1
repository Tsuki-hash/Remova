# Generate SHA256SUMS.txt for release artifacts (same format as v1.3.1).
param(
    [string]$BundleRoot = (Join-Path (Split-Path -Parent $PSScriptRoot) "src-tauri\target\release\bundle"),
    [string]$Output = "",
    [ValidatePattern('^\d+\.\d+\.\d+$')]
    [string]$Version = (Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '../src-tauri/tauri.conf.json') | ConvertFrom-Json).version,
    [switch]$Flat
)
$ErrorActionPreference = "Stop"
$packages = @(
    "nsis/Remova_${Version}_x64-setup.exe"
    "msi/Remova_${Version}_x64_zh-CN.msi"
    "portable/Remova_${Version}_x64-portable.zip"
)
$files = foreach ($package in $packages) {
    $relative = if ($Flat) { Split-Path -Leaf $package } else { $package }
    $path = Join-Path $BundleRoot $relative
    if (!(Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing release artifact: $relative." }
    Get-Item -LiteralPath $path
}
$lines = $files |
    Sort-Object Name |
    ForEach-Object {
        $hash = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $($_.Name)"
    }
$target = if ($Output) { $Output } else { Join-Path $BundleRoot "SHA256SUMS.txt" }
Set-Content -LiteralPath $target -Value $lines -Encoding ascii
Write-Host "Wrote $target ($($files.Count) artifacts)"
