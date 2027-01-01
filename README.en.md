<div align="center">

<img src="src-tauri/icons/icon.png" alt="Remova" width="88" />

# Remova

**Know what goes. Keep what matters.**

English · [简体中文](./README.md)　|　[Website](https://tsuki-hash.github.io/Remova/en.html) · [User guide](./USAGE.en.md) · [Changelog](./CHANGELOG.md)

[![Release](https://img.shields.io/github/v/release/Tsuki-hash/Remova?style=flat-square&label=release)](https://github.com/Tsuki-hash/Remova/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Tsuki-hash/Remova/total?style=flat-square)](https://github.com/Tsuki-hash/Remova/releases)
[![License](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](./LICENSE)
[![CI](https://img.shields.io/github/actions/workflow/status/Tsuki-hash/Remova/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/Tsuki-hash/Remova/actions)

</div>

Remova is an open-source uninstaller for Windows. It shows why each leftover was flagged, checks whether another app uses it before removal, and lets you verify the results afterwards.

Suppose you select two cache folders after uninstalling a video editor. Just before cleanup, Remova finds that another app now uses the thumbnail folder. It keeps that folder and removes only the cache that still qualifies.

**[Try the cleanup example →](https://tsuki-hash.github.io/Remova/en.html#demo)**　The demo uses sample data and never scans your PC.

## Download

**[Download the latest release](https://github.com/Tsuki-hash/Remova/releases/latest)** for Windows 10 or 11 (x64) · [1.6.4 release notes](https://github.com/Tsuki-hash/Remova/releases/tag/v1.6.4)

| Choose | File | Best for |
|---|---|---|
| **EXE (recommended)** | `Remova_*_x64-setup.exe` | Install for your account. Run the installer normally. |
| MSI | `Remova_*_x64_zh-CN.msi` | Install for all users. Requires administrator privileges. The wizard is in Chinese. |
| Portable | `Remova_*_x64-portable.zip` | Extract the entire ZIP and run `Remova.exe`. |

The Windows installers are unsigned. Download `SHA256SUMS.txt` from the same release and [verify your download](./USAGE.en.md#download-and-verification) before running it. For upgrades, use the same package type as your current installation.

Remova requires [Microsoft Edge WebView2](https://developer.microsoft.com/en-us/microsoft-edge/webview2/). The installers download the runtime if needed. Install it first if you use the portable ZIP.

## Why Remova

| What you run into | What Remova does |
|---|---|
| **Two copies of the same app** | Check the version, folder and account before uninstalling. If a pop-up comes from a shared updater, Remova lists possible owners so you can investigate. |
| **You want to keep your chat history** | Remova checks for personal data before starting the vendor uninstaller. If a folder might contain conversations or keys, or the scan is incomplete, the batch pauses that app for individual review. |
| **A folder changes after you confirm** | Remova rechecks the scope before backup and deletion. It keeps files added or changed after backup and stops work on affected items if a protected reference appears or ownership becomes uncertain. |
| **Did those files actually disappear?** | Run a read-only check on completed deletions. For example, after eight deletions, six items might be confirmed absent, one still present and one inaccessible. The report distinguishes all three outcomes. |

[![Remova Home showing uninstall, drive cleanup, large folders and leftover checks, with recent activity and pending tasks below. Sample data.](website/assets/home-en.png)](https://tsuki-hash.github.io/Remova/en.html#cases)

## Features

| Task | Where to start |
|---|---|
| Uninstall one or many apps | Search by name or publisher in **Uninstall apps**. Resume only unstarted items in the same session. If Remova loses track of the uninstaller, check the outcome manually before trying again. |
| See what changed | In **Uninstall apps → ••• → Software changes**, save a local list to compare new or missing entries, versions and locations later. |
| Check apps you already removed in Windows | Open **Free up space → Leftovers**. Use a previous installation folder from a saved list to filter a fresh scan. |
| Find what’s taking up space | Compare the same scope in **Disk Radar**. Check which apps, shortcuts or services reference a folder before cleaning or moving it. |
| Stop a sign-in pop-up | Identify the window, check the matching startup entry for your account and disable that entry after confirmation. The program can keep running. |
| Manage developer tools | Review global npm, pnpm and Yarn Classic packages and command entries in **All tools**. Choose folders and PATH entries separately during cleanup. |
| Review results or restore a backup | Open **Activity** for reports, pending tasks and backed-up items. Press **Ctrl + K** to search all tools. |

[Step-by-step instructions](./USAGE.en.md) · [Upgrade and recovery guide (Chinese)](./RECOVERY.md)

**Version 1.6.4 has been reissued.** This build fixes a background check that could prevent a confirmed update from starting. Locate the original folder from Software changes or a verified restart reminder and search a backup by file name or relative path. [Release notes](https://github.com/Tsuki-hash/Remova/releases/tag/v1.6.4)

You can save the default shortcut file from VS Code or Notepad++ before uninstalling, or retrieve one verified file from a backup. Clear selected private caches for VS Code and Google Chrome, check disk usage without double counting and compare conflicting installation records and file associations. [See supported cases and limits](./USAGE.en.md#uninstall-and-cleanup).

If Remova cannot save your preferences, you can still change languages and filter apps. Your restore point, rescan and window closing choices also apply for this session. The next launch may use your last saved settings or the defaults.

**Check how the app was installed before clearing its cache.** Per-user apps require standard permissions for cache cleanup. Safety Vault backups require administrator access, so keep those files if you need a backup.

To upgrade the per-user EXE from 1.6.2 or earlier to 1.6.3, verify and install the EXE once under the same Windows account without elevation. Start Remova from its original installation folder to install later signed updates in the app. If a manual download is needed, the update check explains why. Check again if the release changes during confirmation. For the all-users MSI and portable ZIP, also upgrade manually to 1.6.3 once. Both then support in-app updates. Windows may request administrator approval for the MSI. Keep all four portable files together. Updates retain the previous files.

If you installed the original 1.6.4, the app will not offer this same-version update. Download a fresh copy, verify the checksum and [reinstall manually](./USAGE.en.md). If 1.6.3 still reports a busy task while idle, use the same manual steps for your edition.

## Safety and privacy

- **Review the scope.** Use **Check cleanup plan** for a preview. Services and scheduled tasks start unchecked. Removal also requires ownership, identity and permission checks.
- **Save important data separately.** Standard cleanup backups are off by default and usually kept for seven days. Remova verifies backups before restoring them. If a backup changes, preview it again. For an unfinished, empty backup, reload the list and check the entry before confirming deletion. You can recover only what was backed up successfully. A backup cannot undo the app’s own uninstall actions.
- **AI is optional.** Uninstall and cleanup work without a model. Choose **Use local filters** to filter offline. Online filtering sends your query and up to 40 visible app names only when you submit it.

[Configuration and privacy (Chinese)](./CONFIGURATION.md) · [Report a security issue](./SECURITY.md)

## Development and contributions

Remova uses Tauri 2, Rust, React and TypeScript. See the [contributing guide](./CONTRIBUTING.md) for setup instructions, commands and contribution guidelines.

[Report a problem](https://github.com/Tsuki-hash/Remova/issues/new/choose) · [Join a discussion](https://github.com/Tsuki-hash/Remova/discussions)

## License

[MIT License](./LICENSE) · [Third-party notices](./THIRD-PARTY-NOTICES.md)

## Disclaimer

Check the targets before confirming removal. Keep a separate system backup. Remova cannot guarantee recovery of every file or setting.
