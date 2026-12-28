<div align="center">

<img src="src-tauri/icons/icon.png" alt="Remova" width="88" />

# Remova

**An app uninstaller and leftover cleaner for Windows**

English · [简体中文](./README.md)　|　[User guide](./USAGE.en.md) · [Changelog](./CHANGELOG.md)

[![Release](https://img.shields.io/github/v/release/Tsuki-hash/Remova?style=flat-square&label=release)](https://github.com/Tsuki-hash/Remova/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Tsuki-hash/Remova/total?style=flat-square)](https://github.com/Tsuki-hash/Remova/releases)
[![License](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](./LICENSE)
[![CI](https://img.shields.io/github/actions/workflow/status/Tsuki-hash/Remova/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/Tsuki-hash/Remova/actions)

</div>

Remova helps you uninstall apps and find files, registry entries and startup items they leave behind. See why each item was flagged and choose what to keep or remove. You can also find large folders and manage programs that run at sign-in.

## Download

**[Download the latest release](https://github.com/Tsuki-hash/Remova/releases/latest)** for Windows 10 or 11 (x64).

| Choose | File | Best for |
|---|---|---|
| **EXE (recommended)** | `Remova_*_x64-setup.exe` | Install for your account. Run the installer normally. |
| MSI | `Remova_*_x64_zh-CN.msi` | Install for all users. Requires administrator privileges. The wizard is in Chinese. |
| Portable | `Remova_*_x64-portable.zip` | Extract the entire ZIP and run `Remova.exe`. |

The Windows installers are unsigned. Download `SHA256SUMS.txt` from the same release and [verify your download](./USAGE.en.md#download-and-verification) before running it. For upgrades, use the same package type as your current installation.

Remova requires [Microsoft Edge WebView2](https://developer.microsoft.com/en-us/microsoft-edge/webview2/). The installers download the runtime if needed. Install it first if you use the portable ZIP.

## Why Remova

- **Identify the right app.** Check the version, installation folder and account when multiple copies share a name. If all you see is a pop-up, identify the app from its window.
- **Review the evidence.** See why each leftover is associated with the app. You can keep shared folders and potential personal files for separate review.
- **Check the result.** The report distinguishes completed actions from later checks. You can see which items are still present after cleanup.

![Remova Home with shortcuts for uninstalling apps, cleaning the system drive, finding large folders and checking leftovers. The screenshot uses sample data.](.github/images/home-en.png)

## Features

| Task | Where to start |
|---|---|
| Remove one or more apps | In **Uninstall apps**, search by name or publisher and sort by date or size. Uninstall individually or in batches. |
| Compare installed apps | In **Uninstall apps → ••• → Software changes**, save a local list. Compare it later to see new or missing entries and changes to versions or installation folders. |
| Find leftovers from earlier uninstalls | Open **Free up space → Leftovers** and review items by source and location. |
| Investigate disk usage | Use **Disk Radar** to find large folders and track changes, or check caches and folder migration options. |
| Manage what runs at sign-in | Review startup entries, services and scheduled tasks in **Startup & services**. |
| Review earlier work | Open **Activity** to check reports and pending tasks or restore backed-up items. |
| Find other tools | Press **Ctrl + K** to find file lock diagnostics, broken install records, global CLI packages and more. |

[Step-by-step instructions](./USAGE.en.md) · [Upgrade and recovery guide (Chinese)](./RECOVERY.md)

## Safety and privacy

- **Review before cleaning.** **Check cleanup plan** previews the operation. Services and scheduled tasks start unchecked. Removing them requires ownership, identity and permission checks.
- **Save important data separately.** Standard cleanup backups are off by default and usually kept for seven days. Remova can restore only what it backed up successfully. A backup cannot undo changes made by the app’s own uninstaller.
- **AI is optional.** Uninstall and cleanup work without a model. Choose **Use local filters** to filter offline. Online filtering sends your query and up to 40 visible app names only when you submit it.

[Configuration and privacy (Chinese)](./CONFIGURATION.md) · [Report a security issue](./SECURITY.md)

## Development and contributions

Remova uses Tauri 2, Rust, React and TypeScript. See the [contributing guide](./CONTRIBUTING.md) for setup instructions, commands and contribution guidelines.

[Report a problem](https://github.com/Tsuki-hash/Remova/issues/new/choose) · [Join a discussion](https://github.com/Tsuki-hash/Remova/discussions) · [Project website (Chinese)](https://tsuki-hash.github.io/Remova/)

## License

[MIT License](./LICENSE) · [Third-party notices](./THIRD-PARTY-NOTICES.md)

## Disclaimer

Check the targets before confirming removal. Keep a separate system backup. Remova cannot guarantee recovery of every file or setting.
