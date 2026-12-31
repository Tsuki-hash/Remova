# Worker for a newly created, non-administrative account on the packaging runner.
param(
    [Parameter(Mandatory)][string]$Sid,
    [Parameter(Mandatory)][ValidateSet('fresh','upgrade','upgrade163','other')][string]$Scenario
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
    if ($Scenario -eq 'upgrade163') { $folder = Join-Path $env:LOCALAPPDATA 'Remova 升级测试' }
    $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Remova'
    if ((Test-Path -LiteralPath $folder) -or (Test-Path -LiteralPath $key) -or
        (Test-Path -LiteralPath 'HKCU:\Software\remova\Remova')) { throw 'Expected a new profile.' }
    $inputs = Get-Content -Raw -LiteralPath "$PSScriptRoot/inputs.json" | ConvertFrom-Json
    function Assert-Probe($Exe, $Hash, $Expected) {
        if ((Get-FileHash $Exe).Hash -ine $Hash) { throw 'Unexpected installed executable.' }
        $actual = Get-InstalledChannel $Exe
        if ($actual -ne $Expected) { throw "Expected status $Expected, got $actual on $Exe." }
        $actual
    }
    if ($Scenario -eq 'other') {
        $installed = Join-Path $inputs.machine 'remova.exe'
        $msi = Assert-Probe $installed $inputs.msi $(if ($inputs.signed) {46} else {43})
        $copy = Join-Path $env:LOCALAPPDATA 'Remova.exe'
        Copy-Item -LiteralPath $installed -Destination $copy
        $null = Assert-Probe $copy $inputs.msi 42
        $zip = "$PSScriptRoot/portable.zip"
        if ((Get-FileHash $zip).Hash -ine $inputs.zip) { throw 'Portable package changed.' }
        Expand-Archive -LiteralPath $zip -DestinationPath $folder
        $app = Join-Path $folder 'Remova.exe'
        $portable = Assert-Probe $app $inputs.portable $(if ($inputs.signed) {47} else {43})
        Rename-Item -LiteralPath "$folder/PORTABLE.txt" -NewName 'saved.txt'
        $null = Assert-Probe $app $inputs.portable 41
        Rename-Item -LiteralPath "$folder/saved.txt" -NewName 'PORTABLE.txt'
        $null = Assert-Probe $app $inputs.portable $portable
        "Installed other $($inputs.version) msi=$msi portable=$portable copies=42/41" | Set-Content -LiteralPath $log
        exit 0
    }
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
    $options = $manual
    if ($Scenario -eq 'upgrade') {
        $source = $inputs.manual
        Install-CheckedPackage $source.exe.name $source.exe.hash $source.version $manual
    }
    if ($Scenario -eq 'upgrade163') {
        $source = $inputs.previous
        $machine = Join-Path $inputs.machine 'remova.exe'
        $null = Assert-Probe $machine $source.msi.executable 46
        $archive = Join-Path $PSScriptRoot $source.zip.name
        if ((Get-FileHash -LiteralPath $archive).Hash -ine $source.zip.hash) { throw 'Source ZIP changed.' }
        $portableDir = Join-Path $env:LOCALAPPDATA 'Remova Portable'
        Expand-Archive -LiteralPath $archive -DestinationPath $portableDir
        $portableApp = Join-Path $portableDir 'Remova.exe'
        $null = Assert-Probe $portableApp $source.zip.executable 47
        Install-CheckedPackage $source.exe.name $source.exe.hash $source.version $manual
        $null = Assert-Probe "$folder/remova.exe" $source.exe.executable 40
        $options = @('/S','/NS','/UPDATE')
    }
    Install-CheckedPackage 'candidate.exe' $inputs.package $inputs.version $options
    $result = Assert-InstalledChannel $folder $inputs.executable $inputs.signed
    "Installed $Scenario $($inputs.version) $result" | Set-Content -LiteralPath $log
    if ($Scenario -eq 'upgrade163') {
        $null = Assert-Probe $machine $source.msi.executable 46
        $null = Assert-Probe $portableApp $source.zip.executable 47
        "Verified $($source.version) exe=40 msi=46 portable=47" | Add-Content -LiteralPath $log
    }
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
