$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$root = Split-Path -Parent $PSScriptRoot
$configuration = Get-Content -Raw -LiteralPath (Join-Path $root 'rust-toolchain.toml')
$channel = [regex]::Match($configuration, '(?m)^channel\s*=\s*"(\d+\.\d+\.\d+)"\s*$').Groups[1].Value
$profile = [regex]::Match($configuration, '(?m)^profile\s*=\s*"(minimal|default|complete)"\s*$').Groups[1].Value
$componentList = [regex]::Match($configuration, '(?m)^components\s*=\s*\[([^\r\n]+)\]').Groups[1].Value
$components = @([regex]::Matches($componentList, '"([a-z0-9-]+)"') | ForEach-Object { $_.Groups[1].Value })
if (!$channel -or !$profile -or !$components.Count) { throw 'Expected a fixed Rust toolchain, profile, and components.' }

$arguments = @('toolchain', 'install', $channel, '--profile', $profile, '--no-self-update')
foreach ($component in $components) { $arguments += '--component', $component }
rustup @arguments
Push-Location -LiteralPath $root
try {
    $active = rustc --version
    if ($active -notmatch ('^rustc ' + [regex]::Escape($channel) + '\s')) {
        throw "Expected the repository Rust toolchain, got $active."
    }
    $active
} finally { Pop-Location }
