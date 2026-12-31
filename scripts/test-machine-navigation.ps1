# The disposable standard account can have an invisible desktop. Read its actual
# Remova accessibility tree independently of desktop visibility.
function Initialize-TestUserEnvironment {
    # Start-Process -Credential can carry the launching account's environment
    # into a process whose access token and loaded registry hive are different.
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    try { $sid = $identity.User.Value } finally { $identity.Dispose() }
    $key = "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$sid"
    $path = Get-ItemPropertyValue -LiteralPath $key -Name ProfileImagePath -ErrorAction Stop
    $directory = Get-Item -LiteralPath ([Environment]::ExpandEnvironmentVariables($path)) -ErrorAction Stop
    $env:USERPROFILE = $directory.FullName
    $env:LOCALAPPDATA = Join-Path $directory.FullName 'AppData\Local'
    $env:APPDATA = Join-Path $directory.FullName 'AppData\Roaming'
    $env:HOMEDRIVE = $directory.Root.FullName.TrimEnd('\')
    $env:HOMEPATH = $directory.FullName.Substring($env:HOMEDRIVE.Length)
}

function Test-MachineNavigation([string]$Exe, [string]$Version, [string]$Node, [string]$PrivateProfile, [switch]$CheckReminder) {
    . (Join-Path $PSScriptRoot 'acceptance/acceptance-common.ps1')
    if (Test-AcceptanceElevated) { throw 'A standard account is required for the isolated WebView check.' }
    $path = (Get-Item -LiteralPath $Exe).FullName
    if (!(Test-AcceptanceExecutablePath $path) -or (Get-Process -Name Remova -ErrorAction SilentlyContinue)) {
        throw 'An isolated Remova executable is required.'
    }
    $start = [Diagnostics.ProcessStartInfo]::new($path)
    $start.UseShellExecute = $false
    $start.WorkingDirectory = Split-Path $path
    if ($PrivateProfile) {
        # For a local fixture the caller supplies a new empty directory.
        $profile = (New-Item -ItemType Directory -Path $PrivateProfile -ErrorAction Stop).FullName
        $start.Environment['WEBVIEW2_USER_DATA_FOLDER'] = $profile
    } else {
        if ([Environment]::UserName -cnotmatch '^RemovaTest[0-9a-f]{8}$') {
            throw 'Use a fresh profile outside the disposable CI account.'
        }
        # Use the ordinary per-user data location under the secondary logon.
        $profile = Join-Path $env:LOCALAPPDATA 'app.remova.desktop'
        $temp = [IO.Directory]::CreateDirectory((Join-Path $env:LOCALAPPDATA 'Temp')).FullName
        $start.Environment['TEMP'] = $start.Environment['TMP'] = $temp
    }
    $start.Environment['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS'] = '--remote-debugging-address=127.0.0.1 --remote-debugging-port=0 --force-renderer-accessibility'
    $pin = [IO.File]::Open($path, 'Open', 'Read', 'Read')
    try {
        $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($pin)).ToLowerInvariant()
        $observedVersion = [Diagnostics.FileVersionInfo]::GetVersionInfo($path).ProductVersion
        if (!(Test-AcceptanceExecutableVersion $observedVersion $Version)) { throw 'Installed version differs.' }
        $time = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
        $process = [Diagnostics.Process]::Start($start)
        try {
            if (Get-AcceptanceProcessElevation $process) { throw 'A standard account is required.' }
            $arguments = @($profile, $time)
            if ($CheckReminder) { $arguments += 'reminder' }
            & $Node (Join-Path $PSScriptRoot 'test-installed-navigation.mjs') @arguments
            if ($LASTEXITCODE -ne 0 -or $process.HasExited) {
                $details = if ($process.HasExited) { "exit code $($process.ExitCode)" } else { "pid $($process.Id), window $($process.MainWindowHandle)" }
                $browserCount = @(Get-Process -Name msedgewebview2 -ErrorAction SilentlyContinue |
                    Where-Object SessionId -eq ([Diagnostics.Process]::GetCurrentProcess().SessionId)).Count
                throw "Installed WebView observation failed ($details; profile exists: $(Test-Path -LiteralPath $profile); WebView processes in session: $browserCount)."
            }
            if ($process.MainModule.FileName -ine $path) { throw 'Unexpected installed executable path.' }
            Write-Host "Standard account verified installed Remova navigation, SHA-256 $hash."
        } finally { Close-RemovaTestProcess $process }
    } finally { $pin.Dispose() }
}
