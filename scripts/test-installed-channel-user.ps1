# Worker for a newly created, non-administrative account on the packaging runner.
param(
    [Parameter(Mandatory)][string]$Sid,
    [Parameter(Mandatory)][ValidateSet('fresh','upgrade')][string]$Scenario
)
$ErrorActionPreference = 'Stop'
$log = Join-Path $PSScriptRoot "output/$Scenario.log"
try {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    try {
        if ($identity.User.Value -cne $Sid -or $identity.Name -notmatch '\\RemovaTest[0-9a-f]{8}$' -or
            ([Security.Principal.WindowsPrincipal]$identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
            throw 'Expected the disposable standard account.'
        }
    } finally { $identity.Dispose() }
    . "$PSScriptRoot/test-machine-navigation.ps1"
    . "$PSScriptRoot/installed-channel.ps1"
    Initialize-TestUserEnvironment
    $env:TEMP = $env:TMP = [IO.Directory]::CreateDirectory((Join-Path $env:LOCALAPPDATA 'Temp')).FullName
    $folder = Join-Path $env:LOCALAPPDATA 'Remova Channel Test'
    $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Remova'
    if ((Test-Path -LiteralPath $folder) -or (Test-Path -LiteralPath $key) -or
        (Test-Path -LiteralPath 'HKCU:\Software\remova\Remova')) { throw 'Expected a new profile.' }
    $inputs = Get-Content -Raw -LiteralPath "$PSScriptRoot/inputs.json" | ConvertFrom-Json
    function Install-CheckedPackage($Name, $Hash, $Version, $Options) {
        $file = Join-Path $PSScriptRoot $Name
        if ((Get-FileHash -LiteralPath $file).Hash -ine $Hash) { throw 'Installer changed before use.' }
        $code = Invoke-ChannelProcess $file $Options 120000 "Installing $Version"
        if ($code -ne 0) { throw "Setup $Version exited with $code." }
        $entry = Get-ItemProperty -LiteralPath $key
        if ($entry.DisplayVersion -cne $Version -or ([string]$entry.InstallLocation).Trim('"') -ine $folder) {
            throw "Unexpected installation registration after setup $Version."
        }
        $actual = (Get-Item -LiteralPath "$folder/remova.exe").VersionInfo.ProductVersion
        if ($actual -notin @($Version, "$Version.0")) { throw "Unexpected product version $actual." }
    }
    $manual = @('/S', '/NS', "/D=$folder")
    if ($Scenario -eq 'upgrade') {
        Install-CheckedPackage 'previous.exe' $inputs.previous '1.6.2' $manual
    }
    Install-CheckedPackage 'candidate.exe' $inputs.package $inputs.version $manual
    $result = Assert-InstalledChannel $folder $inputs.executable $inputs.signed
    "Installed $Scenario $($inputs.version) $result" | Set-Content -LiteralPath $log
    if ($inputs.signed -and $Scenario -eq 'upgrade') {
        # Exercise the actual updater's directory selection without starting the UI.
        Install-CheckedPackage 'candidate.exe' $inputs.package $inputs.version @('/S','/NS','/UPDATE')
        $result = Assert-InstalledChannel $folder $inputs.executable $true
        "Update-mode reinstall $result" | Add-Content -LiteralPath $log
    }
    exit 0
} catch {
    $_ | Out-String | Add-Content -LiteralPath $log
    exit 1
}
