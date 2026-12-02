# Build isolated products from the same rendered WiX input as the packaged MSI.
function New-MachinePackages([string]$Repo, [string]$Stage, [string]$Product) {
    if ($Product -cnotmatch '^RemovaSetupFixture-[a-f0-9]{32}$') { throw 'Invalid fixture product.' }
    $render = Join-Path $Repo 'src-tauri/target/release/wix/x64'
    $tools = Join-Path $env:LOCALAPPDATA 'tauri/WixTools314'
    [xml]$doc = Get-Content -Raw -LiteralPath (Join-Path $render 'main.wxs')
    $productNode = $doc.Wix.Product
    $productNode.Name = $productNode.Manufacturer = $Product
    $productNode.UpgradeCode = [guid]::NewGuid().ToString()
    foreach ($item in $doc.SelectNodes('//*[@Guid]')) {
        if ($item.Guid -ne '*') { $item.Guid = [guid]::NewGuid().ToString() }
    }
    foreach ($item in $doc.SelectNodes('//*[@Key]')) {
        if ($item.Key.StartsWith('Software\remova\Remova', [StringComparison]::OrdinalIgnoreCase)) {
            $item.Key = $item.Key.Replace('Software\remova\Remova', "Software\$Product\$Product", [StringComparison]::OrdinalIgnoreCase)
        }
    }
    foreach ($item in $doc.SelectNodes('//*[@Name="Remova" or @Name="Uninstall Remova"]')) {
        $item.Name = $item.Name.Replace('Remova', $Product)
    }
    foreach ($item in $doc.SelectNodes('//*[@Key="System.AppUserModel.ID"]')) { $item.Value = $Product }
    $machineKey = "Software\$Product\$Product\MSI"
    $search = $doc.SelectSingleNode('//*[@Id="PreviousMachineInstallDir"]')
    $store = $doc.SelectSingleNode('//*[@Id="RegistryEntries"]/*[local-name()="RegistryKey"]')
    if ($search.Root -cne 'HKLM' -or $store.Root -cne 'HKLM' -or $search.Key -cne $machineKey -or $store.Key -cne $machineKey) {
        throw 'Rendered MSI must read and write the same machine installation directory.'
    }
    # Keep the release executable so the second account can verify real WebView2 navigation.
    $runtime = $doc.SelectSingleNode('//*[@Id="Webview2VersionMachine"]')
    $action = $doc.SelectSingleNode('//*[@Id="InvokeBootstrapper" and @BinaryKey]')
    if ($runtime.Root -cne 'HKLM' -or $runtime.Win64 -cne 'no' -or $action.Impersonate -cne 'no' -or $action.Return -cne 'check') {
        throw 'The machine fixture requires a machine runtime lookup and a checked machine bootstrapper.'
    }
    $runtime.Key = "Software\$Product\RuntimeProbe"
    foreach ($version in '1.0.0', '1.1.0') {
        $productNode.Version = $version
        $prefix = Join-Path $Stage "machine-$version"
        $doc.Save("$prefix.wxs")
        & "$tools/candle.exe" -nologo -arch x64 -out "$prefix.wixobj" "$prefix.wxs" | Out-Host
        if ($LASTEXITCODE) { throw 'Machine fixture compilation failed.' }
        & "$tools/light.exe" -nologo -sval -ext WixUIExtension -ext WixUtilExtension -loc "$render/locale.wxl" -out "$prefix.msi" "$prefix.wixobj" | Out-Host
        if ($LASTEXITCODE) { throw 'Machine fixture linking failed.' }
    }
}

function Invoke-MachineSetup([string]$Verb, [string]$Msi, [string]$Log, [string]$InstallDir) {
    $arguments = @($Verb, ('"{0}"' -f $Msi), '/qn', '/norestart')
    if ($Log) { $arguments += @('/l*v', ('"{0}"' -f $Log)) }
    if ($InstallDir) { $arguments += ('INSTALLDIR="{0}"' -f $InstallDir) }
    $p = Start-Process -FilePath "$env:SystemRoot/System32/msiexec.exe" -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
    try {
        if ($p.ExitCode -ne 0) { throw "Machine installation $Verb failed with exit code $($p.ExitCode)." }
    } finally { $p.Dispose() }
}

function Read-MachineInstall([string]$Product, [string]$Version, [string]$Folder = (Join-Path ([Environment]::GetFolderPath('ProgramFiles')) $Product)) {
    $entry = @(Get-ItemProperty 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction SilentlyContinue |
        Where-Object { $_.DisplayName -ceq $Product })
    if ($entry.Count -ne 1 -or $entry[0].DisplayVersion -cne $Version -or $entry[0].InstallLocation.TrimEnd('\') -ine $folder) {
        throw "Unexpected machine registration for $Product $Version."
    }
    $saved = Get-ItemPropertyValue -LiteralPath "HKLM:\Software\$Product\$Product\MSI" -Name InstallDir
    if ($saved.TrimEnd('\') -ine $folder) { throw 'MSI recorded the wrong installation directory.' }
    $exe = Join-Path $folder 'remova.exe'
    "$($entry[0].PSChildName) $Version $folder $((Get-FileHash -LiteralPath $exe).Hash)"
}

function Assert-MachineRemoved([string]$Product, [string]$Folder) {
    $entries = @(Get-ItemProperty 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction SilentlyContinue |
        Where-Object { $_.DisplayName -ceq $Product })
    $saved = Get-ItemProperty -LiteralPath "HKLM:\Software\$Product\$Product\MSI" -ErrorAction SilentlyContinue
    if ($entries.Count -or $saved.InstallDir -or (Test-Path -LiteralPath (Join-Path $Folder 'remova.exe'))) {
        throw 'Machine uninstall left the executable or machine registration behind.'
    }
}

function Wait-UserInstallStep($Process, [string]$Output, [string]$Name) {
    $wait = [Diagnostics.Stopwatch]::StartNew()
    while (!(Test-Path -LiteralPath (Join-Path $Output $Name))) {
        if ($Process.HasExited -or $wait.Elapsed.TotalSeconds -gt 180) {
            Get-Content -LiteralPath (Join-Path $Output 'standard.log') -ErrorAction SilentlyContinue | Out-Host
            throw "Standard user did not complete $Name."
        }
        Start-Sleep -Milliseconds 200
    }
}
