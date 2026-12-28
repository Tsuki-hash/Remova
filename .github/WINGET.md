# WinGet distribution

The package identifier is `Tsuki-hash.Remova`. Submit only the x64 per-user NSIS installer.
The [1.6.0 manifest set](../manifests/t/Tsuki-hash/Remova/1.6.0/) is the metadata template.
Leave MSI and portable downloads on the [release page](https://github.com/Tsuki-hash/Remova/releases).

## Verify a public release

1. Run **Actions → Verify WinGet distribution → Run workflow** from `main`. Enter
   the published version without a leading `v`. This manual workflow checks
   the public tag, asset URLs, GitHub digests and the installer's SHA-256
   against `SHA256SUMS.txt`. It takes the UTC release date from GitHub.
2. Review the job log. The workflow uses a disposable Windows VM, installs a
   pinned WinGet client and allows local manifests only in that VM. A new
   standard account tests direct NSIS installation and removal with `/S`,
   then the default and silent WinGet installation paths. Check the registration,
   version, scope and NSIS channel marker. Never run the installation probes on a workstation.
3. Check the separate result for `winget uninstall --silent`. Version 1.6.0
   registers an interactive uninstall command only. The two manifest switches
   apply to installation. A warning for silent removal must be disclosed
   separately, even when the install checks passed.
4. Download `WinGet-manifests` and review all four YAML files under
   `manifests/t/Tsuki-hash/Remova/<version>/`. Verify both localizations,
   the installer registration and release URLs. If installer metadata changes,
   update the generator and the tests before submitting the new version.
5. Follow the [community checklist](https://github.com/microsoft/winget-pkgs/blob/master/doc/FirstContribution.md).
   Check for existing versions and open submissions, then submit only those
   four files in one PR to `microsoft/winget-pkgs`. The workflow never opens
   PRs, changes a release or requests repository write permissions.

## Local validation without installation

Use the official EXE and checksums from the same release. Choose a new output folder.
The optional release date must match the public release. Use the actual published
version if the checkout has moved on.

```powershell
./scripts/export-winget-manifest.ps1 -ReleaseDirectory D:/release/assets -OutputDirectory D:/release/winget/1.6.0 -Version 1.6.0 -ReleaseDate 2026-12-27
winget validate --manifest D:/release/winget/1.6.0
```

## Future submissions

After the first version is accepted, a separately approved submission job could
consume the verified files using [WinGetCreate submit](https://github.com/microsoft/winget-create/blob/main/doc/submit.md).
Use a protected environment with approval and expose the dedicated
`WINGET_CREATE_GITHUB_TOKEN` secret only to that step. The [WinGetCreate token guide](https://github.com/microsoft/winget-create/blob/main/doc/token.md)
specifies a classic PAT with `public_repo`. No fork deletion permission is needed.
Never pass the token on the command line. The verification workflow requires no
personal token or update signing secrets.
