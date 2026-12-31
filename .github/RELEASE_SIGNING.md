# Release signing

The repository configures application updates and Windows Authenticode independently.

| Release mode | Repository settings |
|---|---|
| Manual download, unsigned Windows installers | `ALLOW_UNSIGNED_RELEASE=true`, `UPDATER_ENABLED=false`, and SignPath disabled. |
| Manual download, Authenticode-signed Windows installers | `ALLOW_UNSIGNED_RELEASE=true`, `UPDATER_ENABLED=false`, and SignPath enabled and configured. |
| Signed application updates | `UPDATER_ENABLED=true` and all three updater signing settings. SignPath is optional. |

For manual downloads the tag workflow withholds the updater public key, signing key and password from both signing steps. The repository can retain those settings for a future signed release. A local manual build must not pass those environment variables: they would embed an updater public key in an unsigned package and ship updater assets that the release does not provide. Keeping the repository variables or a `.release-signing` patch file for a later signed release does not change a manual build as long as no updater environment variable is set for that build.

The legacy `v1.4.0` tag supplies its own manual-download allowance. Later tags use the repository policy above. Authenticode identifies the Windows publisher. An updater signature authenticates an update downloaded by Remova. With no Authenticode signature, Windows can show publisher or SmartScreen warnings.

## Required updater settings

In GitHub repository **Settings → Secrets and variables → Actions**, configure:

| Kind | Name | Value |
| --- | --- | --- |
| Variable | `UPDATER_ENABLED` | `true` after the update dependencies and release policy are reviewed |
| Variable | `TAURI_UPDATER_PUBLIC_KEY` | Entire contents of `updater.key.pub` |
| Secret | `TAURI_SIGNING_PRIVATE_KEY` | Entire contents of the matching `updater.key` |
| Secret | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Non-empty password for the encrypted key |

Generate the key pair once with `pwsh -NoProfile -File scripts/new-updater-key.ps1`.
It writes the encrypted key, public key and password outside the repository to a
directory restricted to the current user and SYSTEM. Back up the key and password
securely. Do not replace the key for each release: installed clients trust the public
key embedded in their version. Do not paste private keys into issues or chat.

For an existing release channel, check the original public key and recovery
copies first. A list of secret names alone cannot verify a key pair. Keep the
private key and password in separate protected backups. The generation helper
passes a password as a process argument and creates a plaintext `password.txt`.
Do not run it in an environment that records those arguments. Use a private,
non-synced `-KeyDirectory` outside the checkout and the application directory.
Move the password to a password manager, check recovery and remove its temporary
plaintext copy. Never include signing material in logs or build artifacts.

### Transition from manual downloads

Versions through 1.6.2 require a manual upgrade. The 1.6.1 and 1.6.2 clients
can misidentify a per-user installation even with the update key present.
Use the [bilingual transition notice](UPDATER_NOTICE.md) after the download
verification steps for 1.6.3 and later releases with signed updates.
Keep the Windows installer warning that does not promise manual updates for
every channel. The update switch controls future tag builds. Keep it unchanged
from the tag build through approval and publication. CI checks the announcement
against the configured mode without reading signing credentials.

Verify manual upgrades from 1.6.0 (no key) and 1.6.2 (key present) in
disposable standard Windows accounts. Check both the original directory
and the NSIS marker. Verify that elevated sessions, unregistered MSI copies
and incomplete portable folders retain the manual path. Check the real in-app
transition once a higher version signed with the same key is available.
The test fixture exercises this sequence with a temporary key.

For the separate WinGet submission, follow the [WinGet verification guide](WINGET.md)
after the release is public.

Updater signatures bind the installer to its application version. After the
Windows installer bytes are final, the workflow signs with `--app-version` and
checks both the public key and the signed version before writing the update manifest.

After building the Windows candidate, rehearse the upgrade in a standard-user
PowerShell. The fixture uses an isolated installation, a loopback feed and a
temporary key. It checks same-version, modified and mislabelled updates before
installing the valid update into the original directory.

```powershell
cargo build --locked --manifest-path src-tauri/Cargo.toml --example update_install_fixture
pwsh -NoProfile -File scripts/test-nsis-maintenance.ps1 -ExpectedToken Standard -UpdaterProbe src-tauri/target/debug/examples/update_install_fixture.exe
```

Leave `SIGNPATH_ENABLED` unset or set it to `false` while no usable SignPath subscription
and certificate are available. Leftover SignPath settings do not activate signing.
Updater-only releases do not require a SignPath account, API token or certificate.

## Enable SignPath later

Set repository variable `SIGNPATH_ENABLED` to exactly `true`, and configure:

| Kind | Name |
| --- | --- |
| Secret | `SIGNPATH_API_TOKEN` |
| Variable | `SIGNPATH_ORGANIZATION_ID` |
| Variable | `SIGNPATH_PROJECT_SLUG` |
| Variable | `SIGNPATH_SIGNING_POLICY_SLUG` |
| Variable | `SIGNPATH_CERTIFICATE_THUMBPRINT` |

The thumbprint is the approved certificate's 40-digit hexadecimal SHA-1 thumbprint.
Configure SignPath artifact configurations `application` and `installers` using the
XML templates in `.github/signpath/`. Replace any older single-executable `application`
configuration before enabling signing. Production signing may require approval of both
signing requests. Confirm the provider's applicable subscription and approval policy.

When enabled, missing settings, failed signing, invalid certificates, unexpected signers
or missing timestamps stop the release. The workflow never silently falls back to
unsigned Windows binaries after SignPath has been enabled.

## Configure release approval signing

The draft publication workflow trusts the RSA public PEM in the GitHub Actions
repository variable `RELEASE_APPROVAL_PUBLIC_KEY`. The release approver keeps the
matching private PEM in a user-restricted directory outside the checkout. Only the
public PEM goes into GitHub. The approval uses RSA-PSS with SHA-256, independently
of the Windows publisher and updater signatures.

Generate a key pair in an existing private directory if no release approval key has
been provisioned. The example refuses to replace existing keys.

```powershell
$keyDir = 'D:/private/remova-release-approval'
$privateKey = Join-Path $keyDir 'approval-private.pem'
$publicKey = Join-Path $keyDir 'approval-public.pem'
if ((Test-Path -LiteralPath $privateKey) -or (Test-Path -LiteralPath $publicKey)) {
    throw 'The release approval key already exists.'
}
$rsa = [Security.Cryptography.RSA]::Create(3072)
try {
    $rsa.ExportPkcs8PrivateKeyPem() | Out-File -LiteralPath $privateKey -Encoding utf8NoBOM -NoClobber
    $rsa.ExportSubjectPublicKeyInfoPem() | Out-File -LiteralPath $publicKey -Encoding utf8NoBOM -NoClobber
} finally {
    $rsa.Dispose()
}
```

Set `RELEASE_APPROVAL_PUBLIC_KEY` to the entire contents of `approval-public.pem`.
The workflow stops if this variable is missing or the signature cannot be verified.

## Release order

For a manual download release, set `ALLOW_UNSIGNED_RELEASE=true` and `UPDATER_ENABLED=false`.
The repository may keep the three updater settings configured, but the manual build
itself must not pass any updater environment variable, and no `.release-signing` patch
may be used for it. Leave SignPath disabled for unsigned Windows packages.
The draft contains NSIS, MSI and portable packages, `SHA256SUMS.txt` and
`SBOM.cdx.json` — five attachments and no updater assets.

1. Verify the tagged commit is reachable from `main` and that the latest `main`
   push CI run for that exact commit passed both `test` and `package`. Validate
   the signing configuration and version.
2. Build the application. A manual build embeds no updater public key; only an
   updater-enabled build does.
3. If enabled, prepare the portable, NSIS and MSI application executables with
   their respective Tauri bundle markers, then sign and verify all three through
   SignPath using the current `application.xml` configuration.
4. Bundle the channel-specific application into each installer. The portable
   executable retains its portable marker.
5. If enabled, sign and verify the final installers through SignPath.
6. Package the portable ZIP. For updater-enabled builds, generate Tauri signatures
   for the final EXE, MSI and ZIP and verify them against the embedded public key
   before generating `latest.json`.
7. Complete smoke checks. Extract the NSIS, MSI and
   portable packages and compare each executable's SHA-256 with its channel's
   verified input. With SignPath enabled, use the verified signed executable.
   Otherwise, use the hash from the pre-bundle channel check in
   `.release-signing/channel-hashes.json`. Before creating the draft, the
   hosted runner checks a fresh per-user installation and an upgrade from
   the pinned 1.6.2 installer under separate standard accounts. Updater builds
   must report 40, 45 and 40 for the original, invalid and restored markers,
   including after an update-mode reinstall. A manual build must report 43.
   A third standard account starts from the published 1.6.3 packages.
   It reopens the installed, upgraded and restored executables, checks
   navigation and the loaded reminder count, and checks the original portable files.
   The fourth standard account checks the MSI upgraded from 1.6.3 (46),
   the complete portable folder (47), an unregistered MSI copy (42) and
   a missing portable marker (41). Manual builds report 43 on valid
   distributions. See the [channel matrix](../scripts/acceptance/README.md)
   for manual and signed update checks. For each MSI upgrade, pass the
   custom directory only at first install and check that the upgrade reuses it. Use
   native absolute paths for both packages. If Windows Installer returns
   1619, check the path passed to msiexec even if the file hash matched.
   The tag workflow uploads the packages, checksums, SBOM and any updater
   assets to a draft GitHub Release.
8. Download the draft attachments together and generate the executable reference
   with [the acceptance tools](../scripts/acceptance/README.md). Review the
   checksums, SBOM, notices, publication mode and [recovery guide](../RECOVERY.md).
   You can also record WebView2 readiness for the portable executable in a
   regular and an elevated PowerShell on the same Windows PC. Keep the pair
   with the executable reference if you run these checks.
9. Confirm the draft starts with download and SHA-256 verification instructions.
   Include the unsigned installer notice when applicable. Save the reviewed draft
   metadata as JSON with `name`, `body`, `prerelease`
   (Boolean) and `make_latest` (`"true"` or `"false"` as a string). Set
   `make_latest` to `"false"` for a prerelease. Prepare the approval with the
   tag, exact commit, executable reference and draft metadata. If both launch
   records are available, include them using `-LaunchRecord`. The signed
   approval records both digests, or an empty object if the checks were omitted.
   With application updates enabled, provide the trusted
   `TAURI_UPDATER_PUBLIC_KEY` repository
   variable to the approval command. It verifies all three signatures and
   checks each platform in `latest.json` against the reviewed URL and signature.

   ```powershell
   $tag = "v$((Get-Content -Raw package.json | ConvertFrom-Json).version)"
   $commit = git rev-parse --verify "refs/tags/$tag^{commit}"
   if ($LASTEXITCODE -ne 0 -or $commit -cnotmatch '^[a-f0-9]{40}$') {
       throw 'Could not resolve the release tag to a commit.'
   }
   ```

   **Manual downloads (five attachments).** After checking the inputs above, use this command for NSIS, MSI, portable ZIP, checksums and SBOM. Leave updater credentials unset.

   ```powershell
   $approval = & ./scripts/release-approval.ps1 -Tag $tag -Commit $commit `
       -BundleDir 'D:/candidate' `
       -PackageExeReference 'D:/acceptance/package-exe-reference.json' `
       -ReleaseMetadataPath 'D:/acceptance/release-metadata.json' `
       -PrivateKeyPath 'D:/private/remova-release-approval/approval-private.pem' -Reviewed
   ```

   **Updater enabled (nine attachments).** Use this variant only with the three detached signatures and the update manifest. Read the repository key and stop if it is missing.

   ```powershell
   $updaterKey = gh variable get TAURI_UPDATER_PUBLIC_KEY --repo Tsuki-hash/Remova
   if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($updaterKey)) {
       throw 'Could not read the repository updater public key.'
   }
   $approval = & ./scripts/release-approval.ps1 -Tag $tag -Commit $commit `
       -BundleDir 'D:/candidate' `
       -PackageExeReference 'D:/acceptance/package-exe-reference.json' `
       -ReleaseMetadataPath 'D:/acceptance/release-metadata.json' `
       -UpdaterPublicKey $updaterKey `
       -PrivateKeyPath 'D:/private/remova-release-approval/approval-private.pem' -Reviewed
   ```

   **Publication requires separate authorization.** Only after the release is approved, use the approval from the chosen procedure in the same shell.

   ```powershell
   gh workflow run publish-release.yml --ref main -f "tag=$tag" -f "approval=$approval"
   ```

   A repository maintainer or administrator dispatches **Publish release draft** from `main`.
   The job applies the same CI gate as the tag workflow and checks the approval,
   tag, attachment bytes, executable digests for all three channels, title, notes
   and publication settings. Changes to the approved title, notes or prerelease
   setting require a fresh approval. The workflow reads the published release
   back and saves the tag, commit, body digest and attachment digests as the
   `release-publication` workflow artifact. If read-back fails after publication,
   inspect the public release before retrying. If the approval includes launch
   records, keep the original pair with the acceptance evidence.

Starting with 1.6.3 the update manifest contains `windows-x86_64-nsis`,
`windows-x86_64-msi` and `windows-x86_64-portable`. Each entry uses its
own package URL and detached signature. Older signed releases keep their
original eight attachments and NSIS-only feed. Existing releases cannot be overwritten.
### Correcting published notes

Keep the original approval, public release JSON, tag commit and attachment digests. Review the exact replacement body and run the same local approval and verification commands against the original files and commit. Store the new approval separately with its actual date. For an earlier correction that lacks this record, verify the current public body and record both dates. Do not rerun the publication workflow for a notes edit.

After an authorized edit, read the public release and tag again. Run `Assert-CorrectedNotes` from `scripts/release-notes-policy.ps1` with the original and current release objects, the verified publication, tag, approved and current commit IDs, and asset hashes from the verified payload. Keep the readback with the approval. A differing body, release ID, tag commit or attachment requires investigation.

For a read-only check, use the original release object in `$before`, the verified attachment directory in `$bundle`, and the new approval JSON string in `$approval`. Set `$mode` to the original updater setting (`'true'` or `'false'`). Use the approved tag and commit. Supply the same extraction tools used for approval if they are outside the default locations.

```powershell
$repo = 'Tsuki-hash/Remova'
$publicKey = (gh variable get RELEASE_APPROVAL_PUBLIC_KEY --repo $repo) -join [Environment]::NewLine
if ($LASTEXITCODE -ne 0 -or !$publicKey) { throw 'Missing approval public key.' }
$publication = & ./scripts/release-approval.ps1 -Tag $tag -Commit $commit `
    -BundleDir $bundle -Repository $repo -UpdaterEnabled $mode `
    -ApprovalJson $approval -PublicKeyPem $publicKey
$payload = [Text.Encoding]::UTF8.GetString(
    [Convert]::FromBase64String(($approval | ConvertFrom-Json).payload)
) | ConvertFrom-Json -AsHashtable
$current = gh api "repos/$repo/releases/tags/$tag" | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Cannot read release.' }
$currentCommit = gh api "repos/$repo/commits/$tag" --jq '.sha'
if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve tag.' }
. ./scripts/release-notes-policy.ps1
Assert-CorrectedNotes $before $current $publication $tag $commit $currentCommit $payload.assets
```

No tags, builds or releases are triggered merely by editing these files.

Run `pwsh -NoProfile -File scripts/test-release-signing-policy.ps1` to check policy
branches without compiling or packaging. The test uses temporary fixture files and
stubbed signing commands; cryptographic signature validation is covered separately
by `scripts/test-updater-signature.ps1`.

## Release incident procedure / 发版事故程序

EN: If a published release is found broken or malicious:

1. **Pull the release**: delete the GitHub Release (keep the tag only if the
   artifact itself is fine and the problem is metadata) or delete both the
   release and the tag when the build must not be downloaded at all.
2. **Announce**: pin an issue describing what is broken, which versions are
   affected, and what users of each channel (NSIS / MSI / portable) should do.
3. **Checksums and replacement version**. Record the original digests for
   unaffected artifacts. For a metadata correction, verify that the attachment
   bytes still match. Publish replacement binaries with a new version and tag,
   fresh checksums and a new approval.
4. **Downgrade guidance**: users may install an older release from the same
   Releases page. Remova does not ship an automatic rollback for the app
   itself — state the last known-good version and link it.
5. **Post-mortem**: record the cause in the next release's notes when it is
   user-relevant.

中文：已发布版本发现损坏或被污染时的处置程序——

1. **撤下发布**：删除 GitHub Release（若问题仅在元数据可保留 tag；构建本身
   不可下载时连 tag 一并删除）。
2. **公告**：置顶 issue 说明损坏内容、受影响版本，以及 NSIS / MSI / 便携包
   三类用户各自应采取的动作。
3. **校验和与替代版本**。记录未受影响产物的原校验和。仅修正元数据时，核对附件字节一致。
   若需替换安装包，用新版本和新标签重新构建，生成校验和并完成新签批。
4. **降级指引**：用户可在 Releases 页下载旧版本。应用本身没有自动回滚——
   公告中给出最后已知可用版本并附链接。
5. **复盘**：与用户相关的结论写入下一个版本的发布说明。
