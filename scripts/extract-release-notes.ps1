# Build the GitHub Release body from the CHANGELOG section that matches the release tag.
# docs/ is not committed, so the workflow cannot read a curated per-release notes file from the
# checkout; CHANGELOG.md is the single published source. An absent or empty section fails the job,
# because otherwise the Release would silently fall back to GitHub-generated notes (a raw commit list).
# Usage: pwsh -NoProfile -File scripts/extract-release-notes.ps1 [-Tag v1.1.1]
param([string]$Tag = "", [switch]$CheckDownloadNotes, [switch]$Unsigned, [switch]$UpdaterAssets,
  [ValidatePattern('^[a-fA-F0-9]{40}$')][string]$Commit)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if ($Commit) {
  $actualCommit = (git rev-parse HEAD).Trim()
  if ($LASTEXITCODE -ne 0 -or $actualCommit -cne $Commit) {
    Write-Error "release notes must be read from the verified commit $Commit, not $actualCommit"
  }
  $changelogText = git show "${Commit}:CHANGELOG.md"
  if ($LASTEXITCODE -ne 0) { Write-Error "cannot read CHANGELOG.md from commit $Commit" }
  $lines = @($changelogText -split '\r?\n')
} else {
  $lines = @(Get-Content "CHANGELOG.md")
}
if (-not $Tag) { $Tag = $env:GITHUB_REF_NAME }
if ($Tag -notmatch '^v?([0-9]+\.[0-9]+\.[0-9]+)$') {
  Write-Error "cannot resolve a release tag from '$Tag' (expected vX.Y.Z or GITHUB_REF_NAME)"
}
$ver = $Matches[1]

# Accept an optional `v` prefix so a `## [v1.2.1]` heading cannot pass
# check-versions (v?-tolerant) yet fail notes extraction (exact-match).
$headPattern = '^## \[v?' + [regex]::Escape($ver) + '\]'
$start = -1
for ($i = 0; $i -lt $lines.Count; $i++) {
  if ($lines[$i] -match $headPattern) { $start = $i; break }
}
if ($start -lt 0) {
  Write-Error "CHANGELOG.md has no '## [$ver]' section - add it before releasing $Tag."
}

$end = $lines.Count
for ($i = $start + 1; $i -lt $lines.Count; $i++) {
  if ($lines[$i] -match '^## ') { $end = $i; break }
}

$body = @()
if ($lines[$start] -match '^## \[v?[0-9.]+\]\s*-?\s*(.*)$') {
  $date = $Matches[1].Trim()
  $body += if ($date -and $date -ne "Unreleased") { "## Remova $ver ($date)" } else { "## Remova $ver" }
} else {
  $body += $lines[$start]
}
# Guard the slice: an empty section would make `..` count downwards and re-emit the heading.
if ($end - $start -gt 1) { $body += $lines[($start + 1)..($end - 1)] }

$text = ($body -join "`n").Trim()
# A heading alone is not a Release body — require real section content.
$rest = ($body | Select-Object -Skip 1) -join "`n"
if (-not $text -or -not $rest.Trim()) {
  Write-Error "CHANGELOG '## [$ver]' section is empty - refusing to publish an empty Release body."
}
if ($CheckDownloadNotes) {
  . "$PSScriptRoot/release-notes-policy.ps1"
  Assert-ReleaseDownloadNotes -Body $text -Version $ver -Unsigned:$Unsigned
  Assert-ReleaseUpdatePromise -Body $text -UpdaterAssets $UpdaterAssets.IsPresent
}

$outDir = ".release-notes"
if (-not (Test-Path $outDir)) { $null = New-Item -ItemType Directory -Path $outDir }
$outFile = Join-Path $outDir "$Tag.md"
Set-Content -Path $outFile -Value $text -Encoding utf8 -NoNewline

Write-Host "Release body written: $outFile ($(($text -split "`n").Count) lines)"
exit 0
