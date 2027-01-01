# Remova user guide

[Product overview](./README.en.md) · [简体中文](./USAGE.md) · [Configuration and privacy (Chinese)](./CONFIGURATION.md) · [Recovery (Chinese)](./RECOVERY.md)

[Installation](#download-and-verification) · [Find apps](#find-apps) · [Uninstall and cleanup](#uninstall-and-cleanup) · [Backups](#backup-and-restore) · [Tools](#storage-and-system-tools)

## Download and verification

1. [Choose a package](./README.en.md#download) and download it with `SHA256SUMS.txt` from the [same release](https://github.com/Tsuki-hash/Remova/releases/latest). The installers are unsigned. Windows may show an unknown publisher warning.
2. Run the following command in PowerShell. Enter the path to the downloaded EXE, MSI or ZIP. Compare the SHA-256 output with the entry for that filename.
3. Only run the installer or extract the ZIP after the values match. If they differ, stop and download the file again from the official release page. The accompanying `SBOM.cdx.json` lists the Windows x64 Rust runtime and npm production dependencies.

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath (Read-Host 'Enter the full path to the downloaded file (without quotes)')
```

### Installation and upgrades

- **Current user (EXE).** Run the NSIS installer or uninstaller normally. You do not need to select **Run as administrator**. Upgrades use the registered installation folder.
- **All users (MSI).** The wizard is in Chinese and requires administrator privileges. MSI defaults to Program Files and reuses the registered machine-wide directory on upgrades. Install the MSI and current-user editions in separate directories if you use both.
- **Portable.** Extract the whole ZIP and launch `Remova.exe`. See the [recovery guide](./RECOVERY.md) for removing the portable edition and handling saved data.
- **Runtime.** Remova requires Windows 10 or 11 (x64) and Microsoft Edge WebView2. The installers can download a missing runtime. MSI uses the machine-wide runtime. Install WebView2 before launching the portable edition. For offline use, transfer the [x64 Evergreen Standalone Installer](https://developer.microsoft.com/en-us/microsoft-edge/webview2/) from a connected machine and install the runtime first.
- **Manual upgrades.** Download the same package type and verify its checksum. Read the [recovery guide](./RECOVERY.md) before switching channels or downgrading.

**Upgrade to 1.6.3 manually once.** Choose your existing edition and check the downloaded file against `SHA256SUMS.txt`.

- **Current user (EXE).** Versions through 1.6.0 lack the update verification key. Versions 1.6.1 and 1.6.2 can misidentify the installed edition. Download the matching 1.6.3 EXE and run it as the original Windows user without elevation.
- **All users (MSI).** Run the 1.6.3 MSI and confirm the original install folder. This updates all users. Windows may ask for administrator approval.
- **Portable (ZIP).** Extract all four files from the 1.6.3 ZIP into a new writable folder. Open `Remova.exe` there. Keep the old folder until you confirm the upgrade.

**For later updates**, start Remova without elevation. Remova checks at startup. You can also select **Check for updates** under **Settings & help → Help & updates**. When a signed update for your edition is available, select **Download and install** and confirm. After verification, EXE and MSI editions start setup. The portable edition keeps the previous files. Reopen `Remova.exe` when it finishes.

**Reinstalling 1.6.4**. The original build will not offer the reissue in the app because the version is unchanged. Download and verify a fresh copy. Finish active tasks and exit normally. For the EXE, choose reinstall under the original account without elevation. Keep the same folder for the EXE or MSI. For the portable edition, extract all four files from the ZIP to a new folder.

**If confirmation reports that a task is already running**, wait for any cleanup, restore, migration or installation tracking to finish. Version 1.6.3 and the original 1.6.4 can also show this message during a background check. If Remova is idle and the download still does not start, select **Download**, verify the SHA-256 of the package for your edition, exit Remova normally and upgrade manually. For a per-user installation, run the EXE without elevation under the original account and keep the installation folder.

If only **Download** appears, read the reason and check again from the original folder without elevation. The button may download the installer directly or open the release page. Verify the installer or ZIP against `SHA256SUMS.txt` for that release. If interrupted, keep the original folder and backups, reopen Remova, check the version and see [Recovery](./RECOVERY.md).

If the version changes or signed files are missing after keyboard confirmation, the old buttons disappear and focus returns to **Check for updates**. For other failures, if the install button remains enabled, focus returns to **Download and install**. If **Download and install** is disabled, focus moves to **Download**. Wait for other tasks to finish before retrying.

## Find apps

New profiles start on **Uninstall apps**. Existing startup choices are preserved. Change the startup page under **Settings & help → General**. Home shows common tools, recent cleanup, and operation reminders. Press **Ctrl + K** to search all tools.

**Operation reminders** shows uninstall follow-ups, folder migrations to resume or recover, and backups nearing expiry. If the original folder is in place and the migration only left a destination copy, select **Remove reminder** to close the reminder and keep both folders and the migration receipt.

### Search by name, window or file

- Search for an app or publisher, or drop an EXE or installation folder for analysis. Remova checks current-user and machine-wide Windows registrations, including 32-bit and 64-bit entries, and Microsoft Store apps. Check the version, account and location when names match. Select **Inspect** if the app has no uninstaller.
- To identify a pop-up, select **Find by window** on Home or use **Identify window**. Remova hides while you drag the crosshair. Release it over the target, or press Esc to cancel. You can also select a window with the arrow keys and Enter.
- To stop a sign-in pop-up, verify the installation first, then check startup items. This shortcut only changes verified direct startup entries for the current account. Running programs stay open. Confirm each change, including restoring an entry.

### Filter and compare

- Filter by all apps, installed in the last 30 local calendar days including today, or larger than 500 MB. Sort by name, installation date or registered size. Updates and repairs may change the date recorded by Windows. Missing dates sort last and appear as a dash. Narrow windows show valid dates below the app name.
- **Smart filter** checks your model settings first. Choose **Use local filters** to filter by name, publisher, size or recent installation. For online filtering, check the endpoint and sample limit before submitting. Only an explicit submission sends your query and up to 40 visible app names. Ignored names, publishers and locations are excluded from local matches and online samples.
- Open **Uninstall apps → ••• → Software changes** to preview and save a local list of desktop apps. Compare it later to check new or missing entries and changes in versions or locations. The comparison cannot establish who installed an app.
- For apps already uninstalled in Windows, use their old folder to filter a new read-only scan. Without a saved list, open **Free up space → Leftovers**. The scan may miss small, nested or custom directories. Review each location and its source before cleaning.

## Uninstall and cleanup

### Locate leftovers from a comparison or restart reminder (1.6.4)

In **Software changes**, find a **Not seen** entry and choose **Scan and filter by previous location**. If a match appears, select **Locate in Leftovers**. Remova scans again and expands the evidence on the matching row. Check the full path and contents before selecting anything. Going back refreshes the comparison. Keep the files if the folder changed, has another owner or the scan was incomplete. A missing match only describes this scan.

When the system Windows Installer (`msiexec`) returns 3010 or 1641 during uninstall, Remova tries to save a restart reminder. Remova treats the same codes from a vendor uninstaller as failures and does not create a reminder. If saving fails or there is no reminder, restart Windows as instructed, check the app list manually and run a general scan if needed after confirming removal.

If you have a reminder, restart Windows and open **Uninstall follow-up** in the app list or go to **Activity → Operation reminders**. Select **Check again**. Using **Refresh reminders** clears the previous check, so check again after a refresh. Once Remova confirms that Windows no longer lists the app, use **Check original folder** if the previous location is available. Otherwise you can open the general scan. Viewing or cleaning leftovers keeps the reminder until you dismiss it.

**Export important data from the app first.** Its uninstaller may remove personal files. A Remova cleanup backup cannot undo what the vendor removes.

| Action | What happens after confirmation |
|---|---|
| Vendor uninstall only | Runs the app’s own uninstaller. |
| Step-by-step uninstall | Runs the uninstaller and verifies removal of the Windows registration. Follow the rescan instructions below and confirm cleanup separately. |
| Combined uninstall and cleanup | If requested, backs up eligible selected leftovers first. A failed backup stops the operation before launch. After verified removal, cleanup proceeds on the remaining eligible selection without another prompt. |
| Force clean leftovers | Skips the vendor uninstaller and starts with nothing selected. Review each item carefully. Removal may leave the app unusable. |

With **Rescan after uninstall** selected, a successful uninstall that needs no restart and returns a valid receipt triggers an automatic scan. If you leave the option unchecked or receive a delayed success, open **Uninstall reviews in this session** on the uninstall page. For a valid record, click **Rescan this app**, select leftovers manually and review the backup option. If a restart is required, restart first.

### Save shortcuts or keep the app installed

- **Export settings first** appears during uninstall review for supported default profiles. Select the shortcut file explicitly. VS Code uses `keybindings.json` and Notepad++ uses `shortcuts.xml`. Save it to an empty private local folder. It may contain commands or macros. Export leaves the app installed and requires a fresh uninstall confirmation. If you cancel a batch, Remova still reports the outcome of a submitted export. Check the destination before retrying. After reinstalling, close the app and keep your new settings while comparing shortcuts. Use the original app to back up other settings, extensions, accounts and messages.
- **Clear cache only** in app details starts with no caches selected and backup enabled. Review the installation, account and selected folders. Turning backup off removes the option to restore through Remova. Supported locations include web, script and verified build caches in the default VS Code profile and web and script caches of the default Google Chrome profile. Shared, personal and unverified content stays in place. Portable profiles, custom paths and additional browser profiles may have no eligible folders.
- **Check permissions first.** Safety Vault backups need administrator access. Apps installed for the current user only allow cache cleanup without elevation. Keep the originals if you need a backup. For an all-users installation, reopen as administrator under the same account and review a fresh scan of the remaining folders.
- **Review cache backups.** Remova runs one backup check per folder. If a backup fails, Remova keeps that folder and continues checking the other folders. If you see “Unverified backup session” after stopping, check the entry under Activity → Restore backup. Keep the originals until you confirm that the backup can be restored.
- Stopping skips subsequent folders. Removal already in progress for a folder finishes first. Check the individual results and backups, then rescan the remaining targets and confirm again. Close the app to release a lock. Ending a process requires separate confirmation.

### Review targets and permissions

- **Check cleanup plan** previews the selection without making changes. Regular analysis and the first automatic scan after uninstall may preselect eligible low-risk items. Force cleanup from the menu, report rescans and dedicated cache cleanup start with nothing selected. Folders and PATH entries can be selected separately even if their paths match. Preview again if the selection or method changes.
- Review the evidence for items grouped by risk, including installation folders, shortcuts, temporary files, registry entries, startup entries, services, scheduled tasks, PATH and caches. If the app is still registered, its registration is unreadable or it has been registered again, Remova keeps associated files.
- For MSI apps, Remova checks the product code, installation scope and action. Removing a patch or feature and repairing an app cannot trigger a full uninstall. If normal and silent commands use different programs, both must belong to the same installation.
- Documents, Downloads, sync conflicts, shared runtimes, services and scheduled tasks start unchecked. If a junction points to a protected location or ownership cannot be verified, Remova keeps the remaining files. If holding a button is difficult, choose **Confirm in two steps**.
- **Current-user installations (HKCU).** Use the original account without elevation. An elevated instance refuses analysis, uninstall and cleanup for HKCU installations. Never substitute a machine-wide installation with the same name. Closing or elevating Remova ends that review.
- **System-wide operations.** Use administrator privileges when required for machine-wide apps, system PATH, services, firewall rules or protected locations. Request a restart from the sidebar or **Settings & help**. Remova checks the entire firewall selection before removal. Scan again and confirm the selection after restarting.

### Batches and interruptions

- Choose **Select apps** to enable checkboxes. Selections outside the filter are retained, but only matching selections are included unless you explicitly include all selected apps. Ignoring a name or publisher removes matching apps from the selection.
- Each app follows the combined sequence. With no eligible leftovers, Remova skips creating an empty backup and may still run the uninstaller. Apps with potential conversations, keys or incomplete folder checks require individual review.
- In the same session, open **Activity → Current batch** to resume items that never started. Retry confirmed failures separately. If the wait times out and monitoring continues, leave Remova open for the result. For an unknown batch result, refresh the item if the option is available. If Remova cannot monitor the uninstaller, manually check the vendor window and Windows registration before trying again. Cleanup and disk measurement are paused for this session. Combined cleanup stops after a timeout. Check removal and rescan before cleaning. If you closed Remova, check Windows registration before trying again.
- Under **All tools → System → Broken install records**, retry an uninstall or back up and remove an obsolete registration separately. List positions can change. Check the folder, product code and registry keys. Wait for a running vendor uninstaller to exit.

## Backup and restore

Standard cleanup backups are off by default. A requested backup must succeed before cleanup proceeds. Without one, Remova has no copy of that cleanup to restore. System restore points are independent and enabled by default under **Settings & help → Uninstall & cleanup**.

- **Retention.** Remova normally keeps backups for seven days in `%PROGRAMDATA%\Remova\Backup\` with restricted permissions. Consult the [recovery guide](./RECOVERY.md) before the retention period expires.
- **Current-user apps.** If you need a verified cleanup backup, open **Free up space → Leftovers** as administrator in the same account. Run a fresh scan and review ownership. Only eligible folders found by this scan can be selected. It cannot recover individual registry values or PATH entries from an earlier selection.
- **Results.** Cleanup with backup keeps files added or changed after backup, files whose copies are missing or unverifiable, and originals with named NTFS streams the backup format cannot save. The report lists deleted, failed, skipped and deferred items. Sizes are estimates. A read-only recheck shows the current state separately. After partial removal, check the backup and original location before retrying.
- **Restore requirements.** Under **Activity → Restore backup**, review files, registry entries and PATH scopes. Automatic restore verifies the whole session and requires elevation under the original account on the same Windows installation. For automatic file restore, use Windows 10 version 1709 or later. On older systems, locate files from the preview and copy them manually.
- **Conflicts.** **Can resume** fills in missing files only in directories Remova can verify it created. Existing files stay in place. For **Already exists**, review the contents and move conflicting items to a safe location before previewing again. Keep the backup snapshot if a registry destination is occupied. A registry backup alone may be insufficient to recreate services or scheduled tasks.
- **Pending restart.** A Windows Installer restart (1641) blocks cleanup and restore until restart. Remova treats an unreadable restart record as pending.

### Retrieve one file

**1.6.4** Search all folders in the current backup by file name or relative path, such as `Profiles/Shortcuts.json`. Either slash works. Remova converts the search text and path to lowercase one character at a time, then looks for a continuous match. Forms such as `σ` and `ς` match each other. An asterisk is literal. Use up to 128 characters. Press Enter to search now or Esc to clear the query and reload the previous folder page. Results show up to 200 files per page. Check the full relative path for duplicate names. Files with unknown sizes cannot be retrieved. Reopen the preview if it expires.

Preview the session in **Activity → Restore backup**. Choose **Retrieve a file**, browse folders in pages of up to 200 items and check the relative path and size. Select **Retrieve this file** and choose an empty private local folder. Only regular files with verified digests are eligible. This leaves newer originals, the registry, PATH and full restore eligibility unchanged. Keep your copy separately. The seven-day backup cleanup does not remove it.

Choose a folder outside original locations, installation folders, backups, startup folders and pending cleanup targets. At expiry, preserve the complete backup before restarting, as startup may remove it. Check manually if retention or the manifest cannot be verified. Preview a changed backup again. For an unfinished, empty backup, reload the list and check the entry before deciding whether to delete it. If access is restricted, reopen with the required permissions under the original account and preview again. After cancellation or an interrupted reply, inspect the destination before retrying.

## Storage and system tools

- Start at **Free up space → System drive space overview → Check disk usage**. The overview, radar, caches and app details can show the same measurement. Each file counts once across nested folders and hard links. Selection updates the estimate without deleting anything. Measure again after changes. When both readings identify the same volume, Remova records the change in free space separately from logical bytes processed. Backups and other activity can affect the change. Net space freed remains unverified without independent evidence. Older reports keep the original estimate.
- **Broken install records** and **MSI consistency diagnostics** in **All tools → System** share the same observations. Compare folder status, uninstall records, product keys and the MSI database. Retry incomplete checks. **Review original record** opens a single identifiable registration. Rerunning the uninstaller and backing up and removing a registration require separate confirmations. Removing machine-wide records requires an administrator. A user registration also needs a verified backup, which requires administrator access. Reopen under the same account and review the record again. A failed backup leaves the record in place. Retry the per-user uninstaller without elevation.
- Press **Ctrl + K**, search for **Open with** or **protocol** and select **System traces & portable apps → Compare targets**. Compare user and machine registrations in both registry views. Conflicts and unverified entries appear separately. This read-only check does not open links, execute registered commands or change COM entries.

| Tool | Use and limits |
|---|---|
| Install tracking | Start recording before installing an app. Review the file changes afterwards. Other programs may also have written files during that time. |
| Disk Radar | Open from the app list’s ••• menu to find large folders. An unfinished measurement shows a lower bound with `≥`. Save a baseline and compare the same volume and scope later. Growth alone does not tell you how much space you can reclaim. |
| Folder references | Inspect an unfamiliar folder from Disk Radar or by dropping it into Remova. Check local registrations, Desktop and Start menu shortcuts, service paths and any sources that could not be read. |
| System drive space overview | Check drive usage, directory junctions, broken links, cleanup and migration options, and a read-only component store analysis. |
| Tool caches and installers | Unverified directories are kept. Close the relevant app and rescan. Retries use the original failures and backup choice. Wait for completion before resubmitting. Scan limits and unverified folders are reported separately. |
| Regenerable caches | Clears only verified fixed folders, preserving the folders and locked files. **No backup is created.** Scan again when folders or ignore rules change. |
| File locks | Check the path, name and PID before stopping a process. Remova checks the original file, process creation time and installation folder. Without an install folder, it checks the failed directory or the failed file’s parent. If verification fails, close the app manually and scan again. |
| Startup & services | Inspect startup entries, services and scheduled tasks. Check service state and start type separately. Select a task to see the program, path and run times. |
| System traces & portable apps | Review broken file associations and keep a local catalog of portable apps. Use Windows privacy settings to manage app permissions. |

**Folder migration.** Start with an empty target. Remova verifies each file before switching paths. Rollback requires matching target and backup contents. After an interruption, recovery requires a valid receipt, a vacant original path and two matching copies. Finishing removes the verified backup and ends rollback. Automatic copying requires Windows 10 version 1709 or later and local NTFS volumes. For links, EFS encryption, named directory streams or inherited encryption, [keep the originals and migrate manually](./RECOVERY.md#57-目录迁移的手工处理).

Read the activity CSV by column name. If cleanup stops partway through a cache folder, `cache_members_removed` gives the number of entries removed and `cache_failure` gives the reason. Both columns are blank for other results and older records. Save this CSV before reverting to 1.6.2. That version may show only a failed folder, so check the actual files before retrying.

**Reports and privacy.** Use **Activity** for history, CSV exports and the current cleanup report. Request scan explanations, risk briefs and report summaries individually. Ignore rules affect scans, batches, diagnostics and restart reminders. Reports and optional AI summaries hide unverified locations. Review redacted previews and logs before sharing.

**Global CLI packages.** Review the inventory while size estimates run. Stop estimation and measure individual packages later. Remova backs up npm packages before removal. Check command entries and backups after an interruption. With standard privileges you can back up and remove standalone Yarn Classic packages in default locations and restore the original folder. For pnpm, inspect command shims and uninstall instructions.
