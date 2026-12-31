function Test-UnsignedInstallers([string]$BundleDir, [string]$Version) {
    $states = @()
    foreach ($name in @("Remova_${Version}_x64-setup.exe", "Remova_${Version}_x64_zh-CN.msi")) {
        $signature = Get-AuthenticodeSignature -LiteralPath (Join-Path $BundleDir $name)
        if ($signature.Status -ne 'NotSigned' -and
            ($signature.Status -ne 'Valid' -or !$signature.SignerCertificate)) {
            throw "Could not determine the signing mode of $name. Authenticode status: $($signature.Status)."
        }
        $states += $signature.Status
    }
    if ($states[0] -ne $states[1]) { throw 'The installers must use the same Authenticode signing mode.' }
    return $states[0] -eq 'NotSigned'
}

# The published promise that a current-user NSIS install can install later
# signed releases inside Remova only holds when the build embedded the updater
# public key, which is exactly when the release ships the updater assets. A
# manual release must therefore not carry the promise, and a signed release
# must state the precondition instead of implying it for every channel.
function Assert-ReleaseUpdatePromise([string]$Body, [bool]$UpdaterAssets) {
    # Only visible prose counts. Formatting and spacing must not change the
    # update capability promised to the reader, nor hide its precondition.
    $visible = [regex]::Replace($Body, '(?s)<!--.*?(?:-->|$)', '')
    $normalized = [regex]::Replace($visible, '[\s*_`~]', '')
    if (!$normalized.Contains('可在Remova中安装后续')) { return }
    if (!$UpdaterAssets) {
        throw 'Release notes promise in-app update installation, but this release ships no updater assets and embeds no update public key.'
    }
    if (!$normalized.Contains('该构建已嵌入更新公钥')) {
        throw 'Release notes must state that in-app updates require a build with the embedded update public key.'
    }
}

function Assert-ReleaseDownloadNotes([string]$Body, [string]$Version, [switch]$Unsigned) {
    $lines = $Body -split '\r?\n'
    $expected = @(
        '### 下载与校验'
        ''
        '从此发布页下载所选发行包和 `SHA256SUMS.txt`。在下载目录打开 PowerShell，将示例文件名替换为实际下载的 EXE、MSI 或 ZIP 文件名。'
        ''
        '```powershell'
        "Get-FileHash -LiteralPath '.\Remova_${Version}_x64-setup.exe' -Algorithm SHA256"
        '```'
        ''
        '将输出的 Hash 与 `SHA256SUMS.txt` 中同名文件的摘要比对。一致后再运行安装程序或解压便携版。'
    )
    # The instructions must be visible at the start of the release, after its
    # optional Markdown heading. Tokens in comments or later examples do not count.
    $index = 0
    if ($lines[0] -cne $expected[0] -and $lines[0] -match '^#{1,6} [^<]+$') { $index++ }
    while ($index -lt $lines.Count -and !$lines[$index].Trim()) { $index++ }
    if ($Unsigned) {
        $notices = @(
            '本版提供未签名安装包，更新请手动下载。Windows 可能显示发布者或 SmartScreen 提示。',
            '本版提供未签名 Windows 安装包。Windows 可能显示发布者或 SmartScreen 提示。'
        )
        if ($index + 1 -ge $lines.Count -or $lines[$index].TrimEnd() -cnotin $notices -or $lines[$index + 1].Trim()) {
            throw 'Release notes must start with the download verification instructions and the applicable unsigned notice.'
        }
        $index += 2
    }
    foreach ($line in $expected) {
        if ($index -ge $lines.Count -or $lines[$index].TrimEnd() -cne $line) {
            throw 'Release notes must start with the download verification instructions and the applicable unsigned notice.'
        }
        $index++
    }
}

# Read-only post-edit check. Use the publication returned by release-approval.ps1
# in Verify mode and the attachment hashes from that same verified envelope.
function Assert-CorrectedNotes($Before, $Current, $Publication, [string]$Tag,
    [string]$ApprovedCommit, [string]$CurrentCommit, $Hashes) {
    if ($ApprovedCommit -cnotmatch '^[a-f0-9]{40}$' -or $ApprovedCommit -cne $CurrentCommit -or
        !$Before.id -or $Before.id -ne $Current.id -or !$Hashes.Count) {
        throw 'Notes correction changed the release or tag identity.'
    }
    foreach ($release in @($Before, $Current)) {
        if ($release.tag_name -cne $Tag -or $release.name -cne $Publication.name -or
            $release.draft -ne $false -or $release.prerelease -ne $Publication.prerelease -or
            $release.assets.Count -ne $Hashes.Count) {
            throw 'Notes correction changed release metadata or attachment count.'
        }
    }
    $bodyHash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData(
        [Text.Encoding]::UTF8.GetBytes($Current.body))).ToLowerInvariant()
    if ($Publication.body_sha256 -cne $bodyHash) { throw 'Notes correction lacks approval for the exact public body.' }
    foreach ($name in $Hashes.Keys) {
        $old = @($Before.assets | Where-Object name -CEQ $name)
        $new = @($Current.assets | Where-Object name -CEQ $name)
        if ($old.Count -ne 1 -or $new.Count -ne 1 -or !$old[0].id -or $old[0].id -ne $new[0].id -or
            $old[0].digest -cne $new[0].digest -or $new[0].digest -cne "sha256:$($Hashes[$name])") {
            throw "Notes correction changed an attachment or lacks a matching digest for $name."
        }
    }
}
