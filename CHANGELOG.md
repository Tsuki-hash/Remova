# Changelog

All notable changes to Remova will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [1.6.5] - 2027-01-01

本版提供未签名 Windows 安装包。Windows 可能显示发布者或 SmartScreen 提示。

### 下载与校验

从此发布页下载所选发行包和 `SHA256SUMS.txt`。在下载目录打开 PowerShell，将示例文件名替换为实际下载的 EXE、MSI 或 ZIP 文件名。

```powershell
Get-FileHash -LiteralPath '.\Remova_1.6.5_x64-setup.exe' -Algorithm SHA256
```

将输出的 Hash 与 `SHA256SUMS.txt` 中同名文件的摘要比对。一致后再运行安装程序或解压便携版。

### Download and verification

The Windows installers are unsigned. Windows may show an unknown publisher or SmartScreen warning. Download the EXE, MSI or ZIP and `SHA256SUMS.txt` from this release. Compare the SHA-256 from `Get-FileHash` with the entry for that exact file in `SHA256SUMS.txt`. Continue only if they match.

### 中文 · 1.6.5

1.6.5 替代已撤回的 1.6.4。修复了确认更新后后台查询抢先运行，导致误报「已有任务进行中」且不开始下载的问题。真正的清理、还原等任务仍会阻止更新。若取消或下载失败，排队的路径会继续处理。

**从 1.6.3 或原 1.6.4 升级**　若确认后无下载进度，先等当前任务结束。空闲时仍提示忙，请选「去下载」，按上方说明核对同渠道文件后正常退出 Remova。当前用户 EXE 用原账户以普通权限安装到原目录，全机 MSI 核对原目录并按系统提示授权，便携 ZIP 将四个文件完整解压至新的可写目录，保留旧目录。

该构建已嵌入更新公钥，可在 Remova 中安装后续签名更新。如需回退，请先备份数据，再按恢复说明安装同渠道的 [1.6.3](https://github.com/Tsuki-hash/Remova/releases/tag/v1.6.3)。

- 从「软件变化」定位本次未见的软件目录。重启 Windows 后，也可从已核实移除的卸载提醒复查原目录。残留页会重新扫描，展开判断依据，默认不勾选。
- 安装路径仅增减外层引号时，软件变化不会误报目录移动。可用键盘展开卸载提醒，同名同版本的提醒会显示不同编号。刷新事项后需重新检查。返回时会回到原先的提醒，扫描繁忙或取消失败时可以重试。读取到编号异常的提醒时会保留原文件。
- 在当前备份的所有目录中搜索文件名或相对路径。按完整路径区分同名文件，再将需要的一份另存到独立空目录。重试搜索时，焦点会回到搜索框。搜索希腊字母时，词尾和词中的字母形式都能匹配。
- 从 1.6.2 或更早版本升级时，请先手动安装已校验的同渠道 1.6.3。更新或回退前请保留原目录和备份。

### English · 1.6.5

1.6.5 replaces the withdrawn 1.6.4 release. A background check could start immediately after confirmation, report a busy task and prevent the download from starting. This is fixed. Active operations still block updates. Queued analysis requests resume after cancellation or a failed download.

**Upgrading from 1.6.3 or the original 1.6.4**. Wait for active tasks to finish. If the app still reports a busy task before the download starts, choose **Download**, verify the matching package as described above and exit Remova normally. Run the per-user EXE without elevation under the original account and keep the same folder. Confirm the original folder and any administrator prompt for the all-users MSI. Extract all four files from the portable ZIP to a new writable folder and keep the old folder.

This build includes the public key for signed in-app updates. To roll back, back up your data and follow the recovery guide for [1.6.3](https://github.com/Tsuki-hash/Remova/releases/tag/v1.6.3) from the same channel.

- Locate a missing app's previous folder from Software changes or a verified uninstall reminder after restarting Windows. Leftovers scans again and expands the evidence without selecting any files.
- Software changes no longer reports a move when only the quotes around an installation path change. Expand reminders with the keyboard, distinguish identical names and versions by number, and return to the original reminder after locating a folder. Check again after refreshing the list. Retry a busy scan or a failed cancellation. Reminders with invalid sequence numbers are left intact on disk.
- Search file names and relative paths across a single backup. Compare matching paths and save one file to a separate empty folder. Retrying a search returns focus to the search field. Search also matches both forms of Greek lowercase sigma.
- From 1.6.2 or earlier, manually install a verified copy of 1.6.3 from the same channel first. Keep the original directory and backups before upgrading or rolling back.

[恢复说明](https://github.com/Tsuki-hash/Remova/blob/v1.6.5/RECOVERY.md) · [Recovery guide](https://github.com/Tsuki-hash/Remova/blob/v1.6.5/RECOVERY.md)

## [1.6.4] - 2027-01-01

> 已撤回，请使用 1.6.5。Withdrawn and replaced by 1.6.5.

本版提供未签名 Windows 安装包。Windows 可能显示发布者或 SmartScreen 提示。

### 下载与校验

从此发布页下载所选发行包和 `SHA256SUMS.txt`。在下载目录打开 PowerShell，将示例文件名替换为实际下载的 EXE、MSI 或 ZIP 文件名。

```powershell
Get-FileHash -LiteralPath '.\Remova_1.6.4_x64-setup.exe' -Algorithm SHA256
```

将输出的 Hash 与 `SHA256SUMS.txt` 中同名文件的摘要比对。一致后再运行安装程序或解压便携版。

### Download and verification

The Windows installers are unsigned. Windows may show an unknown publisher or SmartScreen warning. Download the EXE, MSI or ZIP and `SHA256SUMS.txt` from this release. Compare the SHA-256 from `Get-FileHash` with the entry for that exact file in `SHA256SUMS.txt`. Continue only if they match.

### 中文 · 1.6.4

使用正式版 1.6.3 的用户可从原安装位置以普通权限打开 Remova，检查更新并确认「下载并安装」。当前用户 EXE 使用原账户和目录，全机 MSI 可能要求管理员确认，便携版需保留完整的四个文件。该构建已嵌入更新公钥，可在 Remova 中安装后续签名更新。若提示手动更新，请下载并核对同一渠道的包。

- 从「软件变化」定位本次未见的软件目录。重启 Windows 后，也可从已核实移除的卸载提醒复查原目录。残留页会重新扫描，展开判断依据，默认不勾选。
- 安装路径仅增减外层引号时，软件变化不会误报目录移动。可用键盘展开卸载提醒，同名同版本的提醒会显示不同编号。刷新事项后需重新检查。返回时会回到原先的提醒，扫描繁忙或取消失败时可以重试。读取到编号异常的提醒时会保留原文件。
- 在当前备份的所有目录中搜索文件名或相对路径。按完整路径区分同名文件，再将需要的一份另存到独立空目录。重试搜索时，焦点会回到搜索框。搜索希腊字母时，词尾和词中的字母形式都能匹配。
- 从 1.6.2 或更早版本升级时，请先手动安装已校验的同渠道 1.6.3。更新或回退前请保留原目录和备份。

### English · 1.6.4

If you use the official 1.6.3 release, start Remova without elevation from its original location and check for updates. Keep the original account and folder for the per-user EXE. Windows may ask for administrator approval for the all-users MSI. Keep all four portable files together. This build includes the public key for verifying signed updates. If prompted to update manually, download and verify the package for the same channel.

- Locate a missing app's previous folder from Software changes or a verified uninstall reminder after restarting Windows. Leftovers scans again and expands the evidence without selecting any files.
- Software changes no longer reports a move when only the quotes around an installation path change. Expand reminders with the keyboard, distinguish identical names and versions by number, and return to the original reminder after locating a folder. Check again after refreshing the list. Retry a busy scan or a failed cancellation. Reminders with invalid sequence numbers are left intact on disk.
- Search file names and relative paths across a single backup. Compare matching paths and save one file to a separate empty folder. Retrying a search returns focus to the search field. Search also matches both forms of Greek lowercase sigma.
- From 1.6.2 or earlier, manually install a verified copy of 1.6.3 from the same channel first. Keep the original directory and backups before upgrading or rolling back.

[恢复说明](https://github.com/Tsuki-hash/Remova/blob/v1.6.4/RECOVERY.md) · [Recovery guide](https://github.com/Tsuki-hash/Remova/blob/v1.6.4/RECOVERY.md)

## [1.6.3] - 2026-12-31

本版提供未签名 Windows 安装包。Windows 可能显示发布者或 SmartScreen 提示。

### 下载与校验

从此发布页下载所选发行包和 `SHA256SUMS.txt`。在下载目录打开 PowerShell，将示例文件名替换为实际下载的 EXE、MSI 或 ZIP 文件名。

```powershell
Get-FileHash -LiteralPath '.\Remova_1.6.3_x64-setup.exe' -Algorithm SHA256
```

将输出的 Hash 与 `SHA256SUMS.txt` 中同名文件的摘要比对。一致后再运行安装程序或解压便携版。

### Download and verification

The Windows installers are unsigned. Windows may show an unknown publisher or SmartScreen warning. Download the EXE, MSI or ZIP and `SHA256SUMS.txt` from this release. Compare the SHA-256 from `Get-FileHash` with the entry for that exact file in `SHA256SUMS.txt`. Continue only if they match.

[中文](#中文-163) · [English](#english-163)

### 应用内更新

从 1.6.1、1.6.2 或更早版本升级时，请先手动安装一次已校验的同渠道 1.6.3。当前用户 EXE 用原账户以普通权限运行，全机 MSI 按提示安装，便携 ZIP 完整解压到新目录。

该构建已嵌入更新公钥。以普通权限启动后，三个版本都可在 Remova 中安装后续签名更新。选择「下载并安装」并确认，Remova 会验证与你当前版本对应的更新包。

- 当前用户 EXE 在原安装目录更新。
- 全机 MSI 会更新所有用户的安装，Windows 可能要求管理员确认。
- 便携 ZIP 在当前目录更新并保留旧版副本。请保留完整的四个发行文件，更新后重新打开 `Remova.exe`。

更新中断时请重开 Remova 并核对版本。需要重装时，请使用同一渠道的安装包。详见 [恢复说明](https://github.com/Tsuki-hash/Remova/blob/v1.6.3/RECOVERY.md)。

### In-app updates

From 1.6.1, 1.6.2 or earlier, verify and install 1.6.3 manually once using the same package type. Run the per-user EXE under the original account without elevation, follow the installer for the all-users MSI, or extract the full portable ZIP to a new folder.

This build includes the update verification key. Open Remova without elevation to receive later signed updates in all three editions. Choose **Download and install** and confirm. Remova verifies the package for your edition before applying it.

- The per-user EXE updates the original installation.
- The MSI updates all users and Windows may ask for administrator approval.
- The portable ZIP updates the current folder and keeps the previous files. Keep all four distribution files together and reopen `Remova.exe` after updating.

If an update is interrupted, reopen Remova and check the version. Use a package from the same channel if you need to reinstall. See [Recovery](https://github.com/Tsuki-hash/Remova/blob/v1.6.3/RECOVERY.md).

### 中文 1.6.3

#### 修复

- 修复 Remova 将正常的当前用户 EXE 安装识别为仅支持网页下载的问题。更新前会核对原安装目录和安装包，避免从副本更新另一处安装。
- 检查更新时显示进度。确认期间版本变化时，旧下载入口会替换为「检查更新」。
- 检查更新会说明需要手动下载的原因，点击「去下载」才打开浏览器。下载、校验和启动安装失败时分别提示。
- 迁移回滚后，详情和操作提醒会区分保留的副本与等待切换的目录。移除提醒失败后可继续用键盘操作，刷新成功后清除旧提示。
- 部分清理后，专项缓存和安装包列表会移除已删项。单应用缓存只清理一部分时，历史记录会显示数量和原因。
- 从操作提醒重新打开迁移时，会重新核对所选目录。键盘移除批量选择或关闭工具结果后，焦点留在操作区。
- 清理期间重开专项缓存、安装包或磁盘体检页面，仍能查看本次结果。孤立项清理结束后，页面会单独显示复扫进度。
- 移除卸载复查提醒失败时保留核实结果。写入异常中断时会提示重启并核对操作记录。
- 重复打开 Remova 时，只有主窗口所在的进程会清理过期备份。
- 离开页面后完成的另存和取回操作会合并显示。可逐条查看结果、打开所在文件夹或关闭通知。

### English 1.6.3

#### Fixed

- Fixed valid per-user EXE installations being sent to the release page during update checks. Remova checks the registered folder and package before updating, so running a copy cannot update a different installation.
- Update checks show progress. If the release changes during confirmation, check again before downloading.
- Update checks explain when a manual download is needed. The browser opens only after you choose **Download**. Separate messages identify download, verification and setup failures.
- After a migration rollback, details and reminders distinguish retained copies from folders awaiting a switch. Keyboard focus returns after a failed removal, and refreshing clears outdated errors.
- Cache and installer lists drop deleted items after a partial cleanup. History shows how many items were removed and why a single-app cleanup stopped.
- Reopening a migration reminder checks the selected paths again. Keyboard focus stays in the tool after removing a batch selection or dismissing a result.
- Reopening a cache, installer or disk cleanup view during cleanup keeps the result visible. Orphan cleanup shows the follow-up scan separately.
- If a reminder cannot be removed, the uninstall check result stays visible. If a write is interrupted, Remova prompts you to restart and check Activity.
- Opening Remova again no longer starts a second cleanup of expired backups.
- Exports and file retrievals that finish after you leave the page share one notification. You can review each result, open its folder or dismiss it.

## [1.6.2] - 2026-12-31

本版提供未签名 Windows 安装包。Windows 可能显示发布者或 SmartScreen 提示。

### 下载与校验

从此发布页下载所选发行包和 `SHA256SUMS.txt`。在下载目录打开 PowerShell，将示例文件名替换为实际下载的 EXE、MSI 或 ZIP 文件名。

```powershell
Get-FileHash -LiteralPath '.\Remova_1.6.2_x64-setup.exe' -Algorithm SHA256
```

将输出的 Hash 与 `SHA256SUMS.txt` 中同名文件的摘要比对。一致后再运行安装程序或解压便携版。

### Download and verification

The Windows installers are unsigned. Windows may show an unknown publisher or SmartScreen warning. Download the EXE, MSI or ZIP and `SHA256SUMS.txt` from this release. Compare the SHA-256 from `Get-FileHash` with the entry for that exact file in `SHA256SUMS.txt`. Continue only if they match.

[中文](#中文-162) · [English](#english-162)

### 中文 1.6.2

#### 修复

- 「专项缓存清理」和「安装包与更新缓存」会显示执行状态，清理结果会在自动刷新期间继续显示。
- 「系统盘空间体检」「可再生缓存清理」和目录检查中的清理入口会保留结果，可以查看未完整清理的目录。
- 在「清理空间 → 卸载残留」清理时，页面会显示执行状态，报错后仍可查看原因。
- 「操作提醒」说明了卸载复查、迁移和备份提醒的用途。回滚完成后显示原目录已恢复。只剩副本时可移除单条提醒，两边目录和迁移收据会保留。

### English 1.6.2

#### Fixed

- **Tool cache cleanup** and **Installers & update caches** show progress and keep the result visible during the automatic refresh.
- **System drive space overview**, **Regenerable cache cleanup**, and folder inspection show cleanup results, including directories that could not be fully cleaned.
- **Free up space → Leftovers** shows cleanup progress and keeps the reason visible if the cleanup request fails.
- **Operation reminders** explains uninstall follow-ups, migrations, and backup reminders. Completed rollbacks show that the original folder was restored. You can dismiss a copy-only reminder while keeping both folders and the migration receipt.

## [1.6.1] - 2026-12-30

本版提供未签名 Windows 安装包。Windows 可能显示发布者或 SmartScreen 提示。

### 下载与校验

从此发布页下载所选发行包和 `SHA256SUMS.txt`。在下载目录打开 PowerShell，将示例文件名替换为实际下载的 EXE、MSI 或 ZIP 文件名。

```powershell
Get-FileHash -LiteralPath '.\Remova_1.6.1_x64-setup.exe' -Algorithm SHA256
```

将输出的 Hash 与 `SHA256SUMS.txt` 中同名文件的摘要比对。一致后再运行安装程序或解压便携版。

### Download and verification

The Windows installers are unsigned. Windows may show an unknown publisher or SmartScreen warning. Download the EXE, MSI or ZIP and `SHA256SUMS.txt` from this release. Open PowerShell in the download folder and replace the example name above with your file name. Compare the SHA-256 from `Get-FileHash` with the entry for that exact file in `SHA256SUMS.txt`. Continue only if they match.

[中文](#中文) · [English](#english)

### 中文

#### 新增

- 卸载前可选择另存 VS Code 或 Notepad++ 默认配置中的快捷键文件。另存和取回前会复核读权限和目标目录。导出后仍须重新确认卸载。若软件已被重新安装，请重新选择目标。副本由你保管。
- 在「操作记录 → 还原备份」中可将一个已验证的文件取回到私有空目录，保留原位置已有的文件。整次还原仍可单独操作。若同名备份已被替换，请重新预览后再还原或删除。未完成的空备份请重新加载列表，核对后再确认删除。
- 软件详情新增「只清缓存」，支持 VS Code 和 Google Chrome 的部分专属缓存。默认不选缓存，备份默认开启。按目录核验备份，失败的目录保留。中途停止时，结果会区分已核实和未核实的备份记录。逐项复核配置目录和缓存权限，可停止后续处理。解除占用前会核对原文件和进程创建时间。

#### 改进

- 在「清理空间 → 系统盘空间体检」点「核对占用」，按文件标识去重。缓存目录扫描达到上限时会提示结果不完整。若清理回执丢失，会核对原操作并刷新已生成的记录。已处理的逻辑大小与卷可用空间变化分开显示。缺少独立依据时，实际释放标为未核实。
- 「损坏的安装记录」与「MSI 一致性诊断」分别展示同一批登记的目录和来源证据。两项检查共用本次扫描的产品索引，操作前重新核实原记录。读取中断时可查看本轮已核实的来源。
- 系统痕迹可对比打开方式、协议和 COM 的本地目标。核对安装引用时会识别常用系统目录变量。冲突和未核实记录单列。
- 批量卸载在每次核对时分别为 MSI 和普通卸载命令建立索引。等待扫描时取消，可以避免多扫一个应用。如果无法继续观察厂商卸载器，Remova 会暂停清理和空间核对，并提示手动确认结果。

#### 修复

- 本地偏好不可用时仍可启动和搜索。切换语言时，软件详情和批量结果会同步更新。
- 无法保存设置时，本次会话仍按你选择的还原点、复扫和关闭方式执行。清理缓存时，确认框会使用打开时的语言说明备份选项。
- 更新检查会忽略已过期的请求，保留随后打开的确认框。更新失败后，键盘焦点会回到可用的更新按钮。
- 协议、打开方式和 COM 诊断会保留已读到的路径及冲突。辅助信息不完整时，不会把入口判为失效。安装诊断会区分权限不足、读取超限和登记变化。
- 失效入口诊断会核对等价的本地路径，区分未核实的变量。来源详情分别显示无效记录、首次异常和中断位置。
- 预检返回时会保留后来打开的确认框。刷新列表时保留键盘焦点。安装变更、配置导出、删除损坏登记、批量进度和更新提示使用显示时的语言。
- 诊断会保留路径中含逗号的安装引用，也会显示服务覆盖下的 COM 目标冲突。
- 用键盘翻页、取消确认或停止清理时，焦点会留在当前操作区。在另存前的核对期间停止，应用会在创建临时文件前退出复制流程。

#### 使用提示

- 在「清理空间 → 卸载残留」核对清理范围，在「全部工具 → 系统」查看「损坏的安装记录」和「MSI 一致性诊断」。重启保护出现异常时，按「全部工具 → 修复安装」的提示处理。
- 普通分析和卸载后首次扫描可能预选符合条件的低风险项。强制清理、报告复扫和专项缓存清理初始为空选。

### English

#### Added

- Save the default VS Code or Notepad++ shortcut file before uninstalling. Remova rechecks read permissions and the destination folder before keeping an export or a retrieved file. You keep the copy and confirm the uninstall separately. If the app was reinstalled, select it again.
- In **Activity → Restore backup**, retrieve a verified file into a private empty folder without replacing the current file. A full restore remains a separate action. If a backup is replaced under the same name, preview the replacement before restoring or deleting it. For an unfinished, empty backup, reload the list and check the entry before confirming deletion.
- **Clear cache only** in app details supports verified private caches for VS Code and Google Chrome. Caches start unselected with backup on. Remova rechecks the profile and cache permissions for each removal. You can stop before the next folder. The results distinguish verified and unverified backup sessions. Remova verifies the locked file and the process creation time before stopping a process.

#### Changed

- Select **Check disk usage** in the system drive overview to count each file once. Remova flags incomplete cache scans when it reaches the folder limit. If a cleanup reply is lost, Remova checks the original operation and refreshes its saved records. Logical data processed and changes in free space are shown separately. Net space freed stays unverified without independent evidence.
- **Broken install records** and **MSI consistency diagnostics** share folder and registration evidence. Both checks reuse the same product index. Remova checks the original registration again before acting. If a scan is interrupted, you can review the sources it already checked.
- Compare local Open with, protocol and COM targets in System traces. Installation references can include standard Windows folder variables. Conflicts and unverified entries appear separately.
- Batch uninstall indexes MSI registrations and vendor commands once per check. Cancelling while a scan is being reserved skips that scan. If Remova cannot monitor the vendor uninstaller, it pauses cleanup and disk measurement until the end of the session. Check the result manually.

#### Fixed

- You can still start Remova and search when local preferences are unavailable. Open app details and batch results follow language changes.
- If preferences cannot be saved, your restore point, rescan and window closing choices still apply for this session. Cache cleanup explains the backup choice in the language active when confirmation opens.
- Stale update checks leave newer dialogs alone. Keyboard focus returns to an available update button if an update fails.
- Protocol, Open with and COM diagnostics retain known paths and conflicts. Incomplete details prevent a missing-target verdict. Installation checks distinguish access restrictions, read limits and changed records.
- Entry diagnostics recognize equivalent local paths and flag unresolved variables for review. Source details distinguish invalid records, the first error and the point where a scan stopped.
- Pending checks preserve newer dialogs. Keyboard focus stays on the page during a refresh. Installation changes, export and removal prompts, batch progress and update messages use the current language.
- Diagnostics recognize installation references with commas in their paths and show conflicting COM targets even when a service takes precedence.
- Keyboard navigation continues across diagnostic pages, cancelled prompts and cache cleanup. Stopping a save during the initial checks prevents temporary file creation.

#### Usage notes

- Review cleanup targets under **Free up space → Leftovers**. Open **All tools → System** for **Broken install records** and **MSI consistency diagnostics**. If restart protection reports a problem, follow the instructions under **All tools → Repair installs**.
- Regular analysis and the first scan after uninstall may preselect eligible low-risk items. Direct cleanup, report rescans and cache cleanup start with no selection.

## [1.6.0] - 2026-12-27

本版提供未签名 Windows 安装包。Windows 可能显示发布者或 SmartScreen 提示。

### 下载与校验

从此发布页下载所选发行包和 `SHA256SUMS.txt`。在下载目录打开 PowerShell，将示例文件名替换为实际下载的 EXE、MSI 或 ZIP 文件名。

```powershell
Get-FileHash -LiteralPath '.\Remova_1.6.0_x64-setup.exe' -Algorithm SHA256
```

将输出的 Hash 与 `SHA256SUMS.txt` 中同名文件的摘要比对。一致后再运行安装程序或解压便携版。

[中文](#中文-160) · [English](#english-160)

### 中文 1.6.0

- 卸载前核对软件与产品参数。缓存目录或忽略规则变更时请重新扫描，未能读取的位置会单独提示。
- 强制清理先列出关联项供选择。两步确认锁定备份和暂停选项，返回后可修改。
- 移除全局 npm 包前重新核对版本。批量清理网络规则及 npm 包可展开查看目标。若已移除部分命令入口，结果会提醒你检查备份。
- 智能筛选在提交前显示接收地址，输入法选词不会发送请求。后台估算大小时，名单不变会保留筛选结果。
- 生成解释、风险简报或报告总结前可查看发送范围。独立清理报告保留在本机。
- 修复安装记录和处理命令行工具后，操作结果可在原页面查看。刷新还原清单时保留指定备份。
- 从其他工具返回时，备份列表会重新核对新增记录。重启保护文件超过 1 MiB 时会提示保留原件并联系支持。
- 复扫失败或取消后，从卸载复查队列重试时请重新勾选。单项卸载等待超时后会在本次会话继续核对结果。
- 损坏的安装记录会列出要备份和移除的登记键。切换卸载方式后请重新检查计划。卸载后从报告复扫只检查残留。
- 普通分析和卸载后首次扫描可能预选符合条件的低风险项。从菜单进入强制清理、从报告复扫和专项缓存清理初始为空选。确认前可核对所选位置。安装包候选显示修改日期。
- 待处理事项提示重启状态。清理历史支持刷新、多选删除和返回仍可用的报告。
- 改进键盘操作、备份导航、反馈隐私提示和升级说明。

- 新用户直接进入「卸载软件」，已保存的启动页设置继续生效。可从首页按名称、发布者或窗口查找软件。批量勾选需主动开启。
- 「清理空间」「开机启动」「操作记录」集中相关操作。按 Ctrl K 可查找全部工具。缓存复查后需手动选择，清理报告分别显示执行结果和复核状态。

请从官方发布页手动下载与当前安装方式相同的包。仅为当前用户安装请选择 NSIS（EXE），为所有用户安装请选择 MSI。便携版请将 ZIP 解压到新目录。附件还包括校验清单 `SHA256SUMS.txt` 和软件物料清单 `SBOM.cdx.json`。

升级前请等待卸载器退出，保存报告，并按提示完成重启。回退到 1.5.3 时请保留备份和迁移收据。旧版不会读取「软件变化」保存的清单。详见[升级与恢复指南](https://github.com/Tsuki-hash/Remova/blob/v1.6.0/RECOVERY.md)。

#### 新增

- 在「软件变化」中预览并手动保存一份本机桌面软件清单。下次比较时可查看新增、未再发现、版本或位置有变化的软件。软件在外部卸载后，可用旧位置筛选一次新的只读扫描。清理前仍需在「清理空间 → 卸载残留」中核对。
- 在本次会话中重新打开批量任务汇总，核对软件身份后只继续未执行项。失败和结果未知的项目分开显示。
- 拖动准星或用键盘选择可见窗口，核对它的可执行文件和本机安装记录。遇到共享宿主，可查看引用关系。
- 在软件详情中对照同名安装的版本、账户范围和目录，查看登记冲突或信息缺失的情况。
- 定位程序后，可查看当前账户登录时直接启动该程序的条目。停用或恢复前会核对完整的 `Run` 命令，操作后再次检查结果。
- 启动厂商卸载器前检查个人资料，列出其他安装和可核实的位置。Remova 保留受保护或未核实的目录。即使没有勾选残留，遇到需要单独核对的软件时，批量任务也会暂停。
- 在清理报告中复核已执行的删除，分别查看用户和系统 `PATH`、各注册表来源及后续扫描的结果。审计导出使用同一次确认的结果快照。

#### 改进

- 全局 CLI 包先显示清单，再统计体积。停止估算后仍可单独测量，刷新时会丢弃旧结果。
- 软件列表可按安装日期排序，窄窗将日期移到软件名下方。无效日期不再显示或计入近期安装，未提供日期的软件按日期排序时排在最后。
- 专项缓存和安装包扫描分别说明未核实的位置和达到上限未显示的项目。

- 目录迁移显示复制、切换和收尾进度。可再生缓存可单独检查。全局命令行工具支持按 npm、pnpm 和 Yarn Classic 筛选，备份状态核实前不能还原或丢弃 Yarn 备份。
- 操作记录可直接查看待办、本次批量和当前会话的最近清理报告。卸载与清理设置提供忽略规则、还原备份和相关记录入口。
- 拖动定位准星时自动隐藏 Remova，松手或取消后恢复。首次使用「软件变化」时按需展开清单。智能筛选会先检查模型配置，也可选择本地筛选。
- 缓存清理在选择前标出无法核实的项目，各目录独立检查。确认框集中显示目标、大小、风险和备份选项。
- 首页集中展示常用任务、软件数量、磁盘可用空间和最近一次清理。窄窗口下导航自动收起，鼠标悬停或键盘聚焦时显示名称。
- 软件列表分开排列搜索、筛选和排序，显示版本和安装来源。详情页把占用、操作和同名安装对照集中在一起。
- 系统管理、全部工具、设置和清理报告统一了图标、状态标记与深浅色样式。系统盘概览增加用量条，文件夹反查可并排核对多份安装。
- 软件清单加载期间即可打开窗口列表。用方向键浏览时会跳过已关闭的窗口，取消卸载核对后会保留原来的选择。
- 卸载前集中显示目标版本、保留的数据、无法核实的位置和备份范围。联合卸载与清理时，如已勾选备份，会先备份符合条件的残留，再启动厂商卸载器。卸载核实成功后会自动清理仍符合条件的已选项。
- 卸载器响应较慢时继续等待，不强行结束进程。MSI 要求重启时延后处理当前项，已经发起重启时停止队列。
- 备份和删除前重新核对目录内容、对象身份及其他软件的归属。厂商卸载器退出后，清理范围仍限于已确认的项目，未选择的父目录会保留。
- 报告区分只读属性、权限不足和已核实的文件占用。只有确认进程占用文件后才会提示处理该进程。重试后按新报告核对占用进程，关闭报告会取消未提交的进程确认。重新预览时撤下旧计划。读屏可区分软件、目录和进程。
- 复制前可预览复核摘要。详细审计报告按类别显示原因，即使启用完整路径也会隐藏受保护的位置。
- 只在你主动请求时生成扫描解读、风险简报或报告摘要。切换语言或模型会清除旧文本，不会自动发送请求。
- 智能筛选只用于筛选和分析。批量操作前可在批量操作栏核对勾选项，默认只处理当前筛选结果中的选择。
- 近期安装筛选、概览和离线筛选按包括今天在内的最近 30 个本地自然日判断。紧凑列表优先标记无卸载命令或大体积软件。

#### 修复

- 通过目录联接引用的安装和服务文件会受到保护。卸载前区分整产品、补丁、部分功能和修复操作，并核对不同卸载程序的归属。
- 隐藏部分内容后，报告仍使用最新复扫结果。批量预检期间可以取消，取消请求发送失败后可以重试。退出前再次检查进行中的任务。
- 还原确认列明 PATH 影响范围。注册表冲突提示指向现有键或值，备份文件保留在原位。
- 从批次找回操作结果或隐藏应用后，重启保护、复查提醒和历史记录的保存告警仍会显示。清理中断会在报告和导出中提示，目录内容变化时重新核对保留容量。
- 新备份仅恢复已核实移除的 PATH 段，已占用的注册表目标会保留。
- 卸载 MSI 软件前核对实际操作的产品码、安装范围和两条卸载命令。软件清单也会识别改名或迁址后重新登记的产品。
- 清理同一目录时，复制和删除都会持续核对文件归属。若其他软件或服务中途接管，剩余内容会保留。已有文件被删除时，报告会提示部分失败和容量未核实。
- 连续处理多个目录时，安装登记未变就复用已核对的安装清单。发现变化会重新读取，减少大批量任务的等待。
- 联合卸载超时后，当前报告会跟进厂商程序的最终结果。清理会停止，核实卸载后可重新扫描并确认。
- 忽略规则核对期间，范围缩小时会撤回原勾选和预演，保留手动选择的卸载方式。核对失败可用键盘重试，不会重复卸载。
- 连续修改忽略规则时，首页和历史按保存顺序更新。重读成功后清除对应的错误提示。
- 卸载后复查会核对不同路径写法。其他软件使用相同目录时会保留文件。
- 批量重试只处理已核实的目标。暂时无法核实可稍后再试，复核已失效则停止重试。摘要保留跳过原因，隐藏已忽略项的旧报告。
- 从本次批量重试或继续处理中移除一项，稍后仍可重新核对并确认。
- 关闭忽略设置会跳过尚未开始的读取。忽略建议区分近名目录。保存遇冲突时刷新名单，重新分析后可再次确认。
- 卸载残留扫描和软件分析会再次核对忽略规则。读取失败或规则已变时，停止展示该次结果并撤回旧的清理范围。已取消的分析会跳过多余的规则读取。
- 清理、还原、移除 npm 和 Yarn Classic 全局包时都会核对个人及公共文件夹的位置。操作会保留这些文件夹及其上级目录。
- 重叠的扫描范围只统计一次。离开只读检查页会取消当前查询。开发环境检查会区分未找到和无法核实。系统痕迹会同时显示已知省略数和扫描不完整提示。
- 重新读取成功或切换记录页后，过期提示会自动收起。删除记录后，即使切换页面也能看到执行结果。
- 清理与目录迁移会复查个人库位置，包括操作期间新建的目录联接。确认清单、还原预览和忽略规则保留路径中的连续空格。
- 迁移前检查目录重叠及备份位置。长短路径指向同一位置、同一目录才可续办。源目录使用短名时，先换成完整名称再查询进度。更换目标或先复制子目录再迁移父目录后，按当前任务核对回退位置。升级后可用有效的旧记录继续回退。记录已满时暂停新增，已有任务可继续。其他迁移仍在使用的联接和副本会保留。旧任务与 Remova 的迁移记录目录重叠时会说明原因并停止切换。取消规划或复制时会停止查找旧记录。
- 专项缓存和安装包清理会等当前重试完成后再接受新清单。重试沿用原备份选项。切换语言时保留原报告的权限检查结果，批量勾选可区分只差空格的软件名称。
- 体检和缓存清理在核对期间锁定选择。离开当前页签或转去迁移会撤销尚未提交的确认，已提交的任务继续执行。切换语言会更新软件分析、清理和工具的错误横幅，无需重扫。切换目录后会清除旧的打开位置错误。成功重查预览会撤下对应错误。
- 损坏记录的核对、登记移除和厂商卸载分别显示进度。离页或重新扫描会取消旧复核。处理期间重开页面可查看进度并接收结果。请在离页前核对原安装记录、失败规则和备份位置，已显示的明细会在离页时清空。同名登记可按来源、登记键和列表序号区分。刷新后，进度跟随匹配的登记，结果保留选中时的序号。等待卸载结果时暂停相关操作。需要管理员权限时由你决定是否重启。npm 和 Yarn 操作仍在进行时，重新打开页面可接收结果。
- 离开系统管理页会取消尚未派发的操作。重复点击只处理一次。清理缓存后仅刷新当前打开的视图。
- 还原预览只在有文件明细时提供列表。需要手动恢复的文件与自动还原范围分开显示。
- 复核期间切换语言，确认框使用当前语言。查询目录状态或检查缓存不会再被误判为正在写入。
- 迁移提示分行显示待清理目录和使用中的目标，回退或收尾后更新。切换语言后，结果使用新语言。
- 目录读不到或候选数超出上限时，体检和卸载残留标明扫描不完整。连续两次完整扫描才比较结果。防火墙和全局命令行工具也会区分读取失败、数量受限和确实为空。
- 隐藏软件名称后，报告仍会区分取消官方卸载、取消清理和重启。缺失的短目录名不会影响对已核实上级的判断。
- 同名清单和 MSI 诊断在无法读取规则时提示重试。目录反查覆盖本地路径前缀，普通长文件夹名里的波浪号会按原名核对。
- 忽略规则识别带引号、环境变量和可核对的短目录名。目录被占用时仍核对忽略范围。扫描、批次、旧报告、复查队列和安装诊断会隐藏匹配的软件名。
- MSI 只读诊断保留无名称和仅含维护命令的登记。同一产品的安装位置冲突时，仅该产品的位置无法确认。
- 重新打开损坏安装记录或防火墙规则列表时，已关闭页面的读取结果不会覆盖当前状态。卸载器退出后，打开的损坏安装记录会刷新。
- 厂商卸载成功后取消残留清理，报告分别显示两步结果。目录反查会核对变量和短名登记。命令行工具刷新失败时不再显示旧清单。
- 后续卸载请求被拒时，先前的复查入口仍可使用。待重启的卸载会提示重启。网络规则和命令行工具在收到结果后才显示完整性提示。
- 单项和联合卸载会在启动厂商程序前再次核对安装记录。桌面软件或商店应用即使在同一天重装了相同版本，也需要重新确认。
- 软件改名或迁址后，如果当前 MSI 卸载命令仍指向原产品码，旧位置复查会保留关联，不再把它当作已消失的安装。
- 卸载器移走原先受保护的文件夹后，报告不会把它计入保留或释放空间。同名目录被重建时，容量会标为未核实。
- 安装追踪仍显示无法核实的登记差异，但不会把这些条目加入清理选择。其他有效项目可继续处理。
- 启用或禁用启动文件前会核对所列文件。文件已替换、移走或无法读取时，保留当前设置并提示重新核对。
- 损坏的启动标识不会解除重启保护。「全部工具 → 修复安装」会重新读取记录，区分仍需重启、保护已解除、已归档和无法确认，并防止重复提交。
- 忽略部分路径后，JSON、Markdown 和 HTML 明细仍会遮挡个人资料和未核实的位置，并保留其他行的操作范围、结果与原因。
- 忽略软件或路径后，报告仍保留备份状态、复核结果和复扫次数。隐藏提示不会再被当作软件名发起注册表核查。
- 批次预检期间禁用提权入口。取消确认后焦点回到当前可用的操作。长软件名不会挤走取消按钮。返回清单后，刷新和排序会按安装记录保持键盘位置。
- 同一批次结果的重复复查会合并。折叠的报告只在展开后读取明细，已隐藏的项目不能参与重试或续办。
- 批次汇总、上次尝试、重启后提醒和卸载复查会同步隐藏已忽略的安装。按名称忽略时，首页、清理历史、删除确认和 CSV 也会遮挡名称和相关备份路径。
- 移除忽略规则后，软件清单和首页数量会重新读取。重试成功会清除已恢复的清单错误，其他操作的错误仍可查看。
- 批量任务找回丢失的清理报告后会立即复核，无需先展开明细。卸载器退出前发起的深度核查，即使稍后才返回，也会标明核查时点。
- 批量预检或执行时拖入文件夹不会遮住取消按钮。取消批量确认或预检失败后，键盘焦点会回到批选操作。
- 缩小窗口时，搜索框和智能筛选可以继续输入。扫描页返回列表后，焦点会回到原安装行，若该行已被筛掉则回到搜索框。
- 取消窗口拾取后，未变的窗口会沿用已加载的图标或空结果。新窗口按需加载，临时读取失败仍可重试。
- 补充了当前用户安装的权限切换说明，并区分重启保护记录的几种恢复结果。
- 批量卸载从首次核对到启动厂商程序都检查安装登记。即使同一天在原目录重装相同版本，继续任务或重试也会跳过已换过的副本。
- 同一安装同时出现在两个登记视图时，保留执行目标自己的安装日期。
- 安装追踪会核对启动值及卸载登记的变化。扫描后被替换的登记不会进入备份或删除。
- 重启提醒文件被临时占用时，重新读取会保留有效提醒。损坏记录的诊断副本不会覆盖旧副本。
- 恢复旧启动项前会核对原文件。文件已替换、目标同名或写入结果不确定时，分别给出对应提示。
- 忽略规则会同步撤回旧详情和预览，报告保留计数和可用的还原入口。生成 AI 解读和摘要时会排除已忽略的路径，安装追踪结果也可按对应记录生成说明。
- 首页和软件页统一显示可见安装数量。读取失败时不再显示为零。清理、还原或返回首页时刷新可用空间。
- 批量任务最终核对期间可直接取消。卸载器稍后退出时，仍能查看退出前的复核记录，并重新检查未完成的来源。
- 小窗口中可用键盘滚动查看卸载警告。长软件名不再挡住详情操作，按空格批选会留在列表中。
- 智能筛选可在软件列表、详情和扫描页使用。中英文引导与当前操作按钮一致。
- 同路径的用户和系统 PATH 条目有各自的判断依据名称。HTML 报告会按界面语言说明操作状态和移除结果。
- 取消窗口拾取后会同步候选列表，失效窗口停止请求图标。取消扫描会及时停止后续快捷方式和登记读取。
- 优化长历史列表滚动，并区分同一秒的相似记录。批量报告展开时才加载详细路径。
- 修正同名软件在不同安装范围下使用相同登记路径时，多行同时高亮的问题。
- 选中父目录时，也会保留其中已忽略的子目录、其他软件的安装目录和同步冲突文件。使用 Windows 短路径或不同大小写时同样生效。
- 恢复旧版停用的启动项时，遇到同名文件会保留两份文件并提示冲突。
- 软件在核对期间被重新安装时，即使版本和目录未变，原卸载确认也会失效。外部卸载后迁到新位置的软件也不会再匹配旧位置。
- 备份或清理前会重新检查关联的注册表项。指向其他程序或已被替换的登记会保留。厂商卸载器已移除的登记会显示为不存在。
- 不同产品即使共用卸载命令或目录也能分别显示。编辑批量任务时会保留所选的备份设置。
- 批量任务在最后一次核对期间可以取消。打开其他工具时，任务不会在弹窗后悄悄启动。
- 备份期间取消的项目不会进入失败重试列表。已发生的备份错误、卸载失败和重启要求仍会保留。
- 重试在扫描或备份时中止，仍可查看和复核上次实际清理的结果。删除历史记录时新增的记录会自动显示。
- 迟到的卸载结果只更新对应请求。导出报告会区分仍在观察、重启后核实、已发起重启和失败。
- 注册表补查再次失败、超时或截断时，会保留同一轮已找到的结果。不同安装的两次空扫描不会被判为清理结果一致。
- 同一目录同时出现在用户和系统 `PATH` 时，勾选、确认、跳过记录和 HTML 报告均可区分操作范围。
- 释放空间只统计实际删除的文件和目录。检查或移除 `PATH` 条目不会计入目录体积，已不存在或删除失败的项目也不会增加受保护空间。
- 生成扫描解读、风险简报或报告摘要前会重新检查忽略规则。刷新列表后，智能筛选样本仍会排除与已隐藏软件重名的名称。
- 详细报告会隐藏未核实的注册表和 `PATH` 位置，即使选择包含完整路径也不会导出原始诊断信息。
- 窗口列表已满时，连续拾取的结果仍可打开。未变化的图标无需重复加载。取消核对后，迟到的结果不会再打开确认框。
- 小窗口中，卸载核对会保留目标和操作按钮。反向 Tab 可从结果标题返回可见控件，读屏软件可区分同名安装的批选和单独核对按钮。
- 取消大型清单比较后会及时停止读取。分块复核大量结果时，折叠的明细只需建立一次行号索引。
- 重启保护记录改名失败时，提示会指向原操作账户的本地数据目录，并说明如何检查文件占用和同名冲突。

#### 移除

- 移除基于软件大小和安装时间的清理建议、相关排序和闲置软件雷达。可用大体积筛选查看空间占用。文件日期无法确定软件的上次使用时间。
- 移除对指向缺失文件的隐私权限记录的扫描。请在 Windows 隐私设置中管理权限。失效文件关联检查和便携应用清单仍可使用。

### English 1.6.0

- Check product arguments before handing off to a vendor uninstaller. Respect current ignore rules during cache cleanup and flag unreadable locations.
- Review and select individual leftovers before forced cleanup. Go back to edit backup and pause options during two-step confirmation.
- Recheck global npm package versions before removal. Review individual firewall rules and npm packages before confirming a batch. If removal stops after deleting some commands, the result points you to the backup.
- Show the model endpoint before submitting smart filters and keep input method confirmation local. Preserve filter results when size estimates leave the list unchanged.
- Review what will be sent before requesting an explanation, risk brief or summary. Standalone cleanup reports stay local.
- Keep registration repair and command-line package outcomes on screen. Preserve the requested backup when refreshing the restore list.
- The restore list picks up backups created in other tools. Restart records larger than 1 MiB are kept for support review.
- Review the selection again after retrying a cancelled or failed rescan. When a single uninstaller takes longer than expected, Remova keeps checking its result in the current session.
- Broken install records list the keys to back up and remove. Check the plan again after switching uninstall methods. Rescans from a post-uninstall report only check leftovers.
- Regular analysis and the first scan after uninstall may preselect eligible low-risk items. Direct cleanup from the menu, report rescans and dedicated cache cleanup start with no selection. Review selected paths before cleanup. Installer candidates show modification dates.
- Show restart protection in pending tasks. Refresh history, delete selected records and return to an available live report.
- Improve keyboard focus, restore navigation, feedback privacy and upgrade instructions.

- New profiles start on Uninstall apps. Saved startup choices are preserved. Search from Home by name, publisher or window. Enable batch selection explicitly.
- Free up space, Startup & services and Activity group related tasks. Press Ctrl K to find tools. Rechecked caches require a fresh selection. Cleanup reports separate actions from verification.

#### Download and verify

The Windows installers are unsigned. Windows may show an unknown publisher or SmartScreen warning.

Download the package that matches your current installation and `SHA256SUMS.txt` from the official release page. Choose NSIS (EXE) for the current user, MSI for all users, or ZIP for the portable edition. The release also includes the software bill of materials, `SBOM.cdx.json`.

Open PowerShell in the download folder. Replace the example filename with the name of the EXE, MSI, or ZIP you downloaded.

```powershell
Get-FileHash -LiteralPath '.\Remova_1.6.0_x64-setup.exe' -Algorithm SHA256
```

Compare the hash with the entry for that filename in `SHA256SUMS.txt`. Run the installer or extract the portable ZIP to a new folder only if the hashes match.

Updates require a manual download. Before upgrading, let any uninstaller finish, save your report, and restart Windows if prompted. If you return to 1.5.3, keep your backups and migration receipts. That version leaves the saved software inventory untouched. See the [upgrade and recovery guide](https://github.com/Tsuki-hash/Remova/blob/v1.6.0/RECOVERY.md).

#### Added

- Use **Software changes** to preview and save a local desktop software inventory. Compare it later to see new or missing registrations and changes to versions or locations. After an external uninstall, filter a new read-only scan by the old location. Review the results in **Free up space → Leftovers** before cleaning up.
- Reopen a batch summary in the same session and resume only unstarted items after checking their identities again. Failures and unknown outcomes appear separately.
- Identify a visible window with the keyboard or a drag crosshair. Match its executable to local installations and inspect references to shared hosts.
- Compare versions, account scope, and directories for installations with the same name. App details flag conflicting or incomplete registrations.
- Inspect direct sign-in entries for the identified program in the current account. Remova checks the full `Run` command before disabling or restoring an entry and verifies the result afterward.
- Check for personal data before starting a vendor uninstaller. Review other installations and verified locations. Remova keeps protected or unverified folders. Batches pause for individual review when needed, even if no leftovers were selected.
- Recheck completed deletions in the cleanup report. See separate results for user and system `PATH` entries, registry sources, and follow-up scans. Audit exports use one confirmed snapshot.

#### Changed

- Global CLI packages appear before size estimates finish. Stop the scan to measure individual packages, or refresh to discard old results.
- Sort software by install date. Narrow lists show dates under names. Invalid dates are excluded from recent installs, and unavailable dates sort last in either direction.
- Cache and installer scans distinguish unverified items kept on disk from results omitted by scan limits.

- Folder moves show each step from planning through cutover and completion. Regenerable caches have a dedicated check. Filter global tools by npm, pnpm or Yarn Classic. Restoring or discarding a Yarn backup requires a current status check.
- Activity includes pending tasks, the current batch and the latest report from this session. Uninstall and cleanup settings link to ignore rules, backups and activity.
- Remova hides while you drag the crosshair and returns on release or cancellation. Software changes starts with a collapsed list. Smart filters check the model settings and offer local filtering.
- Specialty cache cleanup checks each folder independently, flags unverified locations before selection and simplifies the confirmation.
- Home brings common tasks, the installed app count, free disk space, and the latest cleanup together. In narrow windows, hover over or focus a navigation icon to see its label.
- The software list separates search from filters and sorting, and shows versions and installation sources. App details bring storage, actions, and installation comparisons together.
- System management, tools, settings, and cleanup reports share icons, status indicators, and light and dark themes. The system drive overview shows a usage bar, and folder lookup can show multiple installations side by side.
- Open the window list while the software inventory is loading. Arrow keys skip closed windows, and cancelling the uninstall review preserves the previous selection.
- Review the target version, retained data, uncertain locations, and backup scope together. For combined uninstall and cleanup, optional backups run before the vendor uninstaller. After verified removal, Remova automatically cleans the selected items that still qualify.
- Wait for slow uninstallers without terminating them. An MSI restart request defers the current item. An initiated restart stops the queue.
- Recheck directory contents, object identity, and ownership by other apps before backup and deletion. After the vendor uninstaller exits, cleanup stays within the confirmed selection and leaves unselected parent folders intact.
- Distinguish read-only files, permission failures, and verified file locks. Remova offers to stop a process only after confirming that it holds the file. Retries start with a fresh report. Closing it cancels a pending process confirmation. Requesting another preview retires the old plan. Screen readers can distinguish the apps, folders and processes.
- Preview the verification summary before copying. Detailed audit reports use reason categories and hide protected locations even with full paths enabled.
- Generate scan explanations, risk briefs, and report summaries only on request. Changing the language or model clears old text without sending a request.
- Use smart filters for filtering and analysis. Review selections in the batch bar before taking action. By default, only selected apps in the current results are included.
- Recent installation filters, the overview and offline search use the last 30 local calendar days including today. Compact rows flag a missing uninstaller or a large app.

#### Fixed

- If a combined uninstall times out, cleanup stops. Keep Remova open for the final result. Once removal is verified, scan again and confirm the selection.
- When a pending ignore check narrows a scan, Remova clears the old selection and preview while keeping your uninstall method. Retry a failed check by keyboard without repeating the uninstall.
- Home and History apply ignore changes in order. Reloading the rules clears the corresponding read error.
- Follow-up checks recognize alternate folder spellings and keep files when another app uses the same folder.
- Batch retries process verified items only. You can retry a temporary check failure. Expired reviews stop offering retries. Summaries explain skipped items and hide earlier reports for ignored apps.
- Leave an item out when retrying or resuming a batch and review it again later.
- Closing ignore settings skips reads that have not started. Suggestions distinguish similar folder names. A conflict reloads the list so you can analyze again and confirm.
- Leftover scans and app analysis recheck ignore rules. If the rules change or cannot be read, Remova withholds the results and withdraws the previous cleanup scope. Cancelled analyses skip redundant reads.
- Cleanup, restore and removal of global npm or Yarn Classic packages protect personal and public folders and their parents, including after a move.
- Overlapping scans count each item once. Leaving a read-only check cancels its query. Developer tools distinguish a failed check from a missing component. System traces report known omissions even when the scan is incomplete.
- Successful retries and changes of view in Activity clear stale read errors. You still see the result if you leave while deleting entries.
- Cleanup and folder moves recheck personal library locations, including newly created junctions. Confirmation lists, restore previews and ignore rules preserve consecutive spaces in paths.
- Folder moves check for overlapping folders and reserved backup locations. Long and short destination paths must resolve to the same location and directory. Review the full source name before checking the progress of a move. Rollback checks the current move even after changing destinations or previously copying a subfolder. Valid older records remain usable after upgrading. A full history stops new entries without preventing recovery. Links and backups used by other moves stay protected. Older moves that overlap the Remova move history folder show why switching is unavailable. Cancelling a plan or copy stops the search for older records.
- Cache and installer cleanup wait for a retry to finish before accepting a new selection. Retries keep the original backup choice. Switching languages preserves permission checks on the same report. Screen readers can distinguish checkboxes for app names that differ only in spacing.
- Cache selections stay fixed during review. Leaving a system drive tab or opening folder migration cancels pending prompts. Requests already sent continue to run. Switching languages updates error banners for analysis, cleanup and tools without a new scan. Changing folders clears the previous open error. A successful preview clears its own previous error.
- Checking a record, removing its registration and running the uninstaller show distinct progress. Leaving or rescanning cancels an outdated check. Reopen the page while a request is running to see its progress and receive the result. Check the original record, failed rules and backup location before leaving. Displayed results clear when you leave. Matching records are distinguished by source, key and list position. Progress follows the matching record on refresh. Results show its position when selected. Related actions pause while an uninstall result is pending. You decide whether to restart with administrator rights. Reopen global packages while an npm or Yarn action is running to receive its result.
- Leaving system management cancels actions still awaiting approval. Repeated clicks during a check start one operation. Only open views refresh after cache cleanup.
- Restore previews only offer a file list when entries are available. Files requiring manual recovery appear separately from automatic restore.
- Confirmations use the language selected during preflight. Remova no longer treats folder status checks and cache scans as writes.
- Migration notices show the old folder and the active target on separate lines. They update after rollback or cleanup and use the language selected when the operation ends.
- Checkup and Leftovers now flag unreadable folders and limits on candidates. Comparisons require two complete scans. Firewall and global CLI results also distinguish incomplete scans from empty lists.
- Reports distinguish a cancelled uninstall, cancelled cleanup and a restart even when app names are hidden. A missing short folder name no longer affects verified parent folders.
- The installation list and MSI diagnostics prompt you to retry unreadable rules. Folder lookups handle local path prefixes and literal tildes in long names.
- Ignore rules recognize quotes, environment variables and verified short folder names. Folder checks stay active while a directory is busy. Scans, batches, existing reports, follow-up lists and installation diagnostics hide matching app names.
- Read-only MSI checks include unnamed and maintenance-only registrations. A location conflict affects only the product in question.
- Reopening broken install records or firewall rules discards stale results. The open records list refreshes when the uninstaller exits.
- If you cancel cleanup after a successful uninstall, the report shows both outcomes. Folder lookups check registrations with variables and short names. A failed CLI refresh clears the old list.
- A rejected request preserves an earlier uninstall review. Pending restarts are shown separately. Firewall and CLI tools wait for the scan result before reporting incomplete data.
- Cleanup respects installation and service references through directory junctions. Uninstall checks distinguish whole products from patches, features and repairs and verify ownership of different uninstall programs.
- Reports retain the latest rescan after details are hidden. Batch preflight stays cancellable, failed cancellation requests can be retried, and closing the window checks again for active work.
- Restore confirmation shows the affected PATH scopes. Registry conflicts refer to existing keys or values. Leave the backup files in place.
- Batch results keep warnings about saving reboot protection, reminders and history after recovery or filtering. Reports and exports flag partial removal and recheck retained sizes when folder contents change.
- New backups restore only confirmed PATH removals and keep occupied registry destinations intact.
- MSI uninstalls check the action’s product code, installation scope and both uninstall commands. Inventory comparisons also recognize a product registered under a new name or location.
- Backup and deletion keep checking ownership within a folder. If another app or service takes it over, cleanup stops and preserves the remaining files. The report flags any partial removal and marks the size as uncertain.
- Cleanup reuses the installation list across folders while registrations remain unchanged and refreshes it on changes, reducing delays in large batches.
- Individual and combined uninstalls recheck the installation immediately before launch. Reinstalling the same desktop or Store version on the same day requires fresh confirmation.
- Old-location checks recognize a renamed or moved MSI installation when its current uninstall command still refers to the original product code.
- Folders removed by the vendor no longer count toward protected or reclaimed space. The size is marked unknown if a folder is recreated at the same path.
- Install tracking keeps unverified registry changes visible in the comparison and excludes them from cleanup, so verified selections can proceed.
- Startup changes now verify the listed file. If it was replaced, moved or cannot be read, Remova leaves the setting unchanged and asks you to review it again.
- Malformed boot identifiers keep restart protection active. **All tools → Repair installs** rechecks the record, distinguishes a pending restart, a cleared block, an archived file and an unknown state, and prevents duplicate requests.
- After a path is ignored, JSON, Markdown and HTML details still withhold personal and unverified locations and retain the scope, outcome and reason for other entries.
- Reports retain backup status, verification results and rescan counts after exclusions change. Registry checks no longer use a hidden app’s placeholder as a search term.
- The elevation button stays disabled during batch checks. Dismissing confirmation returns focus to an available action. Long names leave room for Cancel. List refreshes keep keyboard focus on the same installation.
- Repeated checks of the same batch result share one request. Details load when expanded. Hidden items are excluded from retry and resume actions.
- Batch results, previous attempts, restart reminders and uninstall reviews respect ignored installations. Name rules also mask the app name and related backup path on Home, in history, in deletion prompts and in CSV exports.
- Removing an ignore rule refreshes the app list and Home count. A successful retry clears the inventory error while keeping unrelated errors visible.
- Recovered batch reports are verified immediately, even while collapsed. Deep checks started before the uninstaller exited keep that label even if the results arrive later.
- Dropping a folder during batch checks or execution leaves Cancel accessible. Cancelling confirmation or failing a preflight check returns keyboard focus to the batch controls.
- Search and Smart filter keep keyboard focus when the window narrows. Returning from a scan focuses the original installation row or the search box if that row is filtered out.
- Cancelling window selection preserves loaded icons and empty results for unchanged windows. New windows load their icons as needed, and transient failures can be retried.
- Clarified what can be recovered after switching privileges for a per-user uninstall and how to interpret restart protection recovery results.
- Batch uninstall now checks the installation from the first review through vendor launch. Resume and retry skip a replacement even if its version, folder and install date match.
- Duplicate registry views retain the selected installation’s own installation date.
- Install tracking rechecks startup values and uninstall records before backup and deletion. Replaced records are preserved.
- A temporary file lock no longer clears a valid restart reminder. Diagnostic copies of damaged records keep their predecessors.
- Restoring a legacy startup item checks the original file and distinguishes a replacement, a name conflict and an unconfirmed write.
- Ignore rules now clear stale details and previews while retaining report totals and recovery access. AI explanations and summaries exclude ignored paths and can use verified install tracking records.
- Home and Software show consistent visible app counts. An unavailable list no longer appears empty. Free space refreshes after cleanup, restoration and navigation back to Home.
- Cancellation stays accessible during final batch checks. Late uninstaller results preserve earlier review evidence and the option to retry incomplete sources.
- Keyboard users can scroll uninstall warnings in small windows. Long names leave detail actions within reach, and selecting a batch item with Space keeps focus in the list.
- Smart filter works in the app list, details and scan results. Both language guides use the current button names.
- User and system PATH entries with the same text have distinct evidence labels. HTML reports translate status and removal results.
- Cancelling a window pick resynchronizes the list. Stale windows stop requesting icons, and cancelling a scan stops pending shortcut and registry reads.
- Long history lists scroll more efficiently and distinguish similar records from the same second. Batch reports load detailed paths when expanded.
- Highlight only the selected installation when apps share a name and registry path across installation scopes.
- Protect ignored subfolders, other apps’ installation folders and sync conflicts when a parent is selected, including when Windows short paths or different letter case are used.
- Keep both files and report a conflict if a sign-in entry disabled by an older version would overwrite a file with the same name.
- Require fresh confirmation after a reinstall, even at the same version and location. Stop matching an old location when the app has moved since an external uninstall.
- Recheck related registry entries before backup and cleanup. Keep entries that have been replaced or now point to another program. Mark entries removed by the vendor uninstaller as missing.
- Keep separate products visible when they share an uninstall command or directory. Preserve the backup setting when a batch is edited.
- Allow cancellation during the final batch check and prevent cleanup from starting behind another tool’s dialog.
- Exclude items cancelled during backup from failed-item retries. Preserve actual backup errors, uninstall failures and restart requirements.
- Keep the last cleanup report available for verification if a retry stops during scanning or backup. Show newly added history entries even when another record is being deleted.
- Apply late uninstall results only to the corresponding request. Exports distinguish ongoing observation, verification after restart, a restart already initiated and failure.
- Keep registry matches from the same round if a retry fails, times out or returns partial results. Two empty scans of different installations no longer count as agreement.
- Distinguish user and system `PATH` entries for the same folder during selection and confirmation, in skipped results and in HTML reports.
- Count freed space only for deleted files and folders. Changing `PATH` does not add the folder size. Missing items and failed deletions no longer inflate the protected total.
- Check ignore rules again before generating scan explanations, risk briefs or report summaries. Smart filter samples still exclude names shared with hidden apps after a refresh.
- Withhold unverified registry and `PATH` locations and raw diagnostics from detailed reports, even when full paths are enabled.
- Keep newly picked windows available when the list is full. Reuse unchanged icons. Cancelling a pending review prevents a late confirmation dialog.
- Keep the target and actions visible in small uninstall dialogs. Shift+Tab returns to a visible control from the results heading. Screen readers can distinguish batch selections and individual review buttons for same-name installations.
- Stop reading large inventories promptly on cancellation. Index collapsed details once when verifying long cleanup reports in chunks.
- Point to the original Windows account’s local data folder when a damaged restart record cannot be renamed. The message explains how to check for file locks and name conflicts.

#### Removed

- Removed cleanup recommendations based on app size and age, the corresponding sort orders, and the idle-app radar. Use the large-app filter to check space. File dates cannot establish when an app was last used.
- Removed scanning for privacy permissions pointing at missing files. Manage permissions in Windows privacy settings. Remova still checks broken file associations and keeps the portable app catalog.

## [1.5.3]

本版提供未签名 Windows 安装包。Windows 可能显示发布者或 SmartScreen 提示。

### 下载与校验

从此发布页下载所选发行包和 `SHA256SUMS.txt`。在下载目录打开 PowerShell，将示例文件名替换为实际下载的 EXE、MSI 或 ZIP 文件名。

```powershell
Get-FileHash -LiteralPath '.\Remova_1.5.3_x64-setup.exe' -Algorithm SHA256
```

将输出的 Hash 与 `SHA256SUMS.txt` 中同名文件的摘要比对。一致后再运行安装程序或解压便携版。

从 1.5.2 或更早版本升级到 1.5.3，以及从 1.5.3 升级到后续版本，都请从官方发布页手动下载并校验对应渠道的发行包。

### 新增

- 首页可直接打开软件卸载、系统盘体检、大目录和孤儿残留，并显示最近一次清理结果。也可在设置中选择启动后直接打开软件列表。
- 「待处理」汇总卸载后复查、即将到期的备份、可继续的目录迁移和正在进行的安装追踪。
- 从磁盘雷达的增长项查看引用时，核实为固定可再生缓存的目录可以进入单目录清理预览。体积在打开预览时测量，目录默认未勾选。
- 普通权限下，默认位置中符合条件的 Yarn Classic 独立包可备份后移除，并可恢复原始 Yarn 目录。全局 CLI 包页也提供手动卸载指引，pnpm 清单保持只读。
- 「系统痕迹与便携应用」可在本机登记便携应用候选，之后可从清单打开文件位置或移除登记。
- WinSxS 分析可打开微软的 Windows 清理说明，供用户确认后在 Windows 中处理。
- 增加项目网站，提供产品介绍、下载入口和 SHA-256 校验说明。「设置与帮助」可打开 GitHub 反馈表。

### 修复与改进

- 批量卸载列出待处理的软件并逐项执行。按名称或发布者忽略的软件会退出已选队列，执行前也会重新检查忽略规则。遇到失败时保留未处理的软件。
- 管理员启动第三方卸载器前会核验文件及其所在目录的写权限。若无法确认，改用普通权限启动 Remova 或通过 Windows 设置卸载。
- 当前用户 NSIS 安装能识别无效的 WebView2 零版本记录，更新时会核对已安装目录。全机 MSI 单独保存安装位置，并检查机器范围的 WebView2，支持其他 Windows 用户启动。若所选目录已用于当前用户安装，MSI 会提示另选目录。两种渠道可在各自目录升级和卸载。
- 清理历史可搜索和导出全部保留记录，切换页面期间仍会等待正在进行的历史修改。删除或清空记录后首页自动刷新，删除单条记录后键盘焦点移到相邻记录。最近清理时间也支持旧记录的 Unix 秒格式。
- AI 设置清除旧服务地址中的登录信息，并按服务来源显示已保存密钥的状态。服务地址移除查询参数与片段后才能保存，自定义 AI 密钥由 Windows DPAPI 加密保存。
- 便携检测使用完整的安装目录登记，按等价 Windows 路径识别已登记程序并去重。便携检测、闲置软件、损坏安装和安装来源组会提示清单读取不完整。
- npm 全局包识别用户和全局配置中的安装前缀，支持含主目录和行内注释的配置。复制备份前会核对整批容量、目录深度与路径清单大小。路径清单超限时会提示分批重试，备份失败时会清理空会话。
- 全局工具清单识别独立的 PowerShell 命令，并在移除 Yarn 包前核对所选目录、身份及已知版本。
- 工具链搜索在目录变化或刷新失败时清除旧结果。痕迹扫描支持键盘重试，隐私、便携程序与文件关联可分别重试。切换面板后可继续查看包操作的结果。CLI 配置诊断仅展示可识别的本机路径。
- 安装来源按页显示，展开家族后才显示详细记录。目录反查保留无名登记及合并产品的其他安装位置。系统盘体检达到顶层条目检查上限时，会提示可能还有目录未经检查。
- 清理历史的删除按钮会向辅助技术提供软件名和时间，批量卸载进度条也会提供名称。重复提交旧的历史删除请求不会移除另一条相同记录。

- 磁盘雷达分别显示基线和本次扫描的时间与范围。复扫期间可查看上次完成的结果，盘符读取失败后可重试，没有可比目录时会说明原因。
- 从单目录预览返回磁盘雷达时，恢复原增长项的焦点和滚动位置。缓存预览会核对目录身份，并区分占用下限与未知的可回收空间。
- 软件清单和磁盘雷达用条形显示已知体积，安装目录含额外空白时，大体积筛选也会采用估算值。磁盘体检在标签页上方显示目录链接和处理建议，达到扫描上限且有目录未显示时会提示截断。软件详情可展开核对可用的卸载方式。
- 新手引导随软件选择、残留检查和清理结果更新。残留按建议确认、可安全清理和默认跳过分组。只有已确认归属的低风险残留才有资格默认勾选。高风险操作可长按确认，也可选择「使用两步确认」后再确认具体操作。
- 清理前可查看备份覆盖范围和 7 天保留期限。
- 清理报告可直接定位失败、跳过或待重启明细，并提示重启后复查。项目体积按扫描结果估算，缺少数据时显示未知。同组项目原因一致时才在首屏归纳。导出完整 HTML 前会提示报告可能包含本机路径。
- 报告和残留依据的滚动遵循系统减少动画设置。确认弹窗中的详情标题可用键盘到达。刷新 Yarn 包、测量单包体积和删除备份后，键盘焦点会留在可继续操作的位置。
- 清理明细会为适合提权复查的访问拒绝项目提供管理员重启入口。删除防火墙规则和分析组件存储前会提示所需权限，重启后仍由用户发起操作。组件存储诊断会区分 DISM 未返回建议和明确不建议清理。
- 切换孤儿残留扫描范围时清除旧结果。取消软件体积估算时，其他工具的尺寸扫描可继续进行。
- 安装试用历史保存失败时仍可结束追踪并查看本次比较。安装追踪会保留 Yarn 恢复文件。创建 Yarn 备份前按目标磁盘的分配单位核对空间，中断后可继续恢复。
- 目录迁移先读取现有状态，从预检开始可以取消，并显示当前操作阶段。复制前核对本地 NTFS 卷、目标父目录身份和可用空间。切换前核对普通文件的隐藏、只读等属性，并复核改名后的备份。迁移会保留隐藏等目录属性。
- 自动迁移在切换前拒绝无法保留的 NTFS 压缩与大小写设置。源中有链接、EFS 加密项或目录命名数据流，或目标继承 EFS 加密时会提示手工处理。旧卷上的待处理任务可查看路径和手工恢复提示。中断时清理未完成的暂存文件。指向同一目录的迁移会沿用原记录。
- 备份页显示到期时间。卸载复查提醒保存失败会列在单次和批量清理报告中。损坏的提醒可在确认后存档并重置。
- CLI 残留诊断可单独重试，npm 仓库地址只显示来源站点。扫描达到上限或配置无法读取时会标明结果不完整。清单刷新后会重新确认待移除的 npm 包及其目录。Yarn 已有备份时可从清单跳到备份区，恢复或丢弃备份后仍可用键盘继续操作。
- 应用内安装只在发行版提供更新清单和对应签名时显示。再次检查确认没有可用更新后会清除旧入口。取消 NSIS 卸载时保留安装渠道登记。
- 发布时核对更新清单与对应安装包签名。可根据最终安装包和校验摘要生成 WinGet 清单。
- 更新 Windows 运行时依赖 `cookie` 至 0.18.3。
- 首次分析更快：注册表默认值和快捷方式读取改为并行只读批次，结果顺序与取消行为不变。
- 已安装全机 MSI 后，当前用户版安装器会拒绝写入同一个目录（向导与静默安装均生效，目录别名、大小写和短路径同样识别），原安装的文件和登记保持不变。
- 当前用户版卸载完成后会清除自己登记的安装位置，全机 MSI 此后可复用该空目录；更新过程中仍保留登记。
- 全机 MSI 不再把安装期目录检查组件安装到程序目录。
- 同名软件的多条等价登记不再因顺序被拆开，列表显示和登记别名保持一致；用户级登记仍与全机登记分开。
- npm 全局目录按 npm 实际配置语义读取：带引号的键、缩进或未闭合的节头写法不再选错目录；无法可靠解析时不提供任何目录，并明确标为读取失败，移除入口同样拒绝。
- 指定但不可读的 npm 全局配置会在残留诊断中报告为读取失败，不再显示扫描完整。
- 待重启期间不再删除备份会话（手动删除与到期清理均停止）。
- 未启动的扫描预留会在 60 秒后自动回收，已开始的扫描不受影响。
- MSI 诊断按页显示并标注读取不完整的状态，刷新失败后不保留旧结论。
- 历史面板在清理落盘后自动刷新；删除成功但重读失败时不再恢复旧记录。同一分钟内的同名记录在删除按钮和确认信息中带时间与备份目录。
- 迁移面板在另一任务结束后重新读取状态，不会停留在「正在检查迁移状态」。
- 损坏安装记录的操作按钮和确认信息带安装路径与产品代码，复查时按登记与产品代码共同比对。
- 本地发行暂存固定使用已核验提交的说明文字，暂存期间修改文件或切换提交会失败，且不会留下可误用的完成目录。
- 发行说明中的应用内更新承诺检查不再受空格、加粗或 HTML 注释影响。
- 软件物料清单的序列号改为符合规范的 UUIDv5，版本变化时可区分。
- 更新 Serde 到 1.0.230，并更新开发工具链中的 minimatch。

## [1.5.2]

本版提供未签名安装包，更新请手动下载。Windows 可能显示发布者或 SmartScreen 提示。

### 下载与校验

从此发布页下载所选发行包和 `SHA256SUMS.txt`。在下载目录打开 PowerShell，将示例文件名替换为实际下载的 EXE、MSI 或 ZIP 文件名。

```powershell
Get-FileHash -LiteralPath '.\Remova_1.5.2_x64-setup.exe' -Algorithm SHA256
```

将输出的 Hash 与 `SHA256SUMS.txt` 中同名文件的摘要比对。一致后再运行安装程序或解压便携版。

### 新增

- 软件页可直接打开磁盘雷达。磁盘目录可反查安装登记、桌面与开始菜单快捷方式及服务路径，并查看已识别的软件详情。拖入未匹配的文件夹也能开始反查。
- 文件夹反查取消后会列出已查完的来源。从软件详情返回反查，或从反查返回磁盘雷达时，会恢复之前的焦点和滚动位置。
- 文件夹反查会向读屏软件播报未发现引用、部分来源未查完和扫描取消的状态。
- 软件详情分开显示登记大小和已测得的安装目录大小，并列提供关联扫描和卸载。清理预览入口移到已选摘要旁，勾选变化时会提示重新检查。
- 软件详情可展开查看磁盘测量范围，并把应优先核对的关联项和判断依据放在扫描结果上方。
- 软件列表可从搜索旁选择排序，体积排序使用安装登记。卸载等待期间显示一条状态，清理报告顶部直接显示处理计数、备份和复查入口。
- 工具和详情页提供带文字的返回按钮。再次点击侧栏当前的工具箱、设置或软件项，可回到该栏目的首页。
- 软件列表支持用方向键浏览。搜索或筛选无结果时，可一键清除条件。
- 卸载要求重启时，软件页会保留一条待复查提醒。重启后可重新核对 Windows 安装登记。
- 磁盘雷达支持手动保存一次占用快照。同一卷和同一扫描范围下，可比较完整测得的目录并反查增长项。
- 安装追踪可为软件试用命名，并在工具箱和匹配的软件详情回看只读记录。记录标明采集范围和同期出现的变更。
- 安装追踪轮流扫描各目录，即使程序目录很大，用户数据目录也能参与采集。

### 修复与改进

- 更新 Rust URL 解析依赖，修复某些异常 URL 可能导致的崩溃。
- 软件清单只接受最新刷新的结果，避免旧响应覆盖当前列表。
- Remova 已运行时，将新的命令行分析请求交给当前窗口。卸载确认和清理期间，等待当前操作结束后按收到顺序处理。
- 白名单支持查看和撤销路径规则。
- 切换 AI 配置后，隔离旧配置的缓存和迟到响应。

- 清理历史支持从界面导出 CSV，并提示损坏记录的数量。
- 单次清理取消时在结果页首屏显示取消状态和实际计数，已完成的官方卸载会单独标出。
- 清理确认的长按按钮直接显示本次要清理的项目数量。
- 清理明细会说明哪些项目因备份副本无法验证而被保留。
- 系统盘空间体检适配实际盘符，注册表复查不再显示上一次的命中。
- npm 命令诊断按 Windows 命名习惯比对，安装包扫描明确限制文件探测次数。

- Windows 发行预演、本地打包和发布使用相同的 Node 和 Rust 版本。
- 发行 SBOM 按 Windows x64 产物的实际依赖图生成。
- 更新便携版下载、卸载和数据保留说明。

## [1.5.1]

本版提供未签名安装包，更新请手动下载。Windows 可能显示发布者或 SmartScreen 提示。

### 下载与校验

从此发布页下载所选发行包和 `SHA256SUMS.txt`。在下载目录打开 PowerShell，将示例文件名替换为实际下载的 EXE、MSI 或 ZIP 文件名。

```powershell
Get-FileHash -LiteralPath '.\Remova_1.5.1_x64-setup.exe' -Algorithm SHA256
```

将输出的 Hash 与 `SHA256SUMS.txt` 中同名文件的摘要比对。一致后再运行安装程序或解压便携版。

### 修复

- AI 清理报告在切换语言后可正常重新生成。旧请求的晚响应不再影响当前报告，同一轮手动重试不会重复发送。
- 孤立残留页保留上次清理的计数、逐项结果与跳过原因。重扫为空、读取失败或离页返回后，仍可查看保留对象及重新扫描建议。
- 孤立残留在预演及删除前重新核验安装归属。同一目录被新安装接管或归属无法确认时保留，避免旧扫描结果清理新安装内容。
- 孤立残留清理绑定本次扫描的对象和代次。无备份清理持有已核验的文件句柄直至删除完成，同名新建对象会保留。
- 服务及计划任务查询可取消并限制等待和输出。查询失败或结果超限时会明确提示，重复取消清理会显示受理状态。
- 卸载后最终核验暂时失败时保留复查凭据，方便稍后重试。历史中个别坏行会显示缺读数量，其余有效记录可继续查看和导出。
- 文件关联扫描的失败和不完整提示会直接显示在页面上。配置手册补充安装追踪快照的保存、加密与清除说明。
- 清理前核对本次扫描的文件和目录身份。对象被替换或类型变化时保留，无法在重启时核验的文件会保留供重扫处理。
- 接受取消后停止残留删除。卸载成功后的旧扫描会清空，等待风险说明或确认时改选会使原确认失效。
- 安装追踪在采集时限制快照字节数，并在持久化时释放全局扫描锁。迁移探针随句柄关闭自动清除，补偿记录反映实际结果。
- 重开磁盘体检可继续等待进行中的 WinSxS 分析。孤儿目录扫描在保持排序和遗漏计数的同时限制候选占用。
- 审计导出默认遮盖 Windows 实际用户配置目录。残留详情可按动作切换，并支持键盘关闭后返回对应行。
- 卸载复查记录可在同一会话内切换应用后继续。需要重启的卸载结果会常驻显示，自动复扫期间拖放不会切换当前应用。
- 检查清理计划时只显示进度。取消清理和取消批量操作仅作用于对应的实际清理任务。

- AI 分析默认省略路径。允许发送脱敏路径时，常见本地路径中的用户目录名会打码。

- Remova 重启后可查看上次安装追踪的变更，或放弃快照后重新开始。需要清理时，请在同一次 Remova 会话内开始并结束追踪。
- 可再生缓存清理使用 Windows 提供的目录位置。系统维护正在运行或状态无法确认时，保留 CBS 临时文件。
- 防火墙清理会核对所选规则、注册表备份和程序路径。修改过的规则和程序已恢复的规则会保留。
- 目录迁移在切换或回滚中断后可恢复原目录。恢复会核对两份数据，保留迁移目标和任何已占用原路径的内容。
- 从卸载报告继续复查时，重新核对 Windows 安装登记。软件仍在登记中或无法核实状态时保留相关文件。
- 同一路径的目录和 PATH 条目可分别勾选。清理预览和执行使用各自选中的动作，改选后旧预览会自动失效。
- 专项清理核对最新扫描中的动作和目标。目标发生变化时保留现有内容，并提示重新扫描。

## [1.5.0]

本版提供未签名安装包。请下载同页的 `SHA256SUMS.txt`，用 `Get-FileHash -Algorithm SHA256` 核对下载文件后再运行。

### 新增

- 新增「系统痕迹与便携应用」只读报告：列出 ConsentStore 隐私授权中指向已不存在程序的孤儿条目，以及防火墙规则中发现的便携应用候选。界面会说明各数据来源的支持范围。
- **目录迁移（junction）**：从空目标开始复制，检查路径、卷、容量和文件类型。复制可取消并在同一对目录继续，切换前校验内容后在原路径创建 junction。收尾在确认后移除已验证的备份。备份尚在且两侧内容一致时可回滚。
- 新增「全局 CLI 包」清单（npm / pnpm / yarn 只读）：npm 全局包支持在确认后删除——严格准入（仅确认的全局 node_modules 下的普通包目录，拒绝符号链接/junction/路径穿越/裸 scope）、删除前整包与命令 shim 导出到安全备份、备份失败不删、服务端新扫描复核；pnpm 与 yarn 保持只读（链接布局评估后再开放）。
- 「C 盘空间体检」面板新增可再生缓存清理：仅限固定布局（Windows 更新下载缓存、系统/用户临时目录、崩溃转储、WER 报告、着色器缓存），默认不勾选，确认时明示不创建备份（内容会自动重建）；只删内容、目录本身保留，被占用文件如实跳过并逐项记账释放量；系统组件服务（servicing）进行中时 CbsTemp 暂不可清理。

### 修复

- 安装追踪可正常记录快照。追踪时提示何时结束，有变更结果时才显示清理入口。
- 官方卸载后核对 Windows 登记。软件仍登记或无法确认时保留相关文件，并在卸载器要求重启时提示下一步。
- 软件清单读到一部分时，仍可操作已显示的软件，并可重试读取完整清单。
- 重新打开 C 盘空间体检会沿用正在进行的检查。离开清理页面后仍可查看结果，扫描取消未生效时继续显示进度。
- 浏览列表时从本机应用读取图标，限制同时读取的数量，并短期复用没有图标的结果。
- 模型设置拒绝重定向的目录和硬链接文件，并提示检查本地设置的读写权限。
- 卸载结果按软件单独显示。残留扫描取消或失败后可在原软件的结果中重试。
- 清理预览直接显示计划删除和跳过数量。启动项和服务详情打开时会读出当前项目标题。
- 工具链审计直接检查本机 SDK 路径。
- 磁盘占用按已处理位置或子文件夹显示进度，其他扫描按已知阶段显示进度。未确定扫描范围时显示当前动作和累计数量。
- C 盘空间体检显示各项检查进度，并优先呈现容量及已返回的结果。目录链接扫描达到上限时标明部分结果。
- 旧版 Windows 在还原预览中显示备份文件的位置和手工复制方法。目标卷不支持安全写回时，会报告受影响的位置并保留备份及已有文件。
- 「还原备份」显示备份来源和可用操作。无法自动还原的备份提供打开文件夹的入口。
- 孤儿残留页统一使用「默认跳过」，并在对应条目旁说明近期写入、共享组件等原因。
- 启动项、服务、计划任务和工具列表共用软件图标解析。能从包标识、程序资源或明确的安装目录关联到应用时显示真实图标。
- 孤儿残留页显示清理建议、来源分组、已知大小和选中项汇总，完整路径可在判断依据中查看。
- 全局侧栏统一导航样式。启动项、服务、计划任务和孤儿残留归入「系统管理」，窄窗口可悬停或聚焦查看名称。
- 软件列表补充读取 Windows 商店应用徽标、MSI 产品图标和能确认归属的本机快捷方式及主程序图标。取不到时显示通用软件图标。
- 工具箱突出备份还原和清理历史，其余工具按用途排列。应用偏好、更新和安全说明可从「设置与帮助」进入。

- 启用备份的清理会在删除前核对原文件身份，并持有已校验的备份副本。备份后新建、替换或改写的文件会保留。副本缺失、损坏或源含有 NTFS 命名数据流时保留受影响的原件。npm 全局包和命令 shim 也在副本核验后才删除。
- 文件恢复仅写入空目标。确认后出现的同名文件、目录或数据流会保留，冲突项可在移走现有内容后重试。
- 目录还原中断后，可从同一份备份继续补齐 Remova 已创建目录中的缺失项。现有文件、被替换的目录和原始备份会保留。
- 进程退出时回收未提交的还原文件和目录。重试会整理已失效的目录记录，已删除的备份会话会清理对应的续还原记录。还原结果分别列出内容冲突与无法读取的目标。
- 恢复预览会标出需要手工复制的旧备份文件。自动恢复仅写入内容通过校验的文件，并支持单独还原已验证的 PATH 和注册表快照。
- NSIS、MSI 与便携版随包提供项目许可，以及锁定第三方组件的授权、版权与通知文本。
- 便携包校验要求 ZIP 根目录只有一份主程序，且其 SHA-256 与通过启动检查的程序一致。
- 更新 Tauri 运行时和前端 API，移除旧的 Unicode 标识符依赖，并同步发行包中的第三方许可。
- 恢复预览校验外置载荷清单。安全库区分未完成、权限不足、旧格式与校验失败，切换页面后仍保留恢复进度和逐项结果。
- 已登记有效安装目录的应用组件即使缺少显示名称，其目录仍受孤儿清理保护。

- 「目录迁移」校验目录权限与内容。确认收尾时先将旧副本移入待清理目录，清理未完成时可在保留实时目标的情况下重试。回滚改名失败时会重建联接点，使迁移数据继续可达。复制拒绝目标子树中的联接点、符号链接与硬链接。
- 文件恢复按封印清单校验并还原记录中的默认数据流。签封后附加的文件和数据流不会写回，清单内被改写的条目会跳过并报告。创建备份与恢复共用注册表导出单份和会话总量上限，超限时保留原件。
- 带备份的 PATH 清理按备份时的用户或系统作用域核对当前值，保留后来新增的作用域及已变更的值。
- 恢复 PATH 时保留备份中的原始顺序和环境变量表达。清理后已被修改的作用域保持原样。
- 带备份的注册表清理会保留备份后被改写或替换的键值，以及新增子键的目录树。
- 清理计划任务前核对其注册路径。任务删除失败时保留原项；带备份清理会保留不能自动恢复的计划任务和注册表导出。
- 目录迁移切换、收尾与回滚核对真实目录对象，避免把大小写敏感目录中的同名对象当成同一目标。
- 源路径末尾有分隔符时，目录迁移仍将备份放在源目录同级的 `<源>.bak`，供后续收尾或回滚使用。
- 列出或清理到期备份时保留已有权限。新备份在私有暂存区内准备权限，安全库预览在切换工具或离开页面时取消。
- 迁移确认关闭后可继续用键盘操作。确认弹窗向读屏提供正文，批量清理将历史写入告警与实际清理结果分开显示。
- 安装器内置 Microsoft WebView2 在线引导程序，NSIS 包使用更新的构建工具。发布签批逐渠道解包验证实际应用摘要。
- NSIS 安装器遇到 WebView2 引导程序提取失败、无法启动或退出失败时会停止安装。
- NSIS 按当前用户安装、升级和卸载，并在维护前核对现有安装目录。以管理员权限启动安装程序或卸载程序时会提示改用普通权限。
- 目录迁移识别目标路径末尾带分隔符的复制记录，遇到来源不明的旧备份会提示核验。排队中的备份恢复可以取消，过大的清理历史会保留原文件并提示读取失败。
- 目录迁移可在存在多份旧记录时找到与当前目录身份相符的记录，继续复制、切换或收尾。
- 批量清理按实际原因显示取消、受保护和无残留三种跳过状态。
- 启动项和服务列表显示 Windows 提供的可读名称与说明，支持按服务短名和程序路径搜索。有内嵌图标时显示程序图标，其余条目用来源图标区分。
- 计划任务用左侧列表显示简短名称、用途和状态，右侧详情显示完整注册路径、执行程序及运行时间。支持用方向键切换任务，并显示可用的程序图标。
- 切换备份预览或关闭安全库时停止过时的预览任务。
- 离开安全库时取消尚未确认的恢复。删除备份后立即更新列表，刷新失败时提供重试。
- 批量清理因取消或重启停止时列出未执行的应用。审计摘要和 Markdown 导出保留清理历史写入告警。
- 重新打开目录迁移面板后可继续取消该次复制。安全库取消还原或删除备份后，键盘焦点会回到可继续操作的位置。
- 清理历史跳过单独损坏的记录，保留其余有效记录。审计导出区分卸载失败、跳过和未运行，明细中的特殊字符保持在所属表格单元。
- 可再生缓存清理在删除前校验每个固定布局根：根或祖先被重定向为联接点、或不在本地盘时整次拒绝，避免把「缓存」名下的无关数据当缓存删除。
- 「全局 CLI 包」的残留诊断只在 `node_modules` 下判断包是否缺少清单；CLI 清单与残留扫描在读取前拒绝 UNC、映射盘与重解析祖先，读取失败不再被当作「没有内容」。
- 工具链面板只从 SystemRoot / Program Files / ProgramData 等可信安装根执行 SDK 版本命令，工作目录与临时目录中的同名程序只报告已解析、不执行；同时把后端已返回的 SDK 探针结果显示出来。
- MSI 三视图诊断统一 ProductCode 规范化，产品子键与值名分别读取；任一视图不可用标为无法判定，界面按来源分别显示 Uninstall / Installer / MSI 数据库状态。
- 外部工具探测与持锁的注册表导出/导入都有期限、输出上限与取消响应；超时会被终止并如实报告，不再无限等待。
- 清理结果与扫描状态更如实：批量「跳过」区分取消、保护拒绝与确实无残留；复核结论区分轮次不足与失败轮；孤儿计数不完整时显示为下限；工具面板与痕迹面板会说明扫描未完成或失败。
- 备份、忽略名单、历史与迁移的关键读取不再把「读不出来」显示成「没有数据」；忽略规则增删后立即生效。
- 无障碍：共享输入框恢复键盘焦点环，长按确认在失焦或指针取消时撤销，工具面板关闭后焦点回到打开位置。
- 发布链新增依赖审计门禁（`cargo audit` 与 `npm audit`），已评估例外集中记录并附理由；便携包随包附带许可证与第三方组件告知清单，并由打包校验强制存在。
- CI 的工作流状态门禁在缺少 `gh`、未认证或 API 失败时失败关闭；更新器资产需要显式 `UPDATER_ENABLED=true` 才会随版发布，仅配置密钥不再自动启用。
- AI 凭据现在绑定规范化的提供商与 HTTPS/本地回环来源；切换提供商或来源时不会静默沿用旧 Key，可显式清除已保存 Key。带认证的 AI 请求禁止自动跟随 3xx 重定向，并通过受控回环端点回归验证非目标端点不会收到请求。
- 配置、封印与备份的原子落盘在目标文件被扫描器或索引器短暂占用时会自动重试，保存不再偶发失败。
- 孤儿清理保留最近一次完整扫描的路径、类型与保护标志。预览和执行使用该快照，已取消或已被替换的扫描无法授权清理。
- 「全局 CLI 包」的 npm 删除改为按 Windows 真实全局布局处理：包在 `node_modules`、命令 shim 直接位于 prefix。删除前校验每个 shim 确实是选定包生成的命令（完整模板 + 包归属），未证明归属即拒绝；授权、备份与删除全程持有同一文件句柄，避免授权后被替换。CLI 清单与残留扫描在每次读取前拒绝 UNC、映射盘与重解析祖先，读取失败不再被当成“没有内容”，而是如实标记为不完整。
- 迁移状态改用统一的 `cutover` wire 值（兼容旧 `cut_over`），并由 Rust 序列化与前端共享 fixture 双向校验；批量清理在扫描返回后、启动破坏性阶段前再次检查取消，取消后不再启动当前应用的卸载。
- MSI 三视图诊断统一 ProductCode 规范化，同一产品不再被拆成多条记录；产品子键与值名分别读取。任一视图不可用时标记为无法判定，界面按来源分别显示 Uninstall / Installer / MSI 数据库状态，不再把未知当成“没有记录”，也不再把数据库读取成功说成三视图完整。
- 备份发布阶段不再吞掉目录枚举错误：首项或中途读取失败、改名失败后回退复制失败都会中止备份；发布前记录完整清单，发布后逐条核对内容摘要，缺失或多余条目都不写封印、不删除原件。封印写入区分明文上限与 DPAPI 成品上限，并在写入后立即用生产读取器回读校验，失败则撤回刚写入的封印。
- 单元测试中的服务、计划任务与注册表写入改为测试专用传输：默认不会真正调用系统工具，未安装测试替身时直接报错；相关拒绝用例显式断言命令调用数为 0，测试失败也不会触碰宿主机。可再生缓存的待重启负例改用隔离临时目录。
- CI 的工作流状态门禁在缺少 `gh`、未认证或 API 失败时改为失败关闭，不再把“无法验证”当成通过；本地非 CI 运行仍明确提示跳过。
- 目录迁移按实际目录身份记录复制进度。切换只接续已验证的复制，补拷新增文件时保留目标已有数据。收尾核对备份和目标的普通内容、备用数据流及条目类型。回滚遇到内容分歧会保留联接点与两份数据。大文件复制可在传输过程中取消。
- 新备份用封印认证独立文件清单，大量小文件不会挤占封印本体空间。还原只写回已通过校验的暂存字节，并显示摘要拒绝、缺失条目和取消阶段。旧封印的适用范围及降级步骤见恢复手册。
- 部分安装库存会限制孤儿清理授权，软件概况会提示结果不完整。手动和失败复扫纳入同一次报告，历史删除支持 LF 和 CRLF。危险长按只确认当前请求，关闭历史、还原和监控面板时恢复键盘焦点。
- 发布包先进入草稿。发布前核对最终附件和 SBOM，并用便携包中的同一主程序在本机以普通和管理员权限验证 WebView2 就绪。
- 发布链加固：CI 与发布流水线下载 WebView2 安装包后先校验 Microsoft 签名再执行；构建前断言 Cargo.lock 完整；随版 SBOM 的 Rust 组件改为只列出二进制实际链接的依赖图；新增 `SECURITY.md`（安全策略与漏洞私下报告渠道）；发布文档补充发版事故处置程序。
- 审计导出 JSON 携带报告载荷的 SHA-256（复核者可重哈希验证内容未被改动）；复核轮次保留上限调至 3 轮；扩展残留审计加入用户 profile 顶层点目录（共享厂商产品子目录标 shared 不进默认勾选）并报告共享 Package Cache 占用（capped walk = 下限）。
- 官方卸载器的退出码按 MSI 退出码表归类（1605=记录与实际不符、1603=源缺失/致命错误、1618=有安装正在运行等），失败提示说明原因而不是只报数字；「损坏的安装记录」流程不受影响。
- 清理报告新增「导出审计证据」：JSON / Markdown / 仅摘要三种格式，导出前确认框预览计数与复核结论；用户路径默认脱敏为占位符，可选包含原文。卸载后的复核扫描按应用记录轮次，连续两轮一致即标记「复核收敛」，失败的一轮永远不算收敛。
- 扩展残留审计扫描用户库目录（文档/下载/桌面，含重定位）：这些目录下的候选项按「需确认」类处理，绝不默认勾选。
- 「残留审计」扩展（只读为主）：安装向量清册把同名产品的多个安装来源逐条分开（机器级/用户级/Store/CLI）；MSI 一致性诊断对照「卸载记录 × Installer 产品键 × Windows Installer 数据库」三视图并按产品标注差异；CLI 面板新增残留证据（prefix、bin shim、空 scope 目录、PATH 条目、.npmrc 相关键——凭据值在来源处脱敏，绝不显示或导出）；系统痕迹面板新增指向已删 exe 的文件关联/打开方式幽灵记录（按完整路径精确判定）；工具链审计枚举全部 VS 家族实例并按文件系统证据标注工作负载，可查找项目消费者；无主残留扫描提供可选的「全部本地盘根目录」扩展范围，并在连续两轮结果一致时显示「复核收敛」。清理报告可导出为审计 JSON（评审轮次与收敛结论一并记录，导出前所有用户目录路径替换为占位符）。
- 「磁盘占用雷达」的统计不再被小目录摊薄：每个根目录内部按需分配扫描预算——先给每个子目录一份，测完的小目录把余量让给还没测完的大目录，直到该根本次分到的预算用完（根与根之间仍是均分：单次 30 万项按根数平分，没动用的预算留给后面的根）。此前根内的预算按兄弟目录数量平均，最大的用户目录只拿到约 1/5、实测只算出 2.9 GB（应用内 1024 进制显示口径）；本机复测同一目录提升到 7.45 GB（应用内显示口径，约 8.0 GB 十进制），真实约 45 GB（十进制），仍标 `≥` 下限，单次 30 万项预算全部用尽。五个根自身以带「根合计」标记的行置顶显示（按体积从大到小排列，不参与子行排序截断）；向下遍历九层（可计入浏览器缓存目录内的文件）；下钻按体积降序，超限或未测完时明确提示「还有 N 项未显示」「此目录未完整测量」；系统盘总览注明仅统计五个已知根；扫描进度按已检查条目实时更新，取消不再清空已显示的列表。
- 安装包与工具缓存扫描不再列出只有名字命中的空目录（如更新器完成更新后留下的空 `*-updater` 外壳）：这些条目没有内容可清理，现在会跳过并在结果里说明「已跳过 N 个空目录」，避免列表被 0 KB 项占满。
- 从「设置与帮助 → 安全说明」重新打开使用指引时，应用会滚动到指引所在的位置。
- 「全局 CLI 包」按本机环境变量、用户 `.npmrc` / `.yarnrc` 与各管理器默认目录解析全局位置，自定义 npm prefix 不再漏扫；目录可读但为空时不再误报为不可读。
- 打开「C 盘空间体检」时不再闪现 tasklist / DISM 控制台窗口。
- 「检查更新」在 GitHub 未认证 API 触发限流时改用 releases/latest 网页跳转读取版本号，不再直接报「接口请求受限」。
- 可再生缓存清理遇到目录内的链接（junction/符号链接）时保留该链接并如实报告，不再随内容一并移除。
- npm 全局包删除仅在包声明了命令（bin 字段）时清理对应命令 shim；未声明命令的包不再按包名猜测删除，避免误删同名文件。
- 目录迁移的收尾与回滚现在与切换一样独占执行，杜绝与其他清理操作交错。

### 改进

- 打开工具后优先显示当前操作和结果，可随时展开工具目录。清理工具分开扫描与清理操作，审计工具支持展开查看技术细节。
- 「设置与帮助」分开清理偏好、窗口关闭方式和更新帮助。开关直接显示当前状态，发布版本可从更新入口旁打开。
- 软件筛选合为一组，启动项、服务和计划任务优先显示名称、状态和常用操作，路径与说明可按需查看。孤儿残留减少重复统计，磁盘工具简化提示。
- 「C 盘空间体检」拆为「概览 / 清理与迁移 / 组件存储」三页签；分流视图与可再生清理合并为一张处置清单，可清理项置顶，行内提供清理、迁移与查看位置；状态标签改用中性文字色，不再被误认为链接。
- 「更多」工具箱搜索栏改为带「在工具箱中搜索」标签、示例关键词、结果计数、空状态与清除/Esc 的完整搜索。
- 主操作按钮统一为右对齐的实心强调色，危险操作统一为红底白字；刷新、全选、关闭等次要操作保持描边。
- 主题新增「跟随系统」：默认跟随 Windows 深浅色设置并实时切换，也可显式选择浅色或深色；此前保存过主题偏好的用户保持原选择不变。
- 首次运行介绍如何预览清理、选择备份和核对高风险项。清理备份默认关闭，可在「设置与帮助 → 安全说明」重新查看。
- 扫描进度显示已用时间；取消或失败后耗时仍如实展示，不做完成时间预估。
- 「更多」页工具箱按「常用 / 安装健康 / 空间与缓存 / 系统痕迹 / 系统与帮助」重新分组，并提供带示例词的搜索栏。
- 新增「C 盘空间体检」：系统盘容量、目录链接（junction）清册（含目标不可达的死链标记与不可读根说明）、处置清单与 WinSxS 组件存储 DISM 只读分析；处置清单可勾选可再生缓存清理，并把迁移候选交给「目录迁移」工具。
- 清理报告在未创建备份时以醒目警示替代灰色脚注，说明「误删无法通过还原备份恢复」。
- 视觉精修：浮层（确认框、菜单、对话框）统一使用新的轻量阴影与浮起表面 token，出现时有 200ms 淡入；动效时长收敛为标准两档并统一缓动；颜色对比度加入自动化门禁（双主题全部文字级状态色 ≥4.5:1）。
- 批量分析的路径前缀探测加入批级缓存（30 秒），同一目录前缀不再重复探测；目录迁移的准入检查合并为单次遍历。

### 移除

- 移除「最近使用」区块及其本地记录逻辑，工具箱只保留固定分组。

## [1.4.0] - 2026-10-24

本次发布汇总自 v1.3.1 以来的安全、正确性与可用性改进，并新增深度卸载、安装包与缓存扫描能力。

> 发布说明：1.3.1 未配置应用内更新公钥，升级到 1.4.0 请从 Release 页面手动下载；若安装包未提供 Authenticode 签名，请使用同页 `SHA256SUMS.txt` 校验。

### 新增

**深度卸载**

- **损坏的安装记录**：安装目录已丢失但 Uninstall 记录仍在的 MSI 应用会在「更多」页单独列出，可直接重新运行官方卸载器并自动重扫；只读扫描，不自动删除任何记录。
- **服务绑定保护**：候选目录若承载已注册 Windows 服务的 ImagePath，会标记为保留项、默认不勾选，删除时直接拒绝，避免删掉仍在使用中的服务数据目录。
- **活跃孤儿保护**：孤儿目录近 3 天仍有写入时提升为高风险并注明「近期仍在写入」，不再作为普通残留展示。
- **空壳目录裁剪**：删除应用目录后清理名称匹配产品/厂商且确为空的祖先目录（如 `Program Files\Vendor`），不越过已知根、不处理 reparse 点。
- **损坏记录清理**：重新运行卸载器仍无效时，可二次确认后删除损坏记录；相关 Uninstall 键与 `Installer\Products` 孤儿键会先导出到安全备份，再按精确形状删除。
- **孤儿防火墙规则**：新增只读扫描与「孤儿网络规则」面板，列出程序文件已不存在的规则；删除需确认、服务端重新校验并先备份注册表值。
- **主目录点目录与 MuiCache**：补扫 `%USERPROFILE%\.<产品>` 及共享点根下的匹配子目录（共享根本身永不作为目标），并列出可执行文件已不存在的本应用 MuiCache 显示名缓存；MuiCache 只允许删除 `FriendlyAppName` 值。
- **锁占用诊断**：失败项可通过 Restart Manager 只读查询占用进程名、PID 与映像路径；确认后可结束映像位于该应用安装目录内的进程并重试，服务端会重新校验实时映像，拒绝自身、目录外与非 exe 进程。
- **只读属性处理**：删除树遇到 READONLY/HIDDEN/SYSTEM 属性时先清除属性再重试一次，不跟随 reparse 点。
- **清理报告总账与复核**：清理报告新增「实删 / 保留 / 待重启」体积总账，并提供「重新扫描该应用」（不预选任何新发现）与「深度核查注册表」（有界只读、仅报告不删除）；同名多安装记录会显示「多个安装」标记，删除语义保持逐项独立。

**安装包与缓存扫描**

- 识别 `%LOCALAPPDATA%` 下以 `<产品名>-updater` 结尾的一级更新器目录，并修正 pnpm、Gradle 等此前从未生效或写错的缓存路径。
- 下载目录的安装包识别不再依赖文件名：除安装包扩展名与中英文安装名称外，还会校验 `.exe` 的 PE 头；无法确认用途的条目标为「可能是安装包」，默认不勾选。
- 下载目录位置改用系统「下载」Known Folder；归档类文件在名称含安装特征时也会列出并默认不勾选；小于 8 MB 的专用安装包不再被体积门槛跳过。
- 尊重 `CARGO_HOME`、`GOPATH`、`PIP_CACHE_DIR`、`NUGET_PACKAGES`、`GRADLE_USER_HOME`、`UV_CACHE_DIR`、`PNPM_HOME`、npm 缓存配置与 `XDG_CACHE_HOME` 等重定位变量。
- 编辑器缓存按目录结构识别（同时存在 `Cache` 与 `CachedData` 即视为该系列），覆盖 VS Code、Insiders、VSCodium、Cursor、Windsurf 等分支。
- 浏览器缓存覆盖全部配置文件与 `Cache` / `Code Cache` / `GPUCache`，产品覆盖 Chrome、Edge、Brave、Vivaldi、Chromium 与 Opera / Opera GX。
- 多个工具共用的缓存根改为逐项列出（如 `~/.cache`、`%LOCALAPPDATA%\JetBrains`），共享根本身不会作为清理目标；JetBrains 仅列出 `caches`、`compile-server`、`log`、`tmp`。
- 补充 uv、Bun、Go module、Maven、NuGet packages 与 VS Code 缓存目录。
- 扫描先完整枚举再统一排序截断，结果不再依赖文件系统顺序；超出上限的条目会如实显示「另有 N 项未显示」。

### 改进

**性能**

- 服务快照在一次批量分析内复用（30 秒），取消的扫描不缓存不完整列表，破坏性操作后立即失效。
- CLSID 默认值与注册表子键增加扫描级缓存，批量分析不再为每个应用重复全量枚举；缓存触顶时淘汰最旧项，并记录「无值/非字符串」结果。
- 还原按父目录复用钉住句柄；磁盘雷达预算在各扫描根间公平分配；体积估算按行分配子配额并支持并行 worker。
- TEMP 与快捷方式条目预计算匹配字段；MuiCache、Known Folder 子项与服务 image key 按批次缓存。
- 孤儿匹配预计算安装位置与名称词元；安装包嵌套判断与忽略列表读取去掉重复扫描。
- 前端列表统计改为记忆化，体积估算进度合并发布，软件排序复用推荐分，虚拟滚动减少长列表渲染开销。
- 目录枚举减少重复 stat；后台遍历显式限流，前台请求不会被批量扫描堵住。

**可用性**

- 扫描显示阶段与已发现数量，支持只读扫描取消；取消后明确标注结果不完整，迟到结果不能覆盖新任务。
- 清理结果分开展示已删除、失败、跳过和等待重启；失败项提供路径、原因、定位与重试。
- 清理确认实时展示是否创建备份及后果；无有效备份不承诺可恢复，备份失败继续中止清理。
- 安全仓还原预览标注目标状态（可还原 / 已存在 / 备份缺失 / 受保护不可用），确认前自动重新校验。
- 列表支持全选/取消当前筛选结果、保留隐藏已选项、类型与风险叠加筛选，以及「只看已选」。
- 键盘可访问性完善：主列表行 Enter/Space 只处理行自身，菜单支持方向键与 Home/End，长按确认提供键盘路径，补齐可访问名称与 `aria-sort`。
- 中英文文案与证据标签统一本地化；扫描降级原因使用稳定代码，界面不再出现英文内部错误串。
- 删除损坏安装记录在需要管理员权限时说明原因（MSI 安装数据位于机器级注册表）并提供一键以管理员身份重启，不再透传英文错误。
- 孤儿网络规则面板支持一键全选/取消全选后批量删除；删除防火墙规则需要管理员权限时同样提供一键以管理员身份重启。
- 发布产物附带 CycloneDX SBOM（Cargo.lock 与生产 npm 依赖，确定性生成并随 Release 发布）；npm 依赖审计全绿（含开发链）。
- 长路径可复制，列表滚动与窄窗口布局优化；空态区分「没有可清理项」与「以下位置无法读取」。
- 清理报告默认收起明细，保留卸载结果与复扫计数；详情抽屉、判定依据面板与工具面板可自动滚入视野。

### 修复

- 修复批量分析在拒绝/失败时泄漏扫描任务槽的问题，避免累计拒绝后所有扫描返回 `scan:busy`；批量扫描不再绕过 8 任务上限与取消机制。
- 清理与预览开始前重置取消标志，不再继承上一次 dry-run 或批次的取消状态。
- 专项清理（孤儿/监控/安装包/工具缓存）只接受服务端授权清单中的条目，客户端改写 `kind` 或 `service_bound` 会被拒绝。
- 提权状态下拒绝 HKCU 应用的分析与卸载；跨 hive 同名条目不再合并，机器级身份不从用户可写 hive 采纳。
- 服务绑定保护覆盖孤儿、安装包与专项缓存扫描；ImagePath 先展开环境变量并正确解析含空格路径。
- 去重改为按「类型 + 路径身份」，安装根与同名 PATH 项同时保留；清理、报告与备份不再重复处理同一路径。
- TEMP 同时扫描 `LocalAppData\Temp` 与重定向 `TEMP`；某一根不可读时保留可读根结果并标记「TEMP 不完整」，30 秒后重试。
- 修复工具缓存根在 UNC、设备路径、相对路径与父目录穿越上的探测风险；重复根只报告一次。
- 修复服务快照、子键缓存、MuiCache 与文件列表在清理/官方卸载后的失效范围，未触及注册表时不再全量清空。
- 修复 MuiCache 后缀大小写、防火墙 `App=` 引号、孤儿规则系统资源项与 MuiCache 枚举上限。
- 修复锁终止授权：结束进程前由后端确认该路径属于最近一次清理的授权根；孤儿清理的「结束进程并重试」现在会真正发起请求。
- 修复 MSI 重启语义：3010 按成功处理并继续清理，1641 视为卸载成功但跳过残留删除，并在重启前阻断后续破坏性入口。
- 修复损坏 MSI 记录误报：只接受真正的 `msiexec /x` 命令，缺失目录必须位于本地固定盘；`InstallLocation` 先展开变量并去除引号。
- 修复同名安装错配、残留清理中止后错误启用官方卸载器、报告重扫状态误标「卸载已完成」等问题。
- 修复清理总账重复计体积，新增「待重启」体积，实删/保留/待重启口径一致。
- 修复扫描根不可读时静默返回空结果、扫描结果被上限静默截断，以及体积估算阶段进度停滞。
- 修复安装监视器漏扫 `%APPDATA%` / `%ProgramData%`、把 Remova 自己的快照与封印密钥当成残留的问题。
- 修复统一路径规范化中的尾随点/空格、UNC/设备路径与相对路径处理；授权清单、PATH、孤儿与安全红线共用同一实现。
- 修复官方卸载拒绝相对路径镜像、卸载命令解析失败仍继续删除、清理结果在 `failed = 0` 但实际未删除时误报成功。
- 修复备份文件名按 UTF-16 单元预算截断，超长与 emoji 文件名不再让整次清理中止；超过 260 字符的路径使用扩展长度路径。
- 修复防交换守卫在名称碰撞与盘根目录上的写入，标记只落在本次操作的目标目录。
- 修复历史文件写入与重写：拒绝硬链接与父链 reparse，删除、压缩、清空统一钉住父目录并重设私有 ACL。
- 修复注册表读取失败被当成「值不存在」，导致导出的 `.reg` 静默漏值；大于 1 MB 的值明确报错而不是无备份。
- 修复卸载器已删除的注册表项被记为失败，现与文件/目录「路径不存在」口径一致，记为「已跳过」。
- 修复安装日期格式解析、清理历史仪表、列表滚动死区、复选框重复计数等界面问题。
- 修复早期批次的安装包与缓存扫描：更新器目录、pnpm/Gradle 路径、上限顺序依赖与缓存类别显示。
- 修复清理流程备份后被拒条目在删除阶段放行的问题：备份与删除只判定一次门禁，删除级校验仍逐项执行。
- 修复还原流程在父目录钉扎不可用时中止断言的问题：改为跳过该目标并记录原因，与其余还原失败路径同为 fail-closed。

### 安全

- 安装监视器整组排除 `%ProgramData%\RemovaSealKeys`、`%ProgramData%\Remova` 与 `%LOCALAPPDATA%\Remova`，避免删除封印密钥导致备份永久无法还原。
- `%APPDATA%` / `%ProgramData%` 下的新增项降为「疑似 / 中风险」，永不预勾选。
- 共享运行时令牌按路径段锚定匹配，避免 `Community`、`Opportunity` 等普通名称被误判为共享组件；Unity、Python、Visual C++、DirectX、PhysX、JRE/JDK、WebView2 仍按共享处理。
- 提权进程在 MuiCache、空闲雷达、图标/AI 配置根与 Known Folder 根上先校验本地固定盘，UNC/重定向路径直接跳过或失败关闭。
- AI 应用名与发布者在发送前脱敏；自定义端点仅允许 HTTPS（HTTP 仅限本机回环），拒绝 userinfo 与伪回环；AI 文本按界面语言生成与缓存。
- 备份目录与会话设置私有 DACL（SYSTEM/Administrators + 所有者），历史文件写入后同样加固；只有新建会话严格加固，历史/跨账户会话尽力而为。
- 注册表保护先规范化显式 `WOW6432Node`，不能绕过 Windows/Cryptography 保护前缀；删除门禁拒绝空服务名与裸厂商根。
- 还原写回先钉住目标父目录、按句柄解析真实路径并重跑门禁；叶子为 reparse 点则拒绝写穿；PATH 还原与删除共用门禁。
- `.reg` 还原识别值删除并拒绝；PATH 按原始字节与类型回写，`REG_EXPAND_SZ` 不被展开固化。
- 整键导出、`value.reg` 与还原暂存统一写 UTF-16LE + BOM，`reg import` 不再把中文/日文等非 ASCII 键值按 ANSI 解释成乱码。
- 导出的清理历史 CSV 对公式起始字符做中和，防电子表格公式注入；图标缓存校验 PNG 魔数并原子替换。
- 还原点创建失败返回真实 Win32 错误码，用户可在「更多」中关闭清理前自动创建还原点。

## [1.3.1] - 2026-10-10

本版本提供 Windows x64 安装包与便携版，采用手动下载更新；发布产物未签名。实际升级、提权、备份还原、签名更新及 Windows 高 DPI 环境验收仍待完成。

### 改进

- 孤儿残留页及分组选择按钮统一为「全选」，合并可清理与需确认项入口，保留项不自动勾选；拉开组标题与条目间距，判定依据使用轻量按钮，减少右侧操作堆叠。
- 残留列表支持全选/取消当前筛选结果，保留隐藏已选项；点击行内路径或空白可切换勾选，判定依据与复选框保持独立，扫描中禁用选择。
- 关联清理主按钮按执行策略显示「卸载并清理」或「清理选中项」，同步说明官方卸载与勾选关联项的操作范围。
- 正常关联清理默认先运行官方卸载器；跳过卸载的直接清理移入高级选项，并提示可能留下安装状态。新扫描恢复默认策略，卸载后的残留与安装追踪、孤立残留不重复运行官方卸载。
- 将「仅预览」移入「范围与备份说明」并改名为「检查清理计划」，说明检查范围与实际清理的区别，让主要操作更简洁。
- 软件关联分析、孤立残留与体检、安装包和专项缓存、磁盘与闲置雷达、启动项/服务/计划任务列表及安装追踪显示扫描阶段和已发现数量，支持只读扫描取消；未知总量使用不定进度。
- 取消扫描明确标注结果不完整；在途读取返回后停止后续工作，重新扫描清空旧目标，迟到结果与路径授权不能覆盖新任务。已有批量清理停止仍保持「当前应用完成后停止」。
- 清理结果分开展示已删除、失败、跳过和等待重启；部分失败、延迟删除及中止不再呈现为全部清理成功。
- 清理详情展示常见失败原因、完整路径和原始诊断；失败项支持分页与安全的文件定位，路径无法打开时显示原因。
- 清理确认实时展示是否创建备份及相应后果，默认仍不勾选；无有效备份不承诺可恢复，备份失败继续中止清理。
- 有效备份结果可进入本次对应会话的还原预览；会话缺失时明确提示，不回退到其他备份。已有还原预览优先展示冲突、缺失和受保护目标，保留执行前重校验。
- 残留列表区分当前可见、全部已选和隐藏已选项目，新增可叠加类型和风险筛选的「只看已选」；取消最后一项后保留返回全部结果的入口。
- 详情返回及刷新保留本次运行的搜索与排序，同时清除过期扫描和清理选择，不跨启动恢复删除授权。
- 安装追踪快照期间禁用重复操作；开始取消不标记为追踪中，结束取消保留会话和结束重试入口。结束快照失败时保留会话供重试，基线缺失才回到开始；失败或取消不生成清理清单。

### 修复

- 修复多词软件完整名称与关联路径分隔符不一致、自身无花括号卸载注册项匹配失败造成的跳过；通用名称和其他软件路径继续拦截，用户数据、共享组件及路径/注册表安全检查不变。
- 清理报告默认收起详细内容，摘要保留处理数量；展开明细限制高度，残留列表随外层滚动重新计算可见空间，减少空白与过小的滚动区域。
- 保留卸载清理报告并滚入可视区，明确官方卸载结果与复扫后的剩余关联项；复扫不再清空报告或自动勾选目标，清理前的旧列表与选择失效，后续残留清理不重复运行卸载器。
- 修复软件页操作指引的重复步骤编号，精简中英文说明，明确官方卸载、残留核对及可选备份的流程。
- 历史记录区分加载、读取失败和真实空记录，失败可重试；关闭面板后的迟到读取不再重开或覆盖当前状态。
- 修复孤立残留页面首次自动扫描未启动及旧任务结束回调干扰新任务状态的问题；管理列表换页、刷新后的迟到结果与错误不再覆盖当前页面。
- 修复深色导航背景与扫描状态语言切换，改善窄窗口下的长名称、长路径和弹窗滚动。
- 打开工具面板自动滚入可视区并转移键盘焦点；雷达扫描与停止状态统一由进度栏展示，减少重复提示。
- 修复软件、启动项、服务、计划任务及孤立残留列表区域的滚轮死区：长列表按工具栏下方实际剩余空间铺满，列表到达边界后允许继续滚动外层页面。
- 对齐残留列表的判定依据图标，补齐普通关联扫描证据的中英文文案，保留路径、注册项名称和风险信息；切换语言后再次查看依据使用当前语言。

## [1.3.0] - 2026-10-05

安全与正确性修复、安全仓还原预览与深度卸载流程打磨、界面精简与主题统一。

### 新增

- 安全仓还原预览：应用还原前逐项标注目标状态（可还原 / 已存在 / 备份缺失 / 受保护不可用，超过 200 条如实标注截断），确认消息汇总冲突与不可用数量，确认前自动重新校验
- 清理确认前展示清理范围与已知占用估算，附备份指引与「仅预览」入口

### 安全

- 安全备份升级为 RSEAL2：CNG HMAC-SHA256 + 当前用户 DPAPI，32 字节随机密钥存放在 Known Folder ProgramData 下仅 SYSTEM/Administrators 可访问的目录；拒绝弱 ACL、链接、丢失密钥或初始化状态异常，备份与还原需要管理员权限
- 旧 RSEAL1 / 缺失封印不再自动还原，仅保留查看与手工导出；新备份先在特权私有 staging 捕获可信输入，再发布封印，拒绝追加或重新签署既有快照
- 文件目标映射、PATH 快照和注册表还原字节在所有写入前验证；注册表导入临时文件与全部祖先目录同时钉扎，并通过目录句柄持有子项或自动清理的防护文件，阻止原地转换为 junction 和重定向 staging 写入；单值备份只授权 value.reg，删除该文件不能回退到导入整键；普通文件内容完整性和同一会话的历史状态防回滚不在本次封印范围

- 安装监控记录的注册表值改用与清理管线一致的「键|值」编码：监控到的 Run 自启动项现在可以被真正删除
- 用户资料红线（文档/下载/桌面等库根）与同步冲突目录按 Win32 规则逐段规范化匹配，尾缀点/空格（如 `Documents.`）无法再绕过
- 还原写回先钉住目标父目录、按句柄解析真实路径并重跑门禁：目标路径上方被植入目录联接也无法把还原导向受保护位置；叶子本身是 reparse 点则拒绝写穿
- `.reg` 还原导入把 `"Name"=-` / `@=-` 识别为值删除并拒绝；以 `=-` 结尾的普通引号写入不受影响
- 禁用 RunOnce 启动项不再假报成功——RunOnce 没有禁用机制，改为明确报错并建议直接删除
- AI 配置迁移失败不再静默：磁盘上的明文 Key 会被抹除，恢复后需重新输入；配置写入改为临时文件+改名，中断不再损坏密文
- 导出的清理历史 CSV 对 `= + - @` 开头的单元格做公式中和，防电子表格公式注入
- 图标缓存读取校验 PNG 魔数、写入改为原子替换：损坏文件不会被当作图标输出
- 删除门禁拒绝空服务名的「Services|值」形态
- PATH 还原与删除同一门禁:危险条目拒绝写回;系统 PATH 仅在备份快照含实证时恢复
- PATH 修改按注册表原始字节与类型回写：REG_EXPAND_SZ 的 `%VAR%` 段（如 `%SystemRoot%`）不再被展开固化，值类型不再被降级为 REG_SZ
- 目录复制的子文件改用不跟随链接的复制原语,检查与复制之间换入的联接不再被跟随
- 还原目标门禁拒绝相对路径与 UNC 形态(含盘符相对的 `\srv` 形式)
- 明文 http 仅环回的判定改为解析四段 IP,`127.0.0.1.evil.com` 不再被前缀放行
- 批量白名单建议在写入前整批校验长度、控制字符与规则种类，非法项不会留下部分规则

### 正确性

- 安装位置关联（App Paths / Run 启动值 / PATH 条目 / 服务 ImagePath）要求路径段边界：`C:\Steam` 不再认领 `C:\SteamTools` 的残留
- Common Files 厂商目录关联同样要求安装位置是合法安装根：盘符根或系统浅根（如 `C:\`、`C:\Windows`）不再能借前缀认领该盘全部 Common Files 厂商目录
- 安装监控快照遍历改按 reparse 属性跳过目录联接/云占位目录，并新增 64 层深度上限，不再依赖随 Rust 版本变化的 symlink 判定
- 在线更新入口判定加卸载器 NSIS 特征校验；检查更新时的安装包按架构与版本号锚定匹配，不再命中任意 `*-setup.exe`（在线更新载荷本就经签名校验，此项防误判）
- 在线更新失败提示改为可读的本地化文案并区分原因（占用/版本变化/检查失败），不再把内部错误串直接透出
- 手动下载入口在安装包链接打不开时回退到 Releases 页面，不再重复打开同一条死链
- 体积估算遇到在线更新占用或读取失败时不再把 0 KB 冻结进缓存，下次刷新会重新估算
- 备份目录名全程携带摘要后缀：字面 `C__Tools` 键不再与折叠的 `C:\Tools` 共用目录，旧备份会话恢复不受影响
- 安装监控快照在遍历被预算截断时降级：只展示差异、不再据此武装删除白名单，避免把本就存在的条目当成新增而放行删除
- 策略 Explorer\Run 条目禁用时明确报错：策略键不受禁用开关管辖，旧版会假报成功而条目照常运行
- 删除门禁与恢复门禁共享任意盘符系统根保护：`D:\Windows\...` 形态不再因环境根仅覆盖 C 盘而漏判
- `sc delete` 以 Services 段后的名称为准，`Services\Xxx\Parameters` 子键不会被误当服务名执行
- 注册表写原语对 Services 键只允许 `Start` 值名，防植入型 `ServiceDll` 被改写
- 更新进度遮罩对齐全站对话框交互（焦点圈定/恢复），屏幕阅读器按 10% 阶梯播报下载进度
- TEMP 残留只匹配条目名，不再因用户名/上级目录含产品词而误报整个目录
- 注册表默认值只接受字符串类型，DWORD 不再被解码成乱码参与匹配
- 扫描结果携带稳定的应用标识（来源+注册表键+名称），同名不同源的软件扫描结果不再互相串台
- 盘面统计跳过目录联接，不再跨卷重复计数；深度截断的目录大小如实标记为下限
- 打开外部链接支持方括号 IPv6 写法（`[::1]` 回环放行恢复生效）
- 共享 GUID 提取扫描全部花括号组并校验 36 位十六进制形状
- 修复任务管理器「启动应用」中文件夹条目的禁用:此前按文件主名写入 Explorer 不读取的值名,禁用假成功;启用状态读取同样按完整文件名对齐
- 修复服务/驱动 ImagePath 关联通道:此前把值当子键读取,安装位置关联从未命中(纯漏报)
- 修复 AI 逐项解释在 AppData 多段路径下被静默丢弃的问题(路径脱敏非幂等导致回配失败)
- 修复软件名含 Unicode 特殊检字(如 U+212A)时切片越界导致扫描崩溃的问题
- 孤儿扫描跳过 Temp/CrashDumps/SquirrelTemp 等通用缓存目录;损坏的安装位置(仅盘符根)不再导致整盘路径被误判为"已安装"
- 修复中文名称边界匹配和空出版商词元导致的扫描崩溃；跨盘证据权重与得分保持一致
- AI 解释按请求上限分批处理全部候选，尾批结果也能正确回配与复用缓存
- 图标缓存临时文件在失败时清理，并参与过期清理；闲置雷达的截断尺寸显示为下限

- 提权重启握手重做：关键任务进行中先完成退出确认再触发 UAC；提权副本等待旧实例完全退出后接管，交接不再受确认耗时影响
- 更新检查区分失败原因：网络不可达 / GitHub 限流 / 仓库暂无发布版本各有明确文案，不再一律报「检查更新失败」
- 还原预览对无法读取的目标降级标注而非整体失败；文件名中包含 `..`（如 `a..b.txt`）不再导致整个备份无法还原
- 残留列表滚轮在列表与页面间自然衔接；超长注册表路径按列宽截断显示，不再压到相邻列
- 判定依据面板打开时自动滚入视野，再次点击同一行可收起
- 详情抽屉「查看详情」始终有响应；深度卸载前的关联分析不再被称作「残留」
- 应用图标背景透明化，深色主题下不再带白色底色

### 体验

- 每个图标关闭/取消按钮都有可读名称；应用详情「⋯」菜单支持方向键/Home/End 漫游，打开即落在首项
- 强制清理期间页面按钮随忙碌态禁用
- 还原/白名单面板加载中有提示，不再闪现空态；盘面/闲置面板有专属文案；「搜索无结果」与「暂无记录」分开表述
- 批量卸载按钮与备份横幅改用暗色墨水，暗色主题下对比度达标
- 残留列表不再因滚动边距双重扣减裁掉末行；工具箱扫描结果改用虚拟滚动
- 新增文字级 warn/ok 色令牌:浅色主题下小号警示/状态文字对比度达标;孤儿清理危险按钮改用深墨
- 行内「⋯」菜单与应用详情菜单同源:方向键/Home/End 漫游、打开即聚焦、Esc 返回触发钮
- 切换清理报告不再残留上一次的"清理后复核"清单与 AI 解读;卸载后自动重扫不再重跑官方卸载器
- 历史搜索、列表搜索、AI 开关等控件补齐可访问名称
- 多项对比度与可访问性打磨:占位符文字、小号状态徽章、Toast 播报方式、截断名称提示、开关类按钮的按压状态
- 扫描误报边界进一步收紧:Run/驱动/孤儿名称匹配要求词边界,CLSID 枚举去重,快捷方式探测支持混合大小写与 UTF-16 目标
- 界面文案清理 2 个失效键
- 手动停止尺寸估算后，列表刷新不会重新启动已放弃的队列；共享强调徽章使用文字对比度令牌

- 扫描清理区精简为「操作栏 + 筛选行」两层：选中数、预计释放与需留意数量集中在操作栏，范围与备份说明收进折叠，确认与保留桶改为就地筛选芯片
- 残留类型标签（目录 / 注册表 / 文件）跟随界面语言
- 残留扫描标题改为「可能的残留：共 N 项 · 已确认 N 项」；进入扫描后页脚不再显示软件列表的选中统计
- 「打开 Releases」入口移到「系统与帮助」分区标题右侧
- 点击管理员徽标提权前增加确认说明；未启用智能解释时入口收为操作栏按钮
- 明暗两套主题下导航、工具卡、列表、面板间距与状态样式统一打磨

### 工程

- 版本三源对齐 **1.3.0**
- 贡献文档的 PR 检查单统一指向覆盖率门禁（`npm run coverage`）
- App 纳入覆盖率门禁，死 i18n 键通过只读检查接入 CI；注册表导出测试必须实际生成内容才通过
- 文件换链回归作为明确要求 symlink 权限的专项，在 CI 和发布流程中单独执行

- 全局样式改为打包样式表分发，移除运行时 `<style>` 注入（规避 CSP 对内联样式的限制）

## [1.2.1] - 2026-09-24

安全与正确性修复。

### 安全

- 备份还原写回**每条**目标都要求本机封印（path_map seal）；缺封印或目标被篡改则跳过并提示，不再具备「改会话文件 → 写任意路径」的面
- 受保护路径（Program Files / Windows / 库根 / 同步冲突等）还原改为**跳过并警告**，不再中止整次还原，混合会话可部分恢复
- 备份/复制拒绝跟随目录联接（junction）等 reparse 点，与删除路径同一门禁
- 目录删除逐级句柄钉住（不共享 DELETE 权限）+ 句柄级 reparse 校验：删除期间路径无法被换入联接，同用户进程的 TOCTOU 窗口关闭
- 注册表值写入原语（新建 / 写二进制 / 改名 / 服务 Start）内置目标白名单：仅允许 Uninstall 根、Run/StartupApproved、Services、Remova 自有键
- 注册表导出对 DWORD/QWORD 解析失败直接报错，不再静默写 0
- 扫描长注册表值（如超长卸载串）按系统上报长度重试读取，不再静默截断
- 会话目录大小改用有界、reparse 安全的遍历；同一秒内创建的会话自动加后缀防合并
- AI Key 全链路内存清零（zeroize）：配置对象、请求头副本退出作用域即抹除；磁盘上仍为 DPAPI 加密
- AI 错误保留稳定码并透传具体原因（未配 Key / 未配模型 / 连接失败 / 空响应 / 解析失败各有文案）
- `http://` 明文远程地址仅允许环回，远程一律要求 https

### 体验

- 「更多」页安装追踪入口可打开监控面板（不再只在有变更时出现）；空态有说明
- 扫描切换后 AI 解释忙碌态不会卡死；列表刷新会裁剪已消失的选中项
- 安装监控差异如实标注截断数量（「另有 N 条未展示」）；监控项带用户数据/库红线标注
- 孤儿结果分组超过 8 条可展开/收起，不再不可达
- 软件列表表头排序支持键盘（Enter/Space）与 `aria-sort`
- Copilot 自然语言直达按钮显式声明作用范围（「批量卸载这 N 项」「强制清理"某应用"」）
- 清理 78 个未使用的界面文案键，中英文案保持一一对应

### 工程

- 版本三源对齐 **1.2.1**；`ARCHITECTURE` 命令表与 `generate_handler!` 对齐
- 单元测试纳入公开仓跟踪，CI/`npm test` 有真实信号
- IPC 契约测试升级：前端 `invoke()` 与 Rust `generate_handler!` 注册表双向对拍
- 计划任务启用状态反转为「仅已知就绪/运行标记」，未识别语言不再误报启用
- TypeScript 开启 `noUncheckedIndexedAccess`（44 处索引访问显式判空）
- vitest 覆盖率门禁（逻辑层 lib+hooks）接入 CI；新增启动竞态 / 软件控制器 / 编排钩子测试
- CI：package 依赖 test、release 增加 check-commands 与二进制冒烟；发版脚本兼容 `## [vX.Y.Z]` 标题

## [1.2.0] - 2026-09-24

工具箱增强与图标统一。相对 1.1.1 为功能版本。

### 新功能

- **清理历史可删了**：历史面板支持删除单条记录，也可一键清空；只动历史日志，不影响备份
- **闲置软件雷达**：找出长期未动、占用偏大的软件（只作建议，卸载仍在软件列表完成）
- **安装包与更新缓存**：清理下载的安装包与更新缓存；每条可「查看位置」，默认不勾选用户库文件
- **磁盘占用雷达**：只读查看哪些目录占空间，可下钻与打开位置
- **专项缓存清理**：开发 / 游戏 / 浏览器工具链缓存（如 npm、Steam 着色器、浏览器 Cache）；不碰存档与浏览器配置

### 体验

- 工具卡、侧栏、管理页签与列表类型图标统一为清晰描边风格
- 任务栏与托盘图标更清晰；软件列表图标在更新后会自动刷新，不再停在旧图
- 清理列表每行可打开所在文件夹

### 修复与安全

- 安装包扫描更克制：不再把普通压缩包或无关 exe 当安装包
- 闲置判定更准：安装很久但最近仍在写入的软件不会被误判为闲置
- 磁盘下钻限制在系统常用目录；专项/安装包清理只允许删除本轮扫描到的路径
- 卸载命令只执行本次扫描登记过的条目，杜绝伪造卸载命令执行任意程序
- 安装路径关联更稳：用户目录等系统浅层根不当成软件目录；`C:\Steam` 这类便携安装根仍可关联
- 还原备份可写回 `Documents\<应用>` 等库子路径（库根 / 开机启动项 / 同步冲突仍禁止）；会话删除按名称可正常操作
- 删除残留时拒绝目录联接/符号链接，避免被中途换路径
- 界面确认支持键盘长按；删除备份前会二次确认
- 清理历史读写加锁，超长日志自动压缩；同内容多条记录可逐条删除；若干错误提示不再暴露系统内部细节
- 备份还原写回以本机用户绑定的校验记录登记，防止被改写的目标路径；库根与开机启动项仍禁止写入
- 异常编码路径不再进入扫描与删除候选；清理历史读取加上限，异常大日志先压缩再读

## [1.1.1] - 2026-09-21

稳定性、安全纵深与发布可靠性补丁。**无新功能**，主流程与 1.1.0 相同。

### 亮点

- **分析结果更稳**：快速切换软件时，残留列表、勾选和智能说明不会再被上一次扫描覆盖；导出的 HTML 报告始终对应你正在看的软件
- **大列表更顺**：软件列表与残留列表按实际行高对齐，长列表滚到底不再错位或裁剪；估算体积时操作更跟手
- **删除更稳**：用户库根目录 / 同步冲突永不误删；库内应用数据与 `AppData` 更新包可关联清理（默认需确认）
- **安装包发布更可靠**：安装产物缺失时发布会直接失败，不会再出现「有版本页、没有安装包」

### 行为变化（相对 1.1.0）

删除面更保守的同时，**应用数据仍可清干净**：

1. **用户库「根目录」永不删除**  
   `Documents` / `Downloads` / `桌面` 等库**根本身**以及同步冲突目录，任何删除入口都会拒绝并记为跳过。  
   **库下面的软件子目录**（如 `Documents\某软件\`、`Downloads\安装包.msi`）在与软件关联后**可以清理**，但默认不勾选，需你确认（可能含存档/个人文件）。

2. **Common Files 只认厂商目录段**  
   位于 `Common Files` 下的残留，只有当**厂商目录名**与软件安装名 / 发布者匹配时才会关联可清；任意子串命中不再算关联。`Common Files` 等共享根目录仍然禁止清理。  
   `AppData` 下的缓存、更新安装包（含 updater 目录）**不受此影响**，仍按关联正常清理。

3. **智能说明宁缺毋错**  
   路径脱敏后若无法唯一对应到某条残留，该项不再显示智能说明（而不是显示可能错配的说明）。

### 修复

- 深度分析 / 智能说明 / 清理复核的并发竞态：慢返回不会覆盖当前软件的结果，加载态只由最新请求结束
- 软件列表滚动对齐与残留列表裁剪；体积估算期间整页高频重刷
- 「更多」页导出的 HTML 报告可能描述成另一台软件
- 体积估算角标可能一直停在「估算中」
- 含 `""` 或 `\"` 的卸载命令行拆参错误，官方卸载器可能拉起失败
- HTML 报告语言与表头跟随界面语言；若干加载文案与表头歧义

### 安全

- 删除文件或目录一律经过删除级安全门（含用户数据与同步冲突红线），不依赖调用方自觉
- 系统加密失败时不再明文保存 AI API Key，改为保存失败并提示
- 孤儿清理关联同样走删除级安全门；快捷方式扫描覆盖非 C 盘系统数据目录
- 智能说明回填歧义时跳过，不猜测对应项

### 变更

- 清理报告明细中的跳过原因改为可读说明（用户数据 / 共享组件 / 未关联 / 安全门等）
- 发布正文取自本变更日志的对应版本节；缺节或空节会直接导致发布失败，而不是退回自动生成的提交列表
- 安装包缺失时发布工作流失败，而不是发出没有资产的 Release
- 内部模块整理与测试加固，对外功能接口不变
- 公开仓库不再附带完整文档树；说明以 README、本变更日志与应用内提示为准

## [1.1.0] - 2026-09-20

### Highlights
- **Deep-uninstall UX loop**: software row → detail panel → rich confirm → official uninstaller → auto-scan → classify → you confirm → optional backup → cleanup → report
- **System-item semantics**: startup shows enabled/disabled; services split run state vs start type (stop ≠ disable, with `set_service_running` IPC); tasks show last/next run
- **Orphan trust**: expandable judgment evidence, bulk select safe/review only, page-level scan status, single-channel toast
- **AI demoted to capability**: smart filter collapse + model settings wording (not a page hero)
- **Risk tiers** on cleanup / force-clean / orphan confirms; force-clean analyzes first

### Added
- **Deep-uninstall UX loop**: rich uninstall confirm (official → scan → classify → confirm → optional backup); five-stage progress bar (`identify/official/scan/analyze/report`); report close-out line after full cleanup
- Software list density: publisher DN collapsed via `prettyPublisher`; at most one high-signal chip per row
- Right detail panel trust copy: linked-item empty state + deep-uninstall expectation under primary action
- Right detail panel: linked leftover buckets (program files / config / registry / shortcuts / startup) with size or count; deep-uninstall recommendation card; drill-down filters the leftover table by bucket
- **ManageItem status fields** (optional IPC): `kind` / `running` / `start_type` / `source_label` / `last_run` / `next_run` / `path`
- **Service stop/start IPC** (`set_service_running` + `sc start/stop`) — stop ≠ disable start type; confirm dialogs distinguish the two
- Orphan leftovers: expandable judgment evidence (no-owner / exe / multi-file / config / install-root / mtime age); bulk select safe/review; page-level scan progress; single-channel toast
- Risk-tier labels on cleanup / force-clean / orphan confirm dialogs (`maxRiskOf` / `riskTierLabel`); force-clean analyzes first, then confirms
- Toolbox hierarchy: Everyday / Advanced / System & help; selection-required tools jump to the software list; current-app chip
- Smart-filter collapse on software toolbar (AI demoted from page hero to capability) + example chips
- **AI decision layer**: auto cleanup conclusion after scan (rule-first, AI-labeled when configured); conclusion actions (clean suggested / review / why-keep)
- Copilot on the software list (NL plan → filter / analyze / batch with confirm; offline keyword fallback)
- Report fixed narrative + “next step” lines; auto AI report reading when enabled; first-scan optional hint for clearer explanations
- Uninstall mode actions moved into the `⋯` menu (official / deep / force / analyze)
- Leftover `size_kb` on file/dir items from a bounded directory walk; backend `CleanupItem.bucket` classification (frontend prefers server bucket)
- Portable zip artifact on GitHub Release workflow
- Typed frontend API for history / manage / AI intent; AI + shell state hooks (`useAiPanelState`, `useShellState`); shared `fsutil`
- Size-estimate batch generation (stale results discarded after cancel/begin); residual / list-filter state hooks (`useResidualState`, `useListFilterChrome`)
- Update check resolves NSIS setup asset; footer opens installer download
- Explorer context menu / cleanup verify moved into `sysops`
- Shared panel style tokens (`panelShell`, `sectionTitle`, `detailRow`, …)

### Changed
- Cleanup backup is **opt-in**: confirm dialogs offer an unchecked “create safety backup” option; default cleanup/batch/orphan/force-clean paths no longer force `backup_enabled: true`
- AI copy demoted: 「AI 详细说明/助手」→「模型设置 / 智能解释 / 智能筛选」; chips show model ready/not set; 「智能设置」→「详细说明」 with AI explain off the scan toolbar as primary action
- Startup list shows 已启用/已禁用 + source (registry/folder/store/service), not 「运行中」
- Services show run state + start type; tasks show last/next run when available
- Manage list icons neutral gray; blue reserved for action/status/selection
- Analyze/uninstall toasts use `analyze-flow` channel (no stacked scan/done pair)
- README product positioning documents the deep-uninstall loop; toolbar ⓘ guide describes the full path
- Cleanup gate: PATH danger check expands `%VAR%` and is limited to system-shaped trees; Registry/Path leftovers require app association when an installed app is known; optional `cleanup_source` on full cleanup; `..` segments rejected; association ignores client `reason`; Monitor/Orphan cleanup always skips the official uninstaller
- Shared leftovers: Common Files **roots** and `Microsoft Shared` stay hard-blocked; vendor subpaths may be cleaned only when the **vendor directory segment** matches install/name/publisher; the confirm dialog warns when Common Files paths are selected
- Restore point decoupled from backup; backup abort surfaces as failure
- Dry-run counts align with full delete (missing File/Dir and absent PATH segments skipped); PATH probe uses the same registry source as scrub; history records delayed deletes
- Manage: rejects `Microsoft*` service writes; `FOLDER::` only accepts known Startup folders; `MANAGE_LOCK` serializes manage mutations; PATH restore without scope evidence defaults to User only; scheduled-task native delete uses the full TaskCache path
- Cleanup report counts reboot-delayed deletes separately from `deleted`; `sc`/`schtasks` native results recorded
- AppData / WebView name-match folders default to **suspected/medium** (not auto-selected)
- MSI uninstall command only when `msiexec` is present or the string is a bare `{GUID}`
- Scan leftover risk-filter chips show real confirm/keep counts (was hardcoded 0)
- Leftover list virtualized for large scan results; size estimates flush in batches
- Batch cleanup still runs the official uninstaller when no default-selectable leftovers exist
- Version narrative unified at **1.1.0** (skip separate 1.0.1 release)
- **Architecture**: scanner split into `scanner/{mod,fs_scans,reg_scans}`; `policy.rs` façade so dry-run/full share `gate_cleanup_item`; install monitor tighter roots with cache/temp/log diffs demoted; `SoftwarePage` `React.memo` + controller hook; `CategoryId` / `formatSize` single-sourced; App no longer re-exports types
- **Frontend structure**: domain reducers (`src/hooks/reducers/`) for shell / residual / aiPanel / scanUi / listFilter / appCore; MorePage business hooks; scan UI chrome in `useScanUiState`; i18n split `src/i18n/{zh,en,index}.ts`; residual/AI/Shell hooks expose an `actions` API
- **Shell setters** apply real functional updaters (not toggle-on-fn)
- Route-level code-split for Software / Manage / More / Orphan pages; ScanActions `busy` uses a state expression instead of a ref during render
- `Safety IPC`: registry path gates emit `safety:protected::*` codes
- **CI**: npm + rustc dependency caches; `clippy --all-targets`; ESLint flat config + `npm run lint`; `typecheck:tests`; `scripts/check-commands.ps1`; frontend `dist` smoke; release portable zip smoke; version consistency script; Release attaches CHANGELOG body
- **Docs**: internal planning-doc link paths fixed; acceptance notes historical v0.1.0 + current baseline **1.1.0**; docs index aligned to package version; CHANGELOG Unreleased de-duplicated; ARCHITECTURE restore order + env prefixes + dynamic service count documented
- `.gitignore`: track the user-facing docs; keep working notes and release-planning drafts private; release notes no longer dump the whole CHANGELOG body
- Portable zip unified via `pwsh` + `scripts/package-portable.ps1`

### Fixed
- Cleanup protection: server-side checks preserve user data, shared components and protected folders even when a request supplies incorrect flags
- PATH cleanup preserves system entries such as Windows, System32 and PowerShell
- **PATH leftover Safety Vault**: production backup snapshots PATH segments to `path.json` (no tree copy); restore merges missing segments only
- **Manage IPC safety**: PackagedStartup writes restricted to StartupApproved keys; Run locations must map to known Run/RunOnce keys; `set_task_enabled` rejects `\Microsoft\Windows\*` system tasks
- Expanded critical service names for manage disable/list; `is_safe_fs` protected prefixes include SystemRoot / ProgramData / ProgramFiles / SystemDrive
- **Ignore rules enforced in backend**; registry value restore prefers `value.reg`
- Association checks skip unrelated leftovers; name matching requires enough evidence and rejects generic names
- Orphan flow uses the safety gate only (no fake slug gate)
- Cleanup previews apply the same user-data, shared-component, ignore-list and association checks as deletion
- `setMulti` / `setSelectedPaths` functional React updaters resolved inside the reducer (no lost concurrent updaters; residual checkbox & batch multi)
- Uninstall / official-uninstall entry points reject re-entry while busy; empty leftover selection cannot confirm cleanup
- Backup only processes items that pass the cleanup gate; skipped items failing backup do not abort; `path_map.json` write failure counts as a backup fail and aborts cleanup; value.reg export failure aborts backup with `backup:value_reg`
- PATH restore takes `PATH_LOCK`; `reg.exe` writes translate `HKLM64`/`HKLM32` hive aliases; PATH read failure no longer falls back to the process `PATH` (structured `path:io` IPC)
- SVC enable/disable uses manual (3)/disabled (4) + `MANAGE_LOCK`; full delete counts already-missing File/Dir as skipped (not deleted)
- Executor skips `shared` leftovers and ignore-list paths at delete time; cleanup and PATH scrub share a process mutex; appCore reducer single-sourced
- Empty leftover paths filtered before the full cleanup abort check
- **RemovaError**: backup/restore/PATH critical paths emit `backup:*` / `restore:*` / `path:io` codes; AI commands surface model/network failures as `ai:*` instead of silent empty results; frontend `formatError` maps them
- Rescan wired after cleanup; single ErrorBanner on the software page; More-page install-monitor diff panel always visible when `monitorDiff` exists
- Orphan page: default-safe selection + error banner hook; shell/AI hooks return stable identities for memo
- Stable software-list callbacks so `AppRow.memo` is not defeated; MorePage badges use i18n (`badgeNew` / `badgeRunning`)
- Dead frontend components removed (`RelationGraph` / `RelationOverview`); `ManageItem` type lives in `types.ts`; `NlIntent` single type
- Open location: validate path exists, select files in Explorer, fall back if System32 explorer fails, and map missing-path errors to actionable text
- Executor never deletes `user_data` paths (hard skip + report)
- History CSV escapes quotes/commas in all string fields
- `list_backup_sessions` runs on the blocking pool (no longer sync on the command thread); `backup_item` delegates to production `backup_item_with_map`; cleanup backup stage extracted to `try_backup_phase`; shared `fsutil::fnv1a64` with magic numbers centralized in `constants.rs`
- Testing Library + jsdom coverage: confirm store, CleanupConclusion, hooks actions; `batchEngine` covers ok / no-leftover uninstall / failed / cancel / invoke error
- ESLint exhaustive-deps cleaned; lint exits 0
- Public docs index no longer links private working-note paths; USER-GUIDE AI entry is 「详细说明」 with conclusion card + Copilot documented
- ARCHITECTURE command table synced with `generate_handler!` (removed ghost `restore_latest_backup`; added AI/verify/backup session commands); ARCHITECTURE / USER-GUIDE aligned with shipped features

### Security
- Cleanup executor enforces the user-data red line even if a path slips past scan-time marking
- AI key stored via DPAPI and never returned to the frontend; cloud payloads pass through `sanitize_path`

## [1.0.0] - 2026-09-16

First public release.

### Added
- Installed software list with search, size / recent filters, and a fixed detail panel
- Deep uninstall flow: official uninstaller, leftover scan, dry-run, cleanup with Safety Vault backups
- Leftover evidence: confidence, risk, relation overview, and user-data protection (Documents / Downloads / sync never auto-selected)
- PATH cleanup with exact segment matching and environment broadcast
- Orphan leftover page and install monitor for before/after diffs
- Startup / services / scheduled tasks management
- History timeline, backup restore, ignore rules, and optional AI advisory (off by default)
- Custom title bar (no OS chrome) with in-app minimize / maximize / close
- System tray icon; close can minimize to tray or quit (More → 关闭窗口时)
- NSIS installer and portable zip for Windows x64

### Security
- AI API key stored with Windows DPAPI at rest
- Shared-runtime selections require explicit confirmation
- System paths and critical services are blocked from cleanup

<!-- Link definitions live at the bottom of the file (Keep a Changelog). -->
[1.1.1]: https://github.com/Tsuki-hash/Remova/releases/tag/v1.1.1
[1.1.0]: https://github.com/Tsuki-hash/Remova/releases/tag/v1.1.0
[1.0.0]: https://github.com/Tsuki-hash/Remova/releases/tag/v1.0.0
