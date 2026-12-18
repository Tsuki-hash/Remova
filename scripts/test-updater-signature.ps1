# Regression: actual CLI signatures, the embedded public key, and changed bytes.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$temp = Join-Path ([IO.Path]::GetTempPath()) ("remova-signature-test-" + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $temp | Out-Null
$originalPublic = $env:TAURI_UPDATER_PUBLIC_KEY
$originalPrivate = $env:TAURI_SIGNING_PRIVATE_KEY
$originalPassword = $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD
$originalTargetDir = $env:CARGO_TARGET_DIR
# A developer tree may keep a release patch. It is never read or written here;
# only its digest is compared before and after the run.
$developerPatch = Join-Path $root '.release-signing/tauri.release.json'
$developerPatchHash = if (Test-Path -LiteralPath $developerPatch) {
    (Get-FileHash -LiteralPath $developerPatch -Algorithm SHA256).Hash
} else { $null }
try {
    $key = Join-Path $temp 'test.key'
    $other = Join-Path $temp 'other.key'
    $file = Join-Path $temp 'installer.exe'
    Push-Location $root
    try {
        $output = & npx tauri signer generate --ci --password 'temporary-test-only' --write-keys $key 2>&1
        if ($LASTEXITCODE -ne 0) { throw 'Could not generate temporary test key.' }
        $output = & npx tauri signer generate --ci --password 'temporary-test-only' --write-keys $other 2>&1
        if ($LASTEXITCODE -ne 0) { throw 'Could not generate the second temporary test key.' }
        $env:TAURI_UPDATER_PUBLIC_KEY = (Get-Content -LiteralPath "$key.pub" -Raw).Trim()
        $env:TAURI_SIGNING_PRIVATE_KEY = (Get-Content -LiteralPath $key -Raw).Trim()
        $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = 'temporary-test-only'
        [IO.File]::WriteAllText($file, 'final signed installer fixture')
        $output = & npx tauri signer sign --app-version 1.5.3 $file 2>&1
        if ($LASTEXITCODE -ne 0) { throw 'Could not sign fixture.' }
    } finally { Pop-Location }

    # The gate compares the verification key with the key the app was BUILT
    # with, read next to the crate manifest. Build it from a copy that has no
    # release patch, so a random test key is not mistaken for a mismatch. The
    # shared target directory keeps the dependencies of the main build.
    $isolated = Join-Path $temp 'isolated'
    $null = New-Item -ItemType Directory -Path (Join-Path $isolated 'src-tauri') -Force
    Get-ChildItem -LiteralPath (Join-Path $root 'src-tauri') -Force |
        Where-Object { $_.Name -notin 'target', '.mimosa' } |
        ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $isolated 'src-tauri') -Recurse -Force }
    # The build script resolves the bundled resources relative to the crate.
    foreach ($resource in 'LICENSE', 'THIRD-PARTY-NOTICES.md') {
        $source = Join-Path $root $resource
        if (!(Test-Path -LiteralPath $source)) { throw "Missing build input: $resource." }
        Copy-Item -LiteralPath $source -Destination (Join-Path $isolated $resource) -Force
    }
    $targetDir = if ($originalTargetDir) { $originalTargetDir } else { Join-Path $root 'src-tauri/target' }
    $env:CARGO_TARGET_DIR = $targetDir
    & cargo build --quiet --locked --manifest-path (Join-Path $isolated 'src-tauri/Cargo.toml') --bin verify_update
    if ($LASTEXITCODE -ne 0) { throw 'Could not build the updater signature gate.' }
    $verify = Join-Path $targetDir 'debug/verify_update.exe'

    $output = & $verify $file 1.5.3 2>&1
    if ($LASTEXITCODE -ne 0) { throw 'Correct signature was rejected.' }

    # A patch that names another build key must still be refused.
    $patchDir = Join-Path $isolated '.release-signing'
    $null = New-Item -ItemType Directory -Path $patchDir -Force
    $patch = Join-Path $patchDir 'tauri.release.json'
    $foreign = @{ plugins = @{ updater = @{ pubkey = (Get-Content -LiteralPath "$other.pub" -Raw).Trim() } } } |
        ConvertTo-Json -Depth 4
    [IO.File]::WriteAllText($patch, $foreign)
    $output = & $verify $file 1.5.3 2>&1
    if ($LASTEXITCODE -eq 0 -or ($output -join "`n") -notmatch 'does not match') {
        throw 'A key that differs from the build key was accepted.'
    }
    Remove-Item -LiteralPath $patch -Force
    $output = & $verify $file 1.5.3 2>&1
    if ($LASTEXITCODE -ne 0) { throw 'The gate stopped working after the mismatch sample.' }

    $output = & $verify $file 1.5.4 2>&1
    if ($LASTEXITCODE -eq 0) { throw 'Installer for a different version was accepted.' }
    [IO.File]::AppendAllText($file, 'changed after signing')
    $output = & $verify $file 1.5.3 2>&1
    if ($LASTEXITCODE -eq 0) { throw 'Changed installer bytes were accepted.' }

    if ($developerPatchHash -and
        (Get-FileHash -LiteralPath $developerPatch -Algorithm SHA256).Hash -ne $developerPatchHash) {
        throw 'The test changed the developer release patch.'
    }
    Write-Host 'OK: final bytes accepted; foreign build key, version mismatch and modified installer rejected.'
} finally {
    $env:TAURI_UPDATER_PUBLIC_KEY = $originalPublic
    $env:TAURI_SIGNING_PRIVATE_KEY = $originalPrivate
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $originalPassword
    $env:CARGO_TARGET_DIR = $originalTargetDir
    # The generated absolute directory must remain under the named temp parent.
    $resolved = [IO.Path]::GetFullPath($temp)
    $parent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
    if ($resolved.StartsWith($parent, [StringComparison]::OrdinalIgnoreCase) -and
        [IO.Path]::GetFileName($resolved) -match '^remova-signature-test-[a-f0-9]{32}$') {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
