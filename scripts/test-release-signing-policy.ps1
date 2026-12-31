# Exercise release policy in an isolated fixture tree. No build, real keys, or network.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$temp = Join-Path ([IO.Path]::GetTempPath()) ('remova-release-policy-test-' + [Guid]::NewGuid().ToString('N'))
$names = @('SIGNPATH_ENABLED', 'SIGNPATH_API_TOKEN', 'SIGNPATH_ORGANIZATION_ID', 'SIGNPATH_PROJECT_SLUG',
    'SIGNPATH_SIGNING_POLICY_SLUG', 'SIGNPATH_CERTIFICATE_THUMBPRINT', 'TAURI_UPDATER_PUBLIC_KEY',
    'TAURI_SIGNING_PRIVATE_KEY', 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD', 'UPDATER_SIGNING_ENABLED',
    'ALLOW_UNSIGNED_RELEASE', 'GITHUB_OUTPUT', 'GITHUB_REF_NAME', 'GITHUB_REPOSITORY')
$saved = @{}
foreach ($name in $names) { $saved[$name] = [Environment]::GetEnvironmentVariable($name) }
$passed = 0
$policyState = @{ SignCalls = 0; VerifyCalls = 0; FailVerification = $false; SignTargets = @(); VerifyTargets = @() }
function Assert-PrivateKeysCleared {
    foreach ($name in @('TAURI_SIGNING_PRIVATE_KEY', 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD')) {
        if ($null -ne [Environment]::GetEnvironmentVariable($name)) { throw 'Signing credentials remained in the environment.' }
    }
}
function Assert-Throws([scriptblock]$Call, [string]$Expected) {
    try { & $Call } catch {
        if ($_.Exception.Message -notlike "*$Expected*") { throw }
        return
    }
    throw "Expected failure containing: $Expected"
}
. "$PSScriptRoot/acceptance/webview2-signature.ps1"
function Get-AuthenticodeSignature([string]$LiteralPath) {
    if ($LiteralPath -cne 'webview2-fixture.exe') { throw 'Expected the literal fixture path.' }
    $fixtureSignature
}
$publisher = [pscustomobject]@{ Name = 'Microsoft Corporation'; Subject = 'CN=Microsoft Corporation' }
$publisher | Add-Member ScriptMethod GetNameInfo {
    param($kind, $forIssuer)
    if ($kind -ne 'SimpleName' -or $forIssuer) { throw 'Expected the signer simple name.' }
    $this.Name
}
$fixtureSignature = [pscustomobject]@{ Status = 'Valid'; SignerCertificate = $publisher }
Assert-WebView2InstallerSignature 'webview2-fixture.exe'
$publisher.Name = 'Other Publisher'
Assert-Throws { Assert-WebView2InstallerSignature 'webview2-fixture.exe' } 'valid Microsoft Corporation signature'
$publisher.Name = 'Microsoft Corporation'
$fixtureSignature.Status = 'NotTrusted'
Assert-Throws { Assert-WebView2InstallerSignature 'webview2-fixture.exe' } 'valid Microsoft Corporation signature'
Remove-Item Function:Get-AuthenticodeSignature
$passed += 3
& {
    . "$PSScriptRoot/release-notes-policy.ps1"
    $fixtures = @{
        'Remova_1.3.0_x64-setup.exe' = 'NotSigned'
        'Remova_1.3.0_x64_zh-CN.msi' = 'NotSigned'
    }
    function Get-AuthenticodeSignature([string]$LiteralPath) {
        $status = $fixtures[[IO.Path]::GetFileName($LiteralPath)]
        if (!$status) { throw 'Unexpected installer fixture path.' }
        [pscustomobject]@{
            Status = $status
            SignerCertificate = if ($status -eq 'Valid') { $publisher }
        }
    }
    if (!(Test-UnsignedInstallers $temp '1.3.0')) { throw 'Expected two unsigned installers.' }
    $fixtures['Remova_1.3.0_x64_zh-CN.msi'] = 'Valid'
    Assert-Throws { Test-UnsignedInstallers $temp '1.3.0' } 'same Authenticode signing mode'
    $fixtures['Remova_1.3.0_x64-setup.exe'] = 'Valid'
    if (Test-UnsignedInstallers $temp '1.3.0') { throw 'Expected two signed installers.' }
    $fixtures['Remova_1.3.0_x64-setup.exe'] = 'HashMismatch'
    Assert-Throws { Test-UnsignedInstallers $temp '1.3.0' } 'HashMismatch'
}
$passed += 4
# Stubs verify orchestration only. Real cryptographic verification has its own regression.
function npx {
    if ($args.Count -ne 6 -or ($args[0..4] -join ' ') -cne 'tauri signer sign --app-version 1.3.0' -or
        -not (Test-Path -LiteralPath $args[-1] -PathType Leaf)) { throw 'Invalid updater signing arguments.' }
    $policyState.SignCalls++
    $policyState.SignTargets += [IO.Path]::GetFullPath($args[-1])
    Set-Content -LiteralPath "$($args[-1]).sig" -Value 'fixture-signature' -NoNewline
    $global:LASTEXITCODE = 0
}
function cargo {
    # PowerShell consumes the standalone -- when dispatching to a function stub.
    if ($args.Count -ne 9 -or $args[8] -cne '1.3.0' -or ($args[0..3] -join ' ') -cne 'run --quiet --locked --manifest-path' -or
        ($args[5..6] -join ' ') -cne '--bin verify_update' -or
        [IO.Path]::GetFullPath($args[4]) -cne [IO.Path]::GetFullPath((Join-Path $temp 'src-tauri/Cargo.toml')) -or
        -not (Test-Path -LiteralPath "$($args[7]).sig" -PathType Leaf)) { throw 'Invalid updater verification arguments.' }
    $policyState.VerifyCalls++
    $policyState.VerifyTargets += [IO.Path]::GetFullPath($args[7])
    $global:LASTEXITCODE = if ($policyState.FailVerification) { 1 } else { 0 }
}
try {
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $null) }
    New-Item -ItemType Directory -Path (Join-Path $temp 'scripts') -Force | Out-Null
    foreach ($file in @('prepare-signed-release.ps1', 'finalize-signed-release.ps1', 'verify-authenticode.ps1')) {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination (Join-Path $temp 'scripts')
    }
    Set-Content -LiteralPath (Join-Path $temp 'package.json') -Value '{"version":"1.3.0"}'
    $packet = [byte[]]::new(42)
    $packet[0] = 69; $packet[1] = 100
    $keyText = "untrusted comment: release policy test`n" + [Convert]::ToBase64String($packet)
    $env:TAURI_UPDATER_PUBLIC_KEY = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($keyText))
    # The structural gate reads the packet header. This fixture exercises
    # only policy; the separate signature test uses cryptographic keys.
    $secretPacket = [byte[]]::new(158)
    [Text.Encoding]::ASCII.GetBytes('EdScB2').CopyTo($secretPacket, 0)
    $script:fixturePrivateKey = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes(
        "untrusted comment: release policy fixture`n" + [Convert]::ToBase64String($secretPacket)))
    $env:TAURI_SIGNING_PRIVATE_KEY = $script:fixturePrivateKey
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = 'test-placeholder'
    # This fixture exercises the updater path, so the explicit policy switch is
    # on; configured keys without it are asserted to fail below.
    $env:UPDATER_ENABLED = 'false'
    $env:GITHUB_REF_NAME = 'v1.3.0'
    $env:GITHUB_REPOSITORY = 'Tsuki-hash/Remova'
    $env:GITHUB_OUTPUT = Join-Path $temp 'outputs.txt'
    $prepare = Join-Path $temp 'scripts/prepare-signed-release.ps1'
    # Keys are configured but the security switch is off: this must fail rather
    # than silently re-enabling the updater after an advisory.
    Assert-Throws { & $prepare } 'UPDATER_ENABLED is false'
    $env:UPDATER_ENABLED = 'true'
    & $prepare
    if ((Get-Content -LiteralPath $env:GITHUB_OUTPUT -Raw) -notmatch 'signpath-enabled=false') { throw 'SignPath must default to disabled.' }
    $passed++

    $env:SIGNPATH_ENABLED = 'false'
    $env:SIGNPATH_API_TOKEN = 'leftover-token'
    $env:SIGNPATH_CERTIFICATE_THUMBPRINT = 'invalid-leftover-thumbprint'
    & $prepare
    $passed++

    $env:TAURI_SIGNING_PRIVATE_KEY = ''
    Assert-Throws { & $prepare } 'all three settings'
    $env:TAURI_SIGNING_PRIVATE_KEY = $script:fixturePrivateKey
    $passed++

    & $prepare
    if ((Get-Content -LiteralPath $env:GITHUB_OUTPUT -Raw) -notmatch 'updater-enabled=true') {
        throw 'An explicitly enabled updater must report updater-enabled=true.'
    }
    $passed++

    # Unsigned/manual mode: with none of the updater settings present the
    # release must still be prepared, and it must advertise updater-enabled=false
    # so finalize omits the updater assets instead of failing.
    $savedPublic = $env:TAURI_UPDATER_PUBLIC_KEY
    $savedPrivate = $env:TAURI_SIGNING_PRIVATE_KEY
    $savedPassword = $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD
    $savedPolicy = $env:UPDATER_ENABLED
    $env:UPDATER_ENABLED = 'false'
    [Environment]::SetEnvironmentVariable('TAURI_UPDATER_PUBLIC_KEY', $null)
    [Environment]::SetEnvironmentVariable('TAURI_SIGNING_PRIVATE_KEY', $null)
    [Environment]::SetEnvironmentVariable('TAURI_SIGNING_PRIVATE_KEY_PASSWORD', $null)
    Assert-Throws { & $prepare } 'ALLOW_UNSIGNED_RELEASE'
    $env:ALLOW_UNSIGNED_RELEASE = 'true'
    & $prepare
    if ((Get-Content -LiteralPath $env:GITHUB_OUTPUT -Raw) -notmatch 'updater-enabled=false') {
        throw 'Unsigned/manual mode must report updater-enabled=false.'
    }
    $env:ALLOW_UNSIGNED_RELEASE = $null
    $env:UPDATER_ENABLED = $savedPolicy
    $env:TAURI_UPDATER_PUBLIC_KEY = $savedPublic
    $env:TAURI_SIGNING_PRIVATE_KEY = $savedPrivate
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $savedPassword
    $passed++

    # A passwordless packet has no KDF so a supplied password provides no protection.
    $secretPacket[2] = 0
    $secretPacket[3] = 0
    $env:TAURI_SIGNING_PRIVATE_KEY = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes(
        "untrusted comment: passwordless fixture`n" + [Convert]::ToBase64String($secretPacket)))
    Assert-Throws { & $prepare } 'password-encrypted'
    $env:TAURI_SIGNING_PRIVATE_KEY = $script:fixturePrivateKey
    $passed++

    $env:SIGNPATH_ENABLED = 'true'
    Assert-Throws { & $prepare } 'SIGNPATH_ORGANIZATION_ID'
    $passed++
    foreach ($name in @('SIGNPATH_ORGANIZATION_ID', 'SIGNPATH_PROJECT_SLUG', 'SIGNPATH_SIGNING_POLICY_SLUG')) {
        [Environment]::SetEnvironmentVariable($name, 'test-placeholder')
    }
    Assert-Throws { & $prepare } 'thumbprint'
    $passed++
    $env:SIGNPATH_CERTIFICATE_THUMBPRINT = 'A' * 40
    & $prepare
    if ((Get-Content -LiteralPath $env:GITHUB_OUTPUT -Raw) -notmatch 'signpath-enabled=true') { throw 'Enabled SignPath was not emitted.' }
    $passed++

    $env:SIGNPATH_ENABLED = 'tru'
    Assert-Throws { & $prepare } 'SIGNPATH_ENABLED'
    $passed++
    $env:SIGNPATH_ENABLED = 'false'
    $public = $env:TAURI_UPDATER_PUBLIC_KEY
    $env:TAURI_UPDATER_PUBLIC_KEY = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes('invalid key'))
    Assert-Throws { & $prepare } 'public key'
    $env:TAURI_UPDATER_PUBLIC_KEY = $public
    $passed++

    # finalize drops the private-key material from the environment after
    # signing; restore the fixture keys for the remaining finalize cases.
    $env:TAURI_SIGNING_PRIVATE_KEY = $script:fixturePrivateKey
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = 'test-placeholder'
    $bundle = Join-Path $temp 'src-tauri/target/release/bundle'
    foreach ($kind in @('nsis', 'msi', 'portable')) { New-Item -ItemType Directory -Path (Join-Path $bundle $kind) -Force | Out-Null }
    Set-Content -LiteralPath (Join-Path $bundle 'nsis/Remova_1.3.0_x64-setup.exe') -Value 'unsigned fixture'
    Set-Content -LiteralPath (Join-Path $bundle 'msi/Remova_1.3.0_x64.msi') -Value 'unsigned fixture'
    Set-Content -LiteralPath (Join-Path $bundle 'portable/Remova_1.3.0_x64-portable.zip') -Value 'portable fixture'
    $finalize = Join-Path $temp 'scripts/finalize-signed-release.ps1'
    $policyState.SignCalls = 0; $policyState.VerifyCalls = 0; $policyState.FailVerification = $false
    $env:UPDATER_SIGNING_ENABLED = 'true'
    & $finalize
    Assert-PrivateKeysCleared
    $expectedTargets = @('nsis/Remova_1.3.0_x64-setup.exe', 'msi/Remova_1.3.0_x64.msi', 'portable/Remova_1.3.0_x64-portable.zip') |
        ForEach-Object { [IO.Path]::GetFullPath((Join-Path $bundle $_)) } | Sort-Object
    if (($policyState.SignTargets | Sort-Object) -join '|' -cne ($expectedTargets -join '|') -or
        ($policyState.VerifyTargets | Sort-Object) -join '|' -cne ($expectedTargets -join '|')) {
        throw 'Signing and verification must each cover the exact NSIS, MSI and portable targets once.'
    }
    $manifest = Join-Path $bundle 'latest.json'
    $json = Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json
    if ($policyState.SignCalls -ne 3 -or $policyState.VerifyCalls -ne 3) { throw 'Expected three signed packages.' }
    foreach ($channel in 'nsis', 'msi', 'portable') {
        $entry = $json.platforms."windows-x86_64-$channel"
        $file = (Get-ChildItem (Join-Path $bundle $channel) -File | Where-Object Extension -ne '.sig').Name
        if ($entry.signature -cne 'fixture-signature' -or !$entry.url.EndsWith("/v1.3.0/$file")) { throw "Incorrect $channel platform." }
    }
    $passed++

    Remove-Item -LiteralPath $manifest
    $env:SIGNPATH_ENABLED = 'true'
    $env:TAURI_SIGNING_PRIVATE_KEY = $script:fixturePrivateKey
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = 'test-placeholder'
    Assert-Throws { & $finalize } 'Authenticode'
    Assert-PrivateKeysCleared
    if (Test-Path -LiteralPath $manifest) { throw 'Unsigned Windows binaries were published with SignPath enabled.' }
    $passed++

    $env:SIGNPATH_ENABLED = 'false'
    $policyState.FailVerification = $true
    $env:UPDATER_SIGNING_ENABLED = 'true'
    $env:TAURI_SIGNING_PRIVATE_KEY = $script:fixturePrivateKey
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = 'test-placeholder'
    Assert-Throws { & $finalize } 'Updater signature does not match'
    Assert-PrivateKeysCleared
    if (Test-Path -LiteralPath $manifest) { throw 'Invalid updater signature produced a release manifest.' }
    $passed++

    # Unsigned/manual mode: no updater settings means no signing calls and no
    # updater assets, but the installers themselves must still be accepted.
    $env:UPDATER_SIGNING_ENABLED = 'false'
    $policyState.SignCalls = 0; $policyState.VerifyCalls = 0; $policyState.FailVerification = $false
    Set-Content -LiteralPath "$($bundle)/nsis/Remova_1.3.0_x64-setup.exe.sig" -Value 'stale'
    & $finalize
    if ($policyState.SignCalls -ne 0 -or $policyState.VerifyCalls -ne 0) {
        throw 'Unsigned/manual mode must not call the updater signer.'
    }
    if (Test-Path -LiteralPath $manifest) { throw 'Unsigned/manual mode must not publish latest.json.' }
    if (Test-Path -LiteralPath "$($bundle)/nsis/Remova_1.3.0_x64-setup.exe.sig") {
        throw 'Unsigned/manual mode must remove stale signature sidecars.'
    }
    $passed++
    Write-Host "OK: $passed release policy cases passed (no build or packaging)."
} finally {
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $saved[$name]) }
    $resolved = [IO.Path]::GetFullPath($temp)
    $parent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\') + '\'
    if ($resolved.StartsWith($parent, [StringComparison]::OrdinalIgnoreCase) -and
        [IO.Path]::GetFileName($resolved) -match '^remova-release-policy-test-[a-f0-9]{32}$' -and
        (Test-Path -LiteralPath $resolved)) { Remove-Item -LiteralPath $resolved -Recurse -Force }
}
