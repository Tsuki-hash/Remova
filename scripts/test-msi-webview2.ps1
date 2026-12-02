# Read the packaged MSI tables and evaluate its install decision without modifying the host.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Package)

$ErrorActionPreference = 'Stop'
$installer = New-Object -ComObject WindowsInstaller.Installer
$path = (Get-Item -LiteralPath $Package).FullName
$database = $installer.OpenDatabase($path, 0)
function Read-Row([string]$Query, [int]$Count) {
    $view = $database.OpenView($Query)
    try {
        [void]$view.Execute()
        $row = $view.Fetch()
        if (!$row) { throw 'Missing MSI runtime metadata.' }
        foreach ($column in 1..$Count) { $row.StringData($column) }
        if ($view.Fetch()) { throw 'Unexpected duplicate MSI runtime metadata.' }
    } finally { [void]$view.Close() }
}

$locator = @(Read-Row "SELECT ``Root``, ``Key``, ``Name``, ``Type`` FROM ``RegLocator`` WHERE ``Signature_`` = 'Webview2VersionMachine'" 4)
$signature = Read-Row "SELECT ``Signature_`` FROM ``AppSearch`` WHERE ``Property`` = 'REMOVA_MACHINE_WEBVIEW2_VERSION'" 1
if ($signature -cne 'Webview2VersionMachine' -or $locator[0] -ne '2' -or
    $locator[1] -ine 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -or
    $locator[2] -ine 'pv' -or $locator[3] -ne '2') {
    throw 'MSI must look up the machine WebView2 version in the 32-bit registry view.'
}
$type = [int](Read-Row "SELECT ``Type`` FROM ``CustomAction`` WHERE ``Action`` = 'InvokeBootstrapper'" 1)
if (($type -band 3072) -ne 3072 -or ($type -band 192)) {
    throw 'The deferred bootstrapper must run as the machine account and wait for success.'
}
$condition = Read-Row "SELECT ``Condition`` FROM ``InstallExecuteSequence`` WHERE ``Action`` = 'InvokeBootstrapper'" 1
$session = $installer.OpenPackage($path, 1)
foreach ($case in @(
    @{ name = 'No machine version'; version = ''; remove = ''; expected = 1 }
    @{ name = 'Zero machine version'; version = '0.0.0.0'; remove = ''; expected = 1 }
    @{ name = 'Valid machine version'; version = '158.0.0.1'; remove = ''; expected = 0 }
    @{ name = 'Uninstall without runtime'; version = ''; remove = 'ALL'; expected = 0 }
)) {
    $session.Property('REMOVA_MACHINE_WEBVIEW2_VERSION') = $case.version
    $session.Property('REMOVE') = $case.remove
    if ($session.EvaluateCondition($condition) -ne $case.expected) { throw "Unexpected decision for $($case.name)." }
    Write-Host "$($case.name) passed"
}
