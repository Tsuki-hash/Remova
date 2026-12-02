# Smoke-check Vite production output after `npm run build`.
# Usage: pwsh -NoProfile -File scripts/smoke-dist.ps1
$ErrorActionPreference = "Stop"
$here = if ($PSScriptRoot) { $PSScriptRoot } else { Split-Path -Parent $MyInvocation.MyCommand.Path }
$root = Split-Path -Parent $here
$dist = Join-Path $root "dist"
$index = Join-Path $dist "index.html"

if (-not (Test-Path $index)) {
  Write-Error "smoke-dist FAILED: missing $index (run npm run build first)"
}
$html = Get-Content $index -Raw
# Vite emits local module scripts, stylesheets and module preloads into the entry document.
function Assert-DistAsset([string]$resource) {
  if ([string]::IsNullOrWhiteSpace($resource) -or $resource -match '^(?:[a-z][a-z\d+.-]*:|//)') { throw "Invalid dist asset $resource" }
  $path = [uri]::UnescapeDataString(($resource -split '[?#]', 2)[0]).TrimStart('/')
  $file = [IO.Path]::GetFullPath((Join-Path $dist $path))
  if (!$file.StartsWith("$dist$([IO.Path]::DirectorySeparatorChar)", [StringComparison]::OrdinalIgnoreCase) -or
      !(Test-Path -LiteralPath $file -PathType Leaf)) { throw "Missing dist entry asset: $resource" }
}
$entries = @()
$modules = 0
foreach ($tag in [regex]::Matches($html, '(?is)<(?:script|link)\b[^>]*>')) {
  $attributes = @{}
  foreach ($attr in [regex]::Matches($tag.Value, '(?is)\s([\w-]+)\s*=\s*(?:"([^"]*)"|''([^'']*)''|([^\s>]+))')) {
    $attributes[$attr.Groups[1].Value] = ($attr.Groups[2..4].Value -join '')
  }
  if ($tag.Value -match '^<script\b' -and $attributes.type -eq 'module') {
    $resource = $attributes.src
    $modules++
  } elseif ($tag.Value -match '^<link\b' -and $attributes.rel -in 'stylesheet','modulepreload') {
    $resource = $attributes.href
  } else { continue }
  if (!$resource -or $resource -match '^(?:[a-z][a-z\d+.-]*:|//)') {
    throw "Expected a bundled local entry asset in $($tag.Value)"
  }
  Assert-DistAsset $resource
  if ($tag.Value -match '^<script\b') { $entries += ($resource -replace '^(?:\./|/)', '') }
}
if (!$modules) { throw 'Missing module entry in dist/index.html' }
$manifest = Get-Content -LiteralPath (Join-Path $dist '.vite/manifest.json') -Raw | ConvertFrom-Json -AsHashtable
$entry = $manifest['index.html']
if (!$entry.isEntry -or $entry.file -cnotin $entries) { throw 'The Vite manifest and HTML module entry differ.' }
foreach ($chunk in $manifest.Values) {
  Assert-DistAsset $chunk.file
  foreach ($asset in @($chunk.css) + @($chunk.assets)) {
    if ($null -ne $asset) { Assert-DistAsset $asset }
  }
  foreach ($dependency in @($chunk.imports) + @($chunk.dynamicImports)) {
    if ($null -ne $dependency -and !$manifest.Contains($dependency)) { throw "Missing manifest dependency: $dependency" }
  }
}
Write-Host "smoke-dist OK: HTML, module graph and assets" -ForegroundColor Green
