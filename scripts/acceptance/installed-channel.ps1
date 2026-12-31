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
