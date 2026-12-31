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
        & "$tools/light.exe" -nologo -sval -cultures:zh-cn -ext WixUIExtension -ext WixUtilExtension -loc "$render/locale.wxl" -out "$prefix.msi" "$prefix.wixobj" | Out-Host
        if ($LASTEXITCODE) { throw 'Machine fixture linking failed.' }
    }
}

function Test-MachineDirectoryGuard([string]$Msi, [string]$UserFolder, [string]$Stage) {
    $installer = New-Object -ComObject WindowsInstaller.Installer
    $installer.UILevel = 2
    $separate = Join-Path $Stage 'separate-machine'
    foreach ($mode in 'silent', 'wizard') {
        foreach ($target in $UserFolder, ($UserFolder.ToUpperInvariant() + '\'), $separate) {
            # Use only the locally generated product. The restricted session skips custom actions.
            $session = $installer.OpenPackage($Msi, 0)
            try {
                if ($mode -eq 'silent') { $session.Property('INSTALLDIR') = $target }
                foreach ($action in 'AppSearch', 'CostInitialize', 'FileCost', 'CostFinalize') {
                    if ($session.DoAction($action) -ne 1) { throw "Directory fixture failed at $action." }
                }
                if ($session.Property('REMOVA_USER_DIR').TrimEnd('\') -ine $UserFolder) {
                    throw 'The machine installer missed the current-user registration.'
                }
                # The wizard applies its choice after costing, via SetTargetPath.
                if ($mode -eq 'wizard') { $session.TargetPath('INSTALLDIR') = $target }
                $code = $session.DoAction('CheckInstallDirectory')
                if ($code -ne 1) { throw "Directory action failed ($code) in $mode." }
                if (($session.Property('RemovaDirConflict') -ceq '1') -ne ($target -ine $separate)) {
                    throw "Incorrect $mode decision for $target."
                }
            } finally {
                [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($session)
            }
        }
    }
    Write-Host 'Verified wizard and silent directory decisions for the user folder, its alias and a separate target.'
}

function Get-MachineSetupArguments([string]$Verb, [string]$Msi, [string]$Log, [string]$InstallDir) {
    # PowerShell can hash a path with mixed separators that msiexec cannot install.
    $packagePath = (Get-Item -LiteralPath $Msi -ErrorAction Stop).FullName
    $arguments = @($Verb, ('"{0}"' -f $packagePath), '/qn', '/norestart')
    if ($Log) { $arguments += @('/l*v', ('"{0}"' -f [IO.Path]::GetFullPath($Log))) }
    if ($InstallDir) { $arguments += ('INSTALLDIR="{0}"' -f [IO.Path]::GetFullPath($InstallDir)) }
    $arguments
}

function Invoke-MachineSetup([string]$Verb, [string]$Msi, [string]$Log, [string]$InstallDir, [switch]$ExpectConflict) {
    $arguments = Get-MachineSetupArguments $Verb $Msi $Log $InstallDir
    $p = Start-Process -FilePath "$env:SystemRoot/System32/msiexec.exe" -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
    try {
        if ($ExpectConflict) {
            if ($p.ExitCode -ne 1603 -or !(Select-String -LiteralPath $Log -SimpleMatch 'RejectSharedDirectory' -Quiet)) {
                throw "Shared installation directory was not rejected by the MSI guard ($($p.ExitCode))."
            }
            return
        }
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
