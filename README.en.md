<div align="center">

<img src="src-tauri/icons/icon.png" alt="Remova" width="96" />

# Remova

**Deep uninstall for Windows — clean removal, explained**

[English](./README.en.md) · [简体中文](./README.md) · [Product and downloads](https://tsuki-hash.github.io/Remova/)

[![Release](https://img.shields.io/github/v/release/Tsuki-hash/Remova?style=flat-square&label=release)](https://github.com/Tsuki-hash/Remova/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Tsuki-hash/Remova/total?style=flat-square)](https://github.com/Tsuki-hash/Remova/releases)
[![License](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](./LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11-0078D6?style=flat-square)](https://github.com/Tsuki-hash/Remova/releases)
[![CI](https://img.shields.io/github/actions/workflow/status/Tsuki-hash/Remova/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/Tsuki-hash/Remova/actions)
[![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?style=flat-square&logo=tauri&logoColor=white)](https://tauri.app)
[![React](https://img.shields.io/badge/React-19-61DAFB?style=flat-square&logo=react&logoColor=black)](https://react.dev)
[![Rust](https://img.shields.io/badge/Rust-1.95%2B-000000?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org)

</div>

---

## Software changes in the 1.6.0 development preview

What else appeared when you installed a converter? Open **Uninstall apps → ••• → Software changes** and select **Save current list**. Expand **View current list** to review names and versions first. Select an entry to see its location. On your next visit, compare new registrations, version or folder changes and entries that no longer appear. Two programs appearing together does not establish who installed them.

![A fictional example with one new registration, one update and one missing entry](website/assets/install-changes-en.png)

**Already uninstalled the app in Windows?** Use its previous folder to filter a new orphan scan. Small configuration folders, nested folders and custom locations can fall outside the scan. You can also check for orphans without saving a list.

**Want to stop a pop-up at sign-in?** In **Identify window**, drag the crosshair to temporarily hide Remova. Release over the target window or press Esc to cancel. You can also choose from the list with the arrow keys and Enter. Check the version, account and folder. Confirm one verified current-user Run entry at a time. You can enable it again with a separate confirmation. The running app stays open.

[Watch the 28-second silent example in Chinese](website/assets/sign-in-example.mp4) · [See why a shared updater can be ambiguous](website/assets/shared-program-en.png)

The examples use fictional data and show features in development. [Download the current stable version](#download).

## Why Remova

After uninstalling an app, its cache and settings can still be on disk. Remova explains why each leftover was flagged and puts the ones that need a decision first. The screenshot uses example data.

![Remova leftover review with example data](website/assets/leftover-evidence.png)

Deep uninstall runs the app’s uninstaller first and scans for leftovers after verifying that Windows no longer lists the app. Review the results and choose whether to make a backup before confirming cleanup.

| Capability | What you get |
|---|---|
| **App details** | Select an app to check its location, size and associations. Choose an uninstall flow or clean leftovers separately. |
| **Deep-uninstall loop** | The confirm states the flow; a phase bar (detect → official uninstall → rescan → analyze → report); post-clean report and re-check |
| **Evidence scan** | Install dir, shortcuts, TEMP, registry, Run, services, tasks, **PATH, CLSID/shell, drivers, other-drive roots, WebView2 caches, home dot-directories, MuiCache** |
| **Plain language** | Evidence for each leftover, grouped as Safe to clean, Review or Skip by default |
| **Orphan evidence** | Expandable evidence on orphan leftovers: no uninstall record / contains exes / config files / install root / recent modification |
| **Deep-uninstall extras** | Broken MSI records, orphan firewall rules and file lock diagnosis. Check the path, process name and PID before confirming a stop. The program must be under the install directory. For cleanup without one, Remova checks the failed directory or the parent of the failed file. Review totals, rescan or run a read-only registry check. |
| **User-data red line** | Documents / Downloads / sync-conflict folders are never auto-selected |
| **Safety Vault** | **Optional** backup before clean (unchecked by default); 7-day retention; open existing backups from report/history |
| **Verified clean** | Post-clean checklist (paths / registry / PATH) |
| **Leftovers** | Free up space lists leftovers by origin. The last cleanup result and reasons for kept items remain available after rescanning or returning to the page. |
| **System-item details** | Startup items and services show readable names, sources and available icons. Services show run state and start type separately. Select a scheduled task to see its program, full task path and run times. |
| AI assist (optional) | Request a scan explanation, risk brief or report summary separately. Changing language or model clears old text. Local confirmation works without waiting for a model. |

---

## Features

### Find a task

- New profiles open **Uninstall apps**. Existing startup choices are preserved. Choose a different startup page under **Settings & help → General**.
- Home stays first in the sidebar. Search by name or publisher and press Enter, or use **Find by window**. The last cleanup and pending work are below the shortcuts.
- **Free up space** groups storage checks, cache cleanup, leftovers and folder moves. For an unverified cache, close the app and choose **Check again**. Select items manually after this read-only scan.
- **Startup & services** groups startup entries, services and scheduled tasks. Open **Activity** for history, backups, pending tasks and the current batch. Resume unstarted items or refresh an unknown result. The latest cleanup report becomes available for review and export during the current session.
- **Settings & help → Uninstall & cleanup** contains rescan and restore point preferences, ignore rules, backup recovery and pending tasks. Starting the guide takes you to app selection without uninstalling anything.
- Press **Ctrl K** to find tools by current or previous names.

### Installed apps
- Sort by name, install date or registered size. Updates and repairs can change the date recorded by Windows. Missing or invalid dates appear as a dash in the full table and always sort last by date. In narrow lists, dates appear below app names when available.
- Sources: HKLM64 / HKLM32 / HKCU / Microsoft Store (MSIX). Conflicting registrations remain available for review.
- Icons come from Windows app packages, uninstall records, MSI products, or matching local shortcuts and executables.
- Open **Uninstall apps → ••• → Software changes** to preview and save one local list of desktop registrations. Compare changes and filter a new orphan scan by a previous installation folder. Sparse, nested and custom folders may be missed. Review any cleanup independently on the Leftovers page.
- Smart filters check your model settings when opened. Set up a model or choose **Use local filters** to search by name, publisher, size or recent installation. Before submitting, review the model endpoint and sample limit. Only an explicit submission sends your text and up to 40 visible names from the current results. Filters preserve selections. Both online samples and local matches exclude apps ignored by name, publisher or location. Review or deselect apps in the batch bar. Only selected matches are included unless you explicitly choose all selected apps.
- Filter by size over 500 MB or install date. Apps without uninstallers offer **Inspect**. The recent installation filter covers the last 30 local calendar days, including today.
- Search, sort, virtualized list; drop exe or install folder to analyze
- Choose **Select apps** to enable checkboxes. Review the app names before confirming a batch uninstall. Ignoring an app name or publisher removes the matching apps from the selection.
- Open Disk Radar from the app list, or drop an unfamiliar folder to check local installation records, Desktop and Start menu shortcuts, and service program paths. The result calls out sources that could not be fully checked.

### Batch tasks and personal data in the 1.6.0 preview

- Remova checks the MSI product code, installation scope and action. Removing a patch or feature and repairing a product cannot trigger a full uninstall. If the regular and silent commands use different programs, Remova must verify that both belong to the same installation. If verification fails, refresh the list and check the installation source.
- A personal library, another app or a Windows service can start using a folder through a directory junction during cleanup. Remova keeps the remaining contents if it detects a protected reference or cannot verify ownership. Check the report before scanning again.
- Reopen a batch summary during the same session to continue only items that never started. Retry confirmed failures separately. Check any pending result before trying the app again.
- If a folder may contain conversations or keys, or cannot be fully checked, the batch leaves that app for individual review. Remova keeps protected folders and their parents. The vendor uninstaller may still delete personal data. If you have only one copy, cancel and export your data first.
- A requested backup must succeed before cleanup proceeds. You can continue without a backup, which leaves no recovery copy. If a report flags partial removal, rescan and check your backup. If the original folder still exists, copy missing files to a new empty folder.
- Ignore rules hide matching apps in scans, batches and installation diagnostics. Restart reminders also hide their names and versions. Audit exports and optional AI summaries withhold unverified locations even when full paths are enabled.
- The report separates completed operations from subsequent checks. After eight deletions, six items might be confirmed absent, one still present and one inaccessible. Rechecking is read-only.

### Deep uninstall flow
1. **Identify** install type and associations  
2. **Official uninstaller** first when available. Remova keeps the related files if Windows still lists the app or the registration cannot be verified.
3. **Scan leftovers** with a summary of what is safe to clean, needs review or is skipped by default. Post-uninstall rescans check the current registration and keep files if the app is registered again.
4. **Report** deleted/kept/pending-reboot sizes + progress + Safety Vault note + verify checklist; rescan the app or run a read-only deep registry check  

### Clean & backup
- **Force clean leftovers** starts a scan with nothing selected. Review the items before confirming. It skips the vendor uninstaller and can leave the app unusable.
- Open **All tools → System → Broken install records** to retry an uninstall or back up and remove obsolete registrations. List positions may change on refresh. Check the folder, product code and registry keys before confirming. If the uninstaller is still running, wait for it to exit and refresh the list. After a timeout, keep Remova open for the result and avoid starting another uninstall.
- Use Check cleanup plan to preview the operation. Repeat after changing the selection or uninstall method. To make a backup, select Create backup before confirming cleanup. The option starts off.
- Select folders and PATH entries separately, even when they show the same path. Check the cleanup plan again after changing the selection. If a specialty cleanup target changes, scan again and confirm the selection.
- **Step by step.** Run the vendor uninstaller first. Once removal is verified, scan for leftovers, choose whether to back them up and confirm cleanup separately.
- If the uninstaller times out, leave Remova open for the result. Avoid running it twice. Combined cleanup stops at that point. Once removal is verified, scan again and confirm the selection. If you closed Remova, check the Windows registration first.
- **Combined uninstall and cleanup.** If selected, Remova backs up eligible selected leftovers before launching the vendor. A failed backup stops the operation before launch. After verified removal, cleanup runs automatically on the remaining eligible selection without another prompt.
- **Batch uninstall.** Each app follows the combined sequence. With no eligible leftovers, there is no empty backup session and the vendor may still run. Some items pause for individual review. Check unknown outcomes in the summary before considering another attempt.
- Activity → Restore backup recovers successfully backed up files and settings. A cleanup backup cannot reverse vendor changes. Save important data separately. Regenerable cache tools explain their cleanup process before confirmation.
- Before restoring, review the files, registry entries and PATH scopes in the confirmation. If a registry destination is occupied, leave the backup files in place.
- **Per-user installations (HKCU).** Save important data separately before running the vendor uninstaller in the original account without elevation. Review leftovers in the same session. Closing Remova or restarting it as administrator ends that review. An elevated process cannot resume the HKCU task, even if its registration remains.
- **If you need a verified cleanup backup**, open **Free up space → Leftovers** as administrator in the same account. Run a fresh scan and check ownership before enabling backup for eligible folders found by that scan. Registered or uncertain folders may be absent. This scan cannot recover individual registry values or PATH entries from the original selection. Keep anything you cannot verify.
- The system restore point setting is independent of backup. It defaults to on and can be changed under Settings & help.
- Shared runtimes (VC++ / .NET, …) unchecked by default  
- Backup root: `%PROGRAMDATA%\Remova\Backup\`

### All tools

Search or browse by category. System tools include startup entries, services, scheduled tasks, broken installs and orphan firewall rules.
- Specialty cache cleanup keeps folders it could not verify. Close the relevant app and scan again. Check the target, estimated size and backup choice before confirming. Retries use the failed items and backup choice from the original request. Wait for the retry to finish before submitting a new selection. Cache and installer scans count items omitted by scan limits separately from unverified items kept on disk.
- **Disk radar**: a read-only view of what takes the space; the overview pins each root's total ahead of size-ranked children (24 rows on the system drive, 12 elsewhere and when drilling down), unfinished directories show a `>=` floor with the entries checked, drill-down lists note “N more not shown”, and the system-drive overview states it covers the five known roots only  
- **Space tracking**: when free space drops, save a Disk Radar baseline and rescan the same volume and scope. Compare the scan times, drive letters, and scopes to see which folders grew, then inspect their references. For a verified regenerable cache, open a fresh cleanup preview of just that folder. Nothing is selected by default. Growth is not an estimate of how much space you can free.
- **C: drive space checkup**: overview (volume shape and junction ledger with dead links), cleanup & migration (action list with cleanable rows pinned and selectable, migration candidates handed off), and component store (read-only WinSxS DISM analysis)
- **Regenerable cache cleanup** clears the contents of verified, fixed folders without a backup. Folders and locked files stay in place. Scan again and confirm if the folders or ignore rules change.
- **Directory migration (junction)**: start with an empty destination, verify each file, then switch the original path to the destination. Rollback is available while the target and backup match. After an interrupted switch or rollback, Remova can restore the original folder when the receipt is valid, the original path is vacant, and both copies match. Finishing removes the verified backup and ends rollback.
  Automatic copying requires Windows 10 version 1709 or later and local NTFS volumes for both the source and destination. Keep the originals and follow the [manual migration guidance](RECOVERY.md#57-目录迁移的手工处理) if the source contains links, EFS encryption or named directory streams, or if the destination inherits EFS encryption.
- **Global CLI packages**: inspect npm, pnpm and Yarn Classic. The inventory appears before size estimates finish. Stop estimating at any time and measure individual packages later. Remova backs up npm packages before removal. If removal stops, some commands may already be gone. Check the result and backup before retrying. With a standard Windows user token, back up and remove standalone Yarn Classic packages in the default folders. Restoring the backup moves the original Yarn folder back into place. For pnpm, inspect command shims and find uninstall instructions.
- **System traces & portable apps**: review broken file associations and keep a local catalog of portable apps. Manage app permissions in Windows privacy settings.
- History timeline, CSV export, install monitor  
- Dark / light / follow-system theme, Chinese / English

---

## Download

Get the latest build from **[Releases](https://github.com/Tsuki-hash/Remova/releases)**:

Windows installers are distributed unsigned. To upgrade to or from 1.5.3, manually download and verify the installer or portable ZIP for your current channel from the official release page. The per-user installer maintains its registered directory. The machine-wide MSI defaults to Program Files and reuses the directory recorded by the MSI on later upgrades. Choose a separate folder for a custom MSI installation if you already have the per-user version.

For manual downloads, get the package and `SHA256SUMS.txt` from the same release page. Run the following in PowerShell and compare the hash with the entry for that file. When they match, run the installer or extract the portable ZIP.

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath (Read-Host 'Enter the full path to the downloaded file (without quotes)')
```

Enter the path to the EXE, MSI, or ZIP you downloaded. The release also includes `SBOM.cdx.json` for the Windows x64 Rust dependency graph and npm production dependencies.
>
> Authenticode identifies the Windows publisher and is configured separately through SignPath. In-app updates require explicit enablement and all three updater signing settings before the workflow produces `latest.json` and `.sig`. MSI and portable builds use manual downloads. See the [release signing guide](.github/RELEASE_SIGNING.md).

Use the GitHub forms to report a problem and Discussions to ask questions. Review logs for personal information before posting. Cleanup reports offer a redacted summary you can share. [Report a problem](https://github.com/Tsuki-hash/Remova/issues/new/choose) · [Discussions](https://github.com/Tsuki-hash/Remova/discussions)

| Artifact | Notes |
|---|---|
| `Remova_*_x64-setup.exe` | NSIS installer (recommended) |
| `Remova_*_x64_zh-CN.msi` | MSI installer (per-machine, Chinese-only wizard; non-admin needs UAC elevation) |
| `Remova_*_x64-portable.zip` | Portable zip — unzip and run |

Requires Windows 10 / 11 (x64) and the Microsoft Edge WebView2 Runtime. The NSIS and MSI installers use an embedded Microsoft bootstrapper to install a missing runtime online. Install the runtime before launching the portable ZIP. For offline use with any package, download the x64 Evergreen Standalone Installer on a connected computer, transfer it, and install the runtime before using Remova. [Microsoft WebView2 downloads](https://developer.microsoft.com/en-us/microsoft-edge/webview2/)

NSIS installs Remova for the current user. Run setup or the uninstaller normally when installing, upgrading, or removing Remova; administrator elevation is not needed.

Run Remova as administrator to clean machine-wide apps, the machine PATH, services and firewall rules, or to restore into protected directories. Remova checks permissions for the whole firewall selection. If it detects a standard token, it offers to restart as administrator before sending any deletion request. After restarting, scan again, select the rules and confirm. When Remova confirms standard user privileges, request an elevated restart from the sidebar or Settings & help.

Automatic restore verifies the whole RSEAL2 backup session before writing. Run Remova elevated under the account that created the backup, on the same Windows installation. Automatic file restore requires Windows 10 version 1709 or later. On earlier versions, use the paths shown in the preview to locate and copy files from the backup folder.

> **Portable edition**: Download and verify `Remova_*_x64-portable.zip` from the release page. Extract the complete ZIP, install WebView2 if needed, then launch `Remova.exe`. See the [recovery guide](RECOVERY.md) for removing the portable copy and managing saved data.

---

## Develop

### Requirements

| Tool | Version |
|---|---|
| Rust | ≥ 1.95 |
| Node.js | 22.22.2+ within 22, 24.15.0+ within 24, or 26+ |
| Windows | 10 / 11 |

### Commands

```powershell
# Frontend
npm ci
npm run build
npm run coverage

# Backend
cd src-tauri
cargo test --workspace
# Microbenchmarks for hot pure guards (optional, local only)
cargo bench

# Dev app
npx tauri dev

# Package
npx tauri build
```

See [CONTRIBUTING.md](./CONTRIBUTING.md) for conventions.

---

## Safety

- Real deletes require UI confirmation and pass `safety` checks. If you cannot press and hold, choose **Use two-step confirmation**, then confirm the specific action.
- Analysis and cleanup use the identity and paths from the latest scan. HKCU and HKLM installations with the same name remain separate. Elevated Remova refuses HKCU analysis, uninstall and cleanup. Never substitute a same-named machine-wide installation to continue a per-user task.
- Choose **Check cleanup plan** to review the selection. This dry run leaves programs and files in place.
- Backups are best-effort and **not** a system backup substitute; the backup tree uses a private DACL (SYSTEM / Administrators / current user).
- Cleanup with backup keeps files that changed or appeared after backup. It also keeps originals whose backup copies are missing or fail verification, and originals with named NTFS data streams the backup format cannot save.
- If the preview shows **Can resume**, choose the same backup to fill in missing items in directories Remova can verify it created. Existing files are kept. If the preview shows **Already exists**, including for a partial restore from an older version that cannot be identified, inspect the existing contents first. Move the conflicting items to a safe location before previewing again if you want to restore them to their original paths.
- A pending Windows Installer reboot (1641) blocks every cleanup and restore entry; an unreadable gate file is treated as pending (fail-closed).
- Services and scheduled tasks are high risk and unchecked by default. Removal requires manual selection, confirmation and successful ownership, identity and permission checks. A registry backup alone may be insufficient to recreate a service or task.

---

## Stack

```text
UI      React 19 + Vite + TypeScript
Shell   Tauri 2
Core    Rust (registry / FS / services / tasks)
Tests   Vitest + cargo test
Ship    NSIS / MSI
```

---

## Repository layout (public)

```text
Remova/
├── src/                 # React frontend
├── src-tauri/           # Rust backend & packaging
├── scripts/             # Build helpers
├── .github/             # CI / Release / signing docs
├── SECURITY.md          # Security policy & private vulnerability reporting
├── RELEASE-STATUS.md    # Release gates & status
├── CHANGELOG.md
├── CONTRIBUTING.md
├── README.md            # 中文
└── README.en.md         # English (this file)
```

---

## Contributing

Issues and PRs are welcome:

1. Fork and open a feature branch
2. Run `cargo test --workspace` and `npm run coverage`
3. Use Conventional Commits (`feat:`, `fix:`, `docs:`, …)
4. Update `CHANGELOG.md` for user-visible changes

Details: [CONTRIBUTING.md](./CONTRIBUTING.md).

---

## License

[MIT License](./LICENSE)

---

## Disclaimer

Review the cleanup list and use at your own risk. Backups are best-effort and are not a complete system backup or data-recovery guarantee.

---

<div align="center">

If Remova helps you, a ⭐ Star is appreciated

[![Star](https://img.shields.io/github/stars/Tsuki-hash/Remova?style=social)](https://github.com/Tsuki-hash/Remova)

</div>
