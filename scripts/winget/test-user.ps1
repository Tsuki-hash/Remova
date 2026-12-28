param([Parameter(Mandatory)][string]$Version, [Parameter(Mandatory)][string]$ExpectedSid)
$ErrorActionPreference = 'Stop'
$me = [Security.Principal.WindowsIdentity]::GetCurrent()
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:HOST_TYPE -cne 'github-hosted' -or
    $me.User.Value -cne $ExpectedSid -or [Environment]::UserName -cnotmatch '^Wg[a-f0-9]{12}$' -or
    [Security.Principal.WindowsPrincipal]::new($me).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Expected the disposable standard account.'
}

$log = Join-Path $PSScriptRoot 'result\status.txt'
function Record-Step([string]$Message) { Add-Content -LiteralPath $log -Value $Message }

try {
    . "$PSScriptRoot\test-machine-navigation.ps1"
    Initialize-TestUserEnvironment
    $env:TEMP = $env:TMP = Join-Path $env:LOCALAPPDATA 'Temp'
    $null = New-Item -ItemType Directory -Path $env:TEMP -Force
    $folder = Join-Path $env:LOCALAPPDATA 'Remova'
    $key = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\Remova'
    $exe = Join-Path $folder 'remova.exe'
    $marker = Join-Path $folder '.remova-install-channel'
    $remove = Join-Path $folder 'uninstall.exe'
    $manifest = Join-Path $PSScriptRoot 'manifest'
    $setup = Join-Path $PSScriptRoot 'setup.exe'
    $installer = Get-Content -Raw "$manifest\Tsuki-hash.Remova.installer.yaml"
    $sha = (Get-FileHash -LiteralPath $setup).Hash
    if ($installer -cnotmatch "(?m)^  InstallerSha256: $sha\r?$" -or
        (Test-Path "HKCU:\$key") -or (Test-Path "HKLM:\$key") -or (Test-Path $folder)) {
        throw 'Expected a clean account and a matching installer.'
    }
    function Test-Installed {
        $entry = Get-ItemProperty -LiteralPath "HKCU:\$key"
        if ($entry.DisplayName -cne 'Remova' -or $entry.Publisher -cne 'remova' -or
            $entry.DisplayVersion -cne $Version -or $entry.UninstallString -ine "`"$remove`"" -or
            (Test-Path "HKLM:\$key") -or !(Test-Path $exe -PathType Leaf) -or
            !(Test-Path $remove -PathType Leaf) -or (Get-Content -Raw $marker).Trim() -cne 'nsis-current-user-v1') {
            throw 'Wrong installation scope, registration or files.'
        }
        Record-Step "HKCU Remova / remova / $Version. QuietUninstallString present = $([bool]$entry.QuietUninstallString)"
    }
    function Test-Removed {
        for ($i=0; $i -lt 60; $i++) {
            if (!(Test-Path "HKCU:\$key") -and !(Test-Path $exe) -and !(Test-Path $marker) -and !(Test-Path $remove)) {
                Record-Step 'Verified removal of the executable, uninstaller, marker and registration.'
                return
            }
            Start-Sleep -Milliseconds 500
        }
        throw 'Removal did not finish.'
    }
    function Invoke-Probe([string]$File, [string[]]$Options, [int]$Seconds = 90) {
        $params = @{}
        if ($File -ieq $client) {
            $params.RedirectStandardOutput = "$PSScriptRoot\result\winget.out"
            $params.RedirectStandardError = "$PSScriptRoot\result\winget.err"
        }
        $p = Start-Process -FilePath $File -ArgumentList $Options -WindowStyle Hidden -PassThru @params
        try {
            if (!$p.WaitForExit($Seconds * 1000)) { $p.Kill($true); throw 'Timed out waiting for the process.' }
            if ($p.ExitCode -ne 0) {
                foreach ($path in $params.Values) {
                    Get-Content -LiteralPath $path | Where-Object { $_.Trim() } |
                        Select-Object -First 8 | ForEach-Object { Record-Step "WinGet output: $_" }
                }
                throw "Exit code $($p.ExitCode)"
            }
        } finally { $p.Dispose() }
    }
    Record-Step 'Standard account, direct setup.exe /S'
    Invoke-Probe $setup @('/S')
    Test-Installed
    Record-Step 'Direct uninstall.exe /S'
    Invoke-Probe $remove @('/S')
    Test-Removed

    Record-Step 'Register WinGet in the standard profile'
    $client = & powershell.exe -NoProfile -NonInteractive -File "$PSScriptRoot\register-client.ps1" 2>> $log
    if ($LASTEXITCODE) { throw 'WinGet registration failed.' }
    Invoke-Probe $client @('--version')
    $common = @('--manifest', "`"$manifest`"", '--disable-interactivity')
    foreach ($mode in 'default', 'silent') {
        $options = @('install') + $common
        if ($mode -ceq 'silent') { $options += '--silent' }
        Record-Step "WinGet local manifest install ($mode)"
        Invoke-Probe $client $options
        Test-Installed
        if ($mode -ceq 'default') {
            Invoke-Probe $remove @('/S')
            Test-Removed
        }
    }
    # ARP may expose only an interactive uninstall command. Report this
    # separately from unattended install and the direct /S probe.
    Record-Step 'WinGet uninstall --silent'
    try {
        Invoke-Probe $client (@('uninstall') + $common + @('--silent', '--accept-source-agreements')) 45
        Test-Removed
        Record-Step 'WinGet silent uninstall passed.'
    } catch {
        Record-Step "::warning::WinGet silent uninstall not confirmed. $($_.Exception.Message)"
    }
    exit 0
} catch {
    Record-Step "Failure on line $($_.InvocationInfo.ScriptLineNumber). $($_.Exception.Message)"
    exit 1
}
