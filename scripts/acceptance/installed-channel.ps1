# Wait only on the exact process started here. Never stop a user's running app.
function Invoke-ChannelProcess([string]$File, [string[]]$Arguments, [int]$Timeout, [string]$Label) {
    $probe = Start-Process -FilePath $File -ArgumentList $Arguments -WindowStyle Hidden -PassThru
    try {
        if (!$probe.WaitForExit($Timeout)) {
            try { $probe.Kill() } catch [System.InvalidOperationException] {
                if (!$probe.HasExited) { throw }
            }
            if (!$probe.WaitForExit(10000)) { throw "$Label could not be stopped." }
            throw "$Label timed out."
        }
        return $probe.ExitCode
    } finally { $probe.Dispose() }
}

function Get-InstalledChannel([string]$Exe) {
    Invoke-ChannelProcess $Exe @('--check-update-channel') 15000 'Installed channel check'
}

# For disposable runner installs only. The ordinary user matrix only calls Get-InstalledChannel.
function Assert-InstalledChannel([string]$Directory, [string]$ExpectedHash, [bool]$SignedUpdates) {
    $exe = Join-Path $Directory 'remova.exe'
    $marker = Join-Path $Directory '.remova-install-channel'
    foreach ($path in @($Directory, $exe, $marker)) {
        if ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw 'Expected a plain installed directory and files.'
        }
    }
    if ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ine $ExpectedHash) {
        throw 'The installed application differs from the checked payload.'
    }
    $saved = [IO.File]::ReadAllBytes($marker)
    if ([Text.Encoding]::ASCII.GetString($saved) -cne 'nsis-current-user-v1') { throw 'Invalid initial marker.' }
    $expected = if ($SignedUpdates) { 40 } else { 43 }
    $first = Get-InstalledChannel $exe
    if ($first -ne $expected) { throw "Installed channel returned $first, expected $expected." }
    if (!$SignedUpdates) { return "manual status=$first" }
    # Move the original marker aside so a failure never overwrites its contents.
    $held = "$marker.$([guid]::NewGuid().ToString('N'))"
    [IO.File]::Move($marker, $held)
    try {
        $stream = [IO.File]::Open($marker, 'CreateNew', 'Write', 'None')
        try { $stream.WriteByte(0) } finally { $stream.Dispose() }
        $invalid = Get-InstalledChannel $exe
        if ($invalid -ne 45) { throw "Incorrect marker returned $invalid, expected 45." }
    } finally {
        [IO.File]::Move($held, $marker, $true)
    }
    $restored = Get-InstalledChannel $exe
    if ($restored -ne 40) { throw "Restored marker returned $restored, expected 40." }
    return "signed status=$first/$invalid/$restored"
}

# Published packages and their installed payloads are separate identities.
# Keep the manual transition as an independent regression.
function Get-UpgradeSources([string]$TargetVersion) {
    $sources = @(
        @{
            version = '1.6.2'
            exe = @{ name = 'Remova_1.6.2_x64-setup.exe'; hash = '377967e921d23951edc5a1d286cdaceeb48f41073b4b064fe1e1e106b7a0e8b2' }
            msi = @{ name = 'Remova_1.6.2_x64_zh-CN.msi'; hash = '9f83a4df9ea3ed3e0761470c3e5651fb3045524a02d7cfe5fae77b8807000d46' }
        }
        @{
            version = '1.6.3'
            exe = @{
                name = 'Remova_1.6.3_x64-setup.exe'
                hash = '9bb605deaaeb5c4234176393d8969edbe51afb09736c4ff0508662a685451180'
                executable = 'b9345ce1edddc5f049927f4940a60bcad6250ba9bce5d052be369f1426fc88d6'
            }
            msi = @{
                name = 'Remova_1.6.3_x64_zh-CN.msi'
                hash = 'f4a921181bb560ef9c0ecd5d5b485f68472bd89f6cf5569aaa1ab23931720cb3'
                executable = '726557ae216590ac94547a8a247119ba94f461a17a470e09bba674b3f82d239a'
            }
            zip = @{
                name = 'Remova_1.6.3_x64-portable.zip'
                hash = '273f4f4af5ba7b8847736819822eb297c217cfd1d0eddf7c91ce9f195a4a8248'
                executable = '45b25060b12e127b4d04ddea881ea50bc1d5b90f6a5e63b213698e3f40cf1fd6'
            }
        }
    )
    foreach ($source in $sources) {
        if ($TargetVersion -cnotmatch '^\d+\.\d+\.\d+$' -or [version]$TargetVersion -le [version]$source.version) {
            throw "Expected a newer target than $($source.version)."
        }
    }
    $sources
}

function Assert-PortableLayout([string]$ArchivePath, [string]$Version, [string]$Template) {
    $archive = [IO.Compression.ZipFile]::OpenRead($ArchivePath)
    try {
        $files = @('Remova.exe','LICENSE','THIRD-PARTY-NOTICES.md','PORTABLE.txt')
        if ($archive.Entries.Count -ne $files.Count) { throw 'Unexpected portable file count.' }
        foreach ($name in $files) {
            $entry = $archive.GetEntry($name)
            $limit = if ($name -ceq 'Remova.exe') { 128MB } else { 8MB }
            if (!$entry -or $entry.Length -le 0 -or $entry.Length -gt $limit) { throw "Invalid portable entry $name." }
        }
        $expected = [IO.File]::ReadAllText($Template).Replace("`r`n","`n").Replace('{version}', $Version)
        $marker = $archive.GetEntry('PORTABLE.txt').Open()
        try {
            $hash = [Security.Cryptography.SHA256]::HashData($marker)
            $wanted = [Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($expected))
            if ([Convert]::ToHexString($hash) -cne [Convert]::ToHexString($wanted)) { throw 'Unexpected portable version notice.' }
        } finally { $marker.Dispose() }
    } finally { $archive.Dispose() }
}

# Only the temporary standard profile created for the upgrade matrix owns
# this sample. Compare the original bytes after each launch and rollback.
function Get-UpgradeSampleBytes {
    $json = '{"sequence":1,"rows":[{"id":1,"boot":null,"name":"Remova upgrade sample","version":"1","publisher":"Example","source":"HKCU","registry_key":"HKCU\\Software\\RemovaTestSample","install_location":"","aliases":[]}]}'
    return ,([Text.Encoding]::UTF8.GetBytes($json))
}

function New-UpgradeSample([string]$Directory) {
    $folder = [IO.Directory]::CreateDirectory($Directory)
    if ($folder.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Expected a plain test profile.' }
    $file = Join-Path $Directory 'pending-uninstall-reviews.v1.json'
    $stream = [IO.File]::Open($file, 'CreateNew', 'Write', 'None')
    try {
        $bytes = Get-UpgradeSampleBytes
        $stream.Write($bytes, 0, $bytes.Length)
    } finally { $stream.Dispose() }
}

function Assert-UpgradeSample([string]$Directory) {
    $file = Join-Path $Directory 'pending-uninstall-reviews.v1.json'
    $expected = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData((Get-UpgradeSampleBytes)))
    if ((Get-FileHash -LiteralPath $file -ErrorAction Stop).Hash -ine $expected) {
        throw 'The original restart reminder changed.'
    }
}
