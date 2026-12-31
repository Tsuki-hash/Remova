# Package a portable Remova zip from the built release binary.
# Usage: pwsh -NoProfile -File scripts/package-portable.ps1
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
# Match the executable lookup in smoke-app.ps1 because Cargo may emit either case.
$exeCandidates = @(
  (Join-Path $root "src-tauri\target\release\remova.exe"),
  (Join-Path $root "src-tauri\target\release\Remova.exe")
)
$exe = $exeCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $exe) {
  Write-Error "Build first: npm run tauri build. Looked for: $($exeCandidates -join ', ')"
}
$ver = (Get-Content (Join-Path $root "package.json") -Raw | ConvertFrom-Json).version
$outDir = Join-Path $root "src-tauri\target\release\bundle\portable"
New-Item -ItemType Directory -Force -Path $outDir | Out-Null
$stage = Join-Path $outDir "Remova-$ver"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $stage | Out-Null
Copy-Item $exe (Join-Path $stage "Remova.exe")
# The portable zip is a standalone distribution: the project licence and the
# third-party notices must travel with it, not only live in the source tree.
foreach ($doc in @('LICENSE', 'THIRD-PARTY-NOTICES.md')) {
    $src = Join-Path $root $doc
    if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
        throw "Portable package is missing required distribution file: $doc"
    }
    Copy-Item -LiteralPath $src -Destination (Join-Path $stage $doc)
}
# Use the same versioned marker as the native portable updater.
$template = [IO.File]::ReadAllText((Join-Path $root 'src-tauri/windows/PORTABLE.txt'))
[IO.File]::WriteAllText((Join-Path $stage 'PORTABLE.txt'), $template.Replace("`r`n","`n").Replace('{version}', $ver))
$zip = Join-Path $outDir "Remova_${ver}_x64-portable.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path "$stage\*" -DestinationPath $zip
# Remove the temporary package contents after creating the ZIP.
Remove-Item $stage -Recurse -Force
Write-Host "Wrote $zip"
