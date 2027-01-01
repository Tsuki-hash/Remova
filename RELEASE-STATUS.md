# Remova Release Status

## 1.6.4 (published 2027-01-01 UTC)

- **Downloads.** [Remova 1.6.4](https://github.com/Tsuki-hash/Remova/releases/tag/v1.6.4) is the latest Windows x64 release. It includes the per-user EXE, all-users MSI, portable ZIP, checksums, SBOM, three updater signatures and the update manifest. The Windows installers do not carry Authenticode signatures.
- **Verification.** Tag `v1.6.4` now points to `feacfe046e460ddb3aa0fdd232258d3713752e59`. [CI](https://github.com/Tsuki-hash/Remova/actions/runs/53100152986), the [release build](https://github.com/Tsuki-hash/Remova/actions/runs/53103565340) and [publication verification](https://github.com/Tsuki-hash/Remova/actions/runs/53106500019) passed. All nine public files match the approved digests. The manifest URLs and signatures match the packages for all three channels.
- **Reissued on 2027-01-01 at 07:24 UTC.** The original 1.6.4 build from `b9c53e14492e500b0591c12eac9da00a802ef4e3` was withdrawn because a background check could prevent a confirmed update from starting. The version is unchanged. Download fresh checksums and a matching package and [reinstall manually](USAGE.en.md). If 1.6.3 still reports a busy task when idle, use the same manual steps. For rollback, see [recovery](RECOVERY.md) and [1.6.3](https://github.com/Tsuki-hash/Remova/releases/tag/v1.6.3).

## 1.6.3 (published 2026-12-31 UTC)

- **Downloads.** [Remova 1.6.3](https://github.com/Tsuki-hash/Remova/releases/tag/v1.6.3) was released for Windows x64. It includes the per-user EXE, all-users MSI, portable ZIP, SHA-256 checksums, SBOM, three updater signatures and the updater manifest. The Windows installers do not carry Authenticode signatures.
- **Verification.** Tag `v1.6.3` points to `1ee4421ffa0a53706d51fd503a39ea540454d2ed`. [CI](https://github.com/Tsuki-hash/Remova/actions/runs/52944495874), the [signed build](https://github.com/Tsuki-hash/Remova/actions/runs/52993259262) and [publication verification](https://github.com/Tsuki-hash/Remova/actions/runs/52997226930) passed. The public files match the approved digests. All three updater signatures verify. The manifest binds each target to its own package.
- **Upgrades.** From 1.6.2 or earlier, verify and upgrade manually once with the matching package. All three editions can receive later signed updates without changing channels. Start Remova without elevation. Windows may request administrator approval for the MSI. Keep all four portable files together. See the [recovery guide](RECOVERY.md).

## 1.6.2 (published 2026-12-31)

- **Downloads.** [Remova 1.6.2](https://github.com/Tsuki-hash/Remova/releases/tag/v1.6.2) is available for Windows x64. Its eight attachments include NSIS and MSI installers without Authenticode signatures, the portable ZIP, SHA-256 checksums, a software bill of materials, two updater signatures, and the updater manifest.
- **Verification.** Tag v1.6.2 points to commit 618813c8104d54d7591f48e8616fda5d0ae4b402. [CI](https://github.com/Tsuki-hash/Remova/actions/runs/52726662047), the [signed build](https://github.com/Tsuki-hash/Remova/actions/runs/52876218939), and [publication verification](https://github.com/Tsuki-hash/Remova/actions/runs/52879304103) passed. The public downloads match the approved digests. Both updater signatures verify and the manifest points to the current-user NSIS installer.
- **Upgrades.** Use a verified manual download for 1.6.2. The 1.6.1 and 1.6.2 clients can misidentify per-user EXE installations and send updates to the release page. See the [recovery guide](RECOVERY.md).

## 1.6.1 (published 2026-12-30)

- **Downloads.** [Remova 1.6.1](https://github.com/Tsuki-hash/Remova/releases/tag/v1.6.1) is available for Windows x64. The eight attachments include the unsigned Windows NSIS and MSI installers, portable ZIP, SHA-256 checksums, software bill of materials, two updater signatures and the updater manifest.
- **Verification.** Tag `v1.6.1` points to `d4ba64690f61cdac205dfd41883e61a4ba9401d9`. [CI](https://github.com/Tsuki-hash/Remova/actions/runs/52702728665), the [signed build](https://github.com/Tsuki-hash/Remova/actions/runs/52707257312) and the [publication workflow](https://github.com/Tsuki-hash/Remova/actions/runs/52717374520) passed. The public attachments match the approved SHA-256 digests. Both detached signatures verify, and the updater manifest identifies the NSIS installer.
- **Upgrades.** Use a verified manual download for 1.6.1. Continue with a manual upgrade from the 1.6.1 client if it sends you to the release page. See the [recovery guide](RECOVERY.md).

## 1.6.0 (published 2026-12-27)

- **Downloads.** [Remova 1.6.0](https://github.com/Tsuki-hash/Remova/releases/tag/v1.6.0) is available for manual download. Windows x64 users can download the unsigned NSIS installer, MSI installer or portable ZIP. The release includes `SHA256SUMS.txt` and a CycloneDX software bill of materials.
- **Verification.** Tag `v1.6.0` points to `546c1e1d5fc13c9f308e9d7bfe69cd9c8aec2158`. [CI](https://github.com/Tsuki-hash/Remova/actions/runs/52117989798) and the [release build](https://github.com/Tsuki-hash/Remova/actions/runs/52120573817) passed. The same portable executable reached the navigation screen with both standard and administrator privileges. [Publication verification](https://github.com/Tsuki-hash/Remova/actions/runs/52123083765) confirmed the public release and its Latest designation. All five downloads matched the reviewed SHA-256 digests.
- **Upgrades.** Download the package for your current installation channel and verify it against the checksums from the same release. Use separate directories for current-user and machine-wide installations. See the [upgrade and recovery guide](RECOVERY.md) before switching channels or rolling back.

## 1.5.3 (published 2026-12-18)

- **Status.** Tag `v1.5.3` points to `fb4a3f1e2a22c2848b99bf1de44d20d2d94bfd60`. The NSIS installer, MSI installer, and portable ZIP are available for Windows x64 as unsigned downloads. The release also includes `SHA256SUMS.txt` and `SBOM.cdx.json`. [GitHub release](https://github.com/Tsuki-hash/Remova/releases/tag/v1.5.3)
- **Validation.** The tagged commit passed CI testing, packaging, the release build, and publication approval. Manual acceptance of the published release was completed with no issues reported. [CI](https://github.com/Tsuki-hash/Remova/actions/runs/50256847356) · [Release build](https://github.com/Tsuki-hash/Remova/actions/runs/50261793384) · [Publication approval](https://github.com/Tsuki-hash/Remova/actions/runs/50266614402)
- **Upgrades.** Download the package for your existing installation channel and verify its SHA-256 against `SHA256SUMS.txt` from the same release. The current-user NSIS and per-machine MSI installations require separate directories when both are installed. [Recovery guide](RECOVERY.md)

## 1.5.2 (published 2026-11-23)

- **Status**: [`v1.5.2`](https://github.com/Tsuki-hash/Remova/releases/tag/v1.5.2) was published with the unsigned NSIS setup, MSI, portable ZIP, `SHA256SUMS.txt`, and `SBOM.cdx.json` for manual download. GitHub reports a SHA-256 digest for each attachment.
- **Validation**: the tag resolves to `feef8e3a7ae10cacbafa1983eaaa617c5cc5a126`. The exact commit's [CI test and package jobs](https://github.com/Tsuki-hash/Remova/actions/runs/45098650324) and the [publication approval run](https://github.com/Tsuki-hash/Remova/actions/runs/45106684138) passed. This is historical evidence for 1.5.2, not for the next candidate.
- **Downloads**: verify an installer or portable package against `SHA256SUMS.txt` from the same release before using it. The [recovery guide](RECOVERY.md) covers upgrades, downgrades, and retaining local data.

## 1.5.1 (published 2026-11-17)

- **Status**: published as [`v1.5.1`](https://github.com/Tsuki-hash/Remova/releases/tag/v1.5.1) with unsigned NSIS, MSI and portable packages, `SHA256SUMS.txt`, and `SBOM.cdx.json`.
- **Validation**: the tag resolves to `fc9c44d01732a5d21c0f774a208ff61cbee96026`. The exact candidate's [CI](https://github.com/Tsuki-hash/Remova/actions/runs/44058796950) and [release build](https://github.com/Tsuki-hash/Remova/actions/runs/44062070949) passed. The same executable from the draft portable ZIP reached WebView2 navigation readiness on Windows 11 x64 under both regular and administrator tokens. All five published asset digests match the reviewed attachments; the locked-dependency SBOM and bundled license notices were verified.
- **Publication**: the [approval workflow](https://github.com/Tsuki-hash/Remova/actions/runs/44070947452) passed and verified the title, notes, attachments and latest release at publication. Its tooling passed a separate [CI run](https://github.com/Tsuki-hash/Remova/actions/runs/44065380049).
- **CI gate** (carried from 1.4.0): the release workflow requires a successful `CI` run (`test` and `package` both green) for the exact tagged commit, a matching `CHANGELOG.md` section for the tag, and will not replace an already-published release.
- **Signing and publication**: distribution uses unsigned Windows packages and manual downloads with `ALLOW_UNSIGNED_RELEASE=true`. A tag run produces a draft. Before publishing, review the exact draft attachments and SBOM. On the same Windows PC, verify WebView2 readiness with the executable from the draft portable ZIP under both a regular and an elevated token. Bind both records to the candidate commit and executable digest. See the [signing and publication guide](.github/RELEASE_SIGNING.md).
- **Local build fallback**: when the tag workflow cannot build the draft, use the locked local build and record its toolchain, then upload and review the same five attachments. [Local Windows release procedure](.github/LOCAL_RELEASE.md)
- **Updater**: verify manual downloads via `SHA256SUMS.txt`. The Windows updater dependency supports installer files and is built without the legacy ZIP updater feature.
- **SBOM**: every release attaches a CycloneDX SBOM (Cargo + production npm dependencies) alongside the installers, continuing the practice introduced in 1.4.0.

## 1.5.0 (published 2026-11-16)

- **Status**: published as [`v1.5.0`](https://github.com/Tsuki-hash/Remova/releases/tag/v1.5.0) with unsigned NSIS, MSI and portable packages, the SHA-256 checksums and the CycloneDX SBOM.

## 1.4.0 (published 2026-10-25)

- **Status**: published as `v1.4.0`. Assets: NSIS setup, MSI, portable zip, `SHA256SUMS.txt`, and `SBOM.cdx.json`; unsigned, manual download.
- **Upgrade note**: 1.3.1 has no in-app update key configured — download 1.4.0 from the Release page and verify with `SHA256SUMS.txt`.
- **Known design constraint**: the destructive transaction lock remains process-wide across backup/uninstall/delete so two cleanups cannot interleave. Cancellation is exposed in the UI and honoured at backup/restore/delete phase boundaries; a running vendor uninstaller is not killed mid-flight.
- **Backups**: `%PROGRAMDATA%\Remova\Backup` is created with a private DACL (SYSTEM/Administrators + owner). Only the new session is hardened strictly; historical sessions are hardened best-effort so an unreadable legacy session cannot block new backups. History files also receive the private DACL.

This file exists so a clean checkout/tag can see the release gates even though `docs/` is gitignored.
