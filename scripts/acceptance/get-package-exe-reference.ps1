#!/usr/bin/env pwsh
# Read the final candidate payloads without launching or installing them.
param(
    [Parameter(Mandatory)][string]$Artifacts,
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$CandidateVersion,
    [Parameter(Mandatory)][string]$SevenZip,
    [Parameter(Mandatory)][string]$WixDark,
    [switch]$ExecutableOnly
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/acceptance-common.ps1"
. "$PSScriptRoot/webview2-signature.ps1"
$identity = Get-AcceptanceArtifacts $Artifacts $CandidateVersion
if (@($identity.checks | Where-Object { $_.status -ne 'pass' }).Count) {
    throw 'The candidate packages do not match the release checksums.'
}
$SevenZip = (Resolve-Path -LiteralPath $SevenZip).Path
$WixDark = (Resolve-Path -LiteralPath $WixDark).Path
$root = Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')
$distributionHashes = [ordered]@{}
if (!$ExecutableOnly) {
    foreach ($name in @('LICENSE', 'THIRD-PARTY-NOTICES.md')) {
        $distributionHashes[$name] = (Get-FileHash -LiteralPath (Join-Path $root.Path $name) -Algorithm SHA256).Hash.ToLowerInvariant()
    }
}
$base = [IO.Path]::TrimEndingDirectorySeparator((Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).Path)
$scratch = Join-Path $base ('remova-package-exe-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $scratch | Out-Null

function Get-MsiWebView2Binary([xml]$Wix) {
    $action = $Wix.SelectSingleNode("//*[local-name()='CustomAction' and @Id='InvokeBootstrapper']")
    $binary = $Wix.SelectSingleNode("//*[local-name()='Binary' and @Id='MicrosoftEdgeWebview2Setup.exe']")
    $schedule = $Wix.SelectNodes("//*[local-name()='InstallExecuteSequence']/*[local-name()='Custom' and @Action='InvokeBootstrapper']")
    $runtime = $Wix.SelectNodes("//*[local-name()='Property' and @Id='REMOVA_MACHINE_WEBVIEW2_VERSION']/*[local-name()='RegistrySearch']")
    if ($runtime.Count -ne 1 -or $runtime[0].GetAttribute('Root') -cne 'HKLM' -or
        $runtime[0].GetAttribute('Win64') -cnotin @('', 'no') -or
        $runtime[0].GetAttribute('Key') -ine 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -or
        $runtime[0].GetAttribute('Name') -cne 'pv' -or $runtime[0].GetAttribute('Type') -cne 'raw') {
        throw 'The machine MSI must search for WebView2 in the machine registry.'
    }
    if (!$action -or !$binary -or $action.GetAttribute('BinaryKey') -cne $binary.GetAttribute('Id') -or
        $action.GetAttribute('Execute') -cne 'deferred' -or $action.GetAttribute('Impersonate') -cne 'no' -or $action.GetAttribute('Return') -cnotin @('', 'check') -or
        $schedule.Count -ne 1 -or $schedule[0].GetAttribute('Before') -cne 'InstallFinalize' -or
        ($schedule[0].InnerText -replace '\s', '') -cne 'NOTREMOVEAND(NOTREMOVA_MACHINE_WEBVIEW2_VERSIONORREMOVA_MACHINE_WEBVIEW2_VERSION="0.0.0.0")' -or
        $Wix.SelectSingleNode("//*[local-name()='CustomAction' and @Id='DownloadAndInvokeBootstrapper']")) {
        throw 'The MSI must schedule its embedded WebView2 bootstrapper when the runtime is missing and check the exit status.'
    }
    $binary
}

function Get-InstalledPackageExeHash([string]$Channel, [string]$Package, [string]$ExpectedHash) {
    $pin = [IO.File]::Open($Package, 'Open', 'Read', 'Read')
    try {
        if ([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($pin)).ToLowerInvariant() -cne $ExpectedHash) {
            throw "The $Channel installer changed before extraction."
        }
        $out = (New-Item -ItemType Directory -Path (Join-Path $scratch $Channel)).FullName
        $names = @('remova.exe') + @($distributionHashes.Keys)
        if ($Channel -ceq 'nsis') {
            $bootstrapperName = 'MicrosoftEdgeWebview2Setup.exe'
            $payloadNames = if ($ExecutableOnly) { $names } else { $names + $bootstrapperName }
            $include = @($payloadNames | ForEach-Object { "-ir!$_" })
            & $SevenZip e "-o$out" -aou $Package @include | Out-Null
            if ($LASTEXITCODE -ne 0) { throw '7-Zip could not read the NSIS installer.' }
            $files = @(Get-ChildItem -LiteralPath $out -File)
            if ($files.Count -ne $payloadNames.Count) {
                throw 'The NSIS installer must contain exactly one copy of each requested payload.'
            }
            if (!$ExecutableOnly) {
                $bootstrapper = @($files | Where-Object Name -ieq $bootstrapperName)
                if ($bootstrapper.Count -ne 1) { throw 'The NSIS installer must contain one WebView2 bootstrapper.' }
                $file = Get-ExtractedPackageFile $out $bootstrapper[0].FullName
                Assert-WebView2InstallerSignature $file.FullName
            }
        } else {
            $wxs = Join-Path $out 'package.wxs'
            & $WixDark -nologo -x $out $Package -o $wxs | Out-Null
            if ($LASTEXITCODE -ne 0) { throw 'WiX dark could not read the MSI installer.' }
            [xml]$wix = Get-Content -Raw -LiteralPath $wxs
            if (!$ExecutableOnly) {
                $binary = Get-MsiWebView2Binary $wix
                $bootstrapper = Get-ExtractedPackageFile $out ($binary.GetAttribute('SourceFile'))
                Assert-WebView2InstallerSignature $bootstrapper.FullName
            }
            $files = @($wix.SelectNodes("//*[local-name()='File']") | Where-Object { $_.Name -iin $names })
        }
        $hashes = @{}
        foreach ($name in $names) {
            $entries = @($files | Where-Object { $_.Name -ieq $name })
            if ($entries.Count -ne 1) { throw "The $Channel installer must contain one $name payload." }
            $source = if ($Channel -ceq 'msi') {
                $entries[0].GetAttribute('Source')
            } else {
                $entries[0].FullName
            }
            $file = Get-ExtractedPackageFile $out $source
            if ($name -ceq 'remova.exe' -and -not (Test-AcceptanceExecutableVersion $file.VersionInfo.ProductVersion $CandidateVersion)) {
                throw "The $Channel payload does not report the candidate version."
            }
            $hashes[$name] = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($distributionHashes.Contains($name) -and $hashes[$name] -cne $distributionHashes[$name]) {
                throw "The $Channel installer contains unexpected contents for $name."
            }
        }
        $hashes['remova.exe']
    } finally { $pin.Dispose() }
}

function Get-ExtractedPackageFile([string]$Directory, [string]$Path) {
    if (-not [IO.Path]::IsPathFullyQualified($Path)) { $Path = Join-Path $Directory $Path }
    $file = Get-Item -LiteralPath $Path
    if (-not $file.FullName.StartsWith($Directory + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase) -or
        $file.PSIsContainer -or !$file.Length -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Invalid file in the package extraction directory.'
    }
    $file
}

try {
    $reference = [ordered]@{}
    foreach ($channel in $identity.artifacts.Keys) {
        $artifact = $identity.artifacts[$channel]
        $path = (Resolve-Path -LiteralPath (Join-Path $Artifacts $artifact.name)).Path
        $exeHash = if ($channel -ceq 'portable') { Get-PortableExeHash $path $artifact.sha256 $distributionHashes }
            else { Get-InstalledPackageExeHash $channel $path $artifact.sha256 }
        $reference[$channel] = @{ package_sha256 = $artifact.sha256; executable_sha256 = $exeHash }
    }
    $reference | ConvertTo-Json -Depth 3
} finally {
    try {
        $actual = Get-Item -LiteralPath $scratch -Force -ErrorAction Stop
        if (!$actual.PSIsContainer -or !$actual.Parent -or
            [IO.Path]::TrimEndingDirectorySeparator($actual.Parent.FullName) -ne $base -or
            $actual.FullName -ne [IO.Path]::GetFullPath($scratch) -or
            $actual.Name -cnotmatch '^remova-package-exe-[a-f0-9]{32}$' -or
            ($actual.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Unexpected extraction directory identity.'
        }
        Remove-Item -LiteralPath $actual.FullName -Recurse -Force -ErrorAction Stop
    } catch {
        Write-Warning "Could not remove extraction directory '$scratch'. $_"
    }
}
