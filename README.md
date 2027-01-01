<div align="center">

<img src="src-tauri/icons/icon.png" alt="Remova" width="88" />

# Remova

**卸载有依据，清理有分寸。**

简体中文 · [English](./README.en.md)　｜　[官网](https://tsuki-hash.github.io/Remova/) · [使用指南](./USAGE.md) · [更新日志](./CHANGELOG.md)

[![Release](https://img.shields.io/github/v/release/Tsuki-hash/Remova?style=flat-square&label=release)](https://github.com/Tsuki-hash/Remova/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Tsuki-hash/Remova/total?style=flat-square)](https://github.com/Tsuki-hash/Remova/releases)
[![License](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](./LICENSE)
[![CI](https://img.shields.io/github/actions/workflow/status/Tsuki-hash/Remova/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/Tsuki-hash/Remova/actions)

</div>

Remova 是一款开源的 Windows 卸载工具。它会说明文件为什么被列为残留，删除前再次检查有没有其他软件在用，清理后还可以逐项复核。

比如，卸载剪辑软件时你选中了两项缓存。清理前，Remova 发现另一款软件也用到了缩略图目录，就会保留它，只清理仍符合条件的那一项。

**[在官网试一遍清理示例 →](https://tsuki-hash.github.io/Remova/#demo)**　仅用示例数据，不读取你的电脑。

## 下载安装

**[下载最新正式版](https://github.com/Tsuki-hash/Remova/releases/latest)**　Windows 10 / 11（x64） · [1.6.4 发行说明](https://github.com/Tsuki-hash/Remova/releases/tag/v1.6.4)

| 选择 | 下载文件 | 适用场景 |
|---|---|---|
| **EXE（推荐）** | `Remova_*_x64-setup.exe` | 只为当前账户安装，直接运行即可 |
| MSI | `Remova_*_x64_zh-CN.msi` | 为所有用户安装，需要管理员权限，安装向导为中文 |
| 便携版 | `Remova_*_x64-portable.zip` | 完整解压后运行 `Remova.exe` |

Windows 安装包未签名。请从同一发布页下载 `SHA256SUMS.txt`，[核对文件校验值](./USAGE.md#下载安装与校验)后再运行。升级时请选择与原安装相同的渠道。

Remova 需要 [Microsoft Edge WebView2](https://developer.microsoft.com/en-us/microsoft-edge/webview2/)。安装程序会在缺少运行时时联网安装，便携版请先自行安装。

## 为什么选择 Remova

| 实际情况 | Remova 怎么处理 |
|---|---|
| **同一个软件装了两份** | 卸载前核对版本、安装路径和所属账户。用准星选中弹窗时，如果它来自共用的更新器，Remova 会列出可能的来源，留给你核对。 |
| **怕卸载时丢了聊天记录** | 启动厂商卸载器前，Remova 会检查个人资料。发现疑似聊天记录、密钥或未能完整检查的目录时，批量任务会暂停相关软件，交给你单独核对。 |
| **确认后，目录里又有了新文件** | 备份和删除前会重新核对范围。备份后新增或变更的文件会保留。遇到新的受保护引用或无法核实归属时，停止处理受影响的内容。 |
| **报告说已删除，现在还在吗？** | 可对实际执行过的删除做只读复核，区分「已不存在」「仍存在」「未核实」。例如，执行了 8 项删除，复查时可能有 6 项已不存在、1 项仍在、1 项无法读取。 |

[![Remova 首页，显示卸载、系统盘清理、大目录与残留检查入口，下方是最近一次清理和待处理事项。使用示例数据。](website/assets/home-zh.png)](https://tsuki-hash.github.io/Remova/#cases)

## 功能一览

| 想做什么 | 在哪里操作 |
|---|---|
| 卸载一个或多个软件 | 在「卸载软件」搜索名称或发布者。批量中断后，可在当前会话中继续未执行项。如果无法继续观察卸载器，请先手动核对结果，勿重复卸载 |
| 查清最近多了什么 | 在「卸载软件 → ••• → 软件变化」保存本机清单，之后对比新增、未再发现、版本或位置变化的登记 |
| 已经用 Windows 卸载了软件 | 在「清理空间 → 卸载残留」核对线索。有旧清单时，可按之前的安装位置筛选新扫描结果 |
| 找出磁盘空间用在哪里 | 用「磁盘雷达」对比同一范围的大目录，反查软件、快捷方式和服务的引用，再决定是否清理或迁移 |
| 只想关掉登录弹窗 | 按窗口定位软件，核对匹配的当前账户启动项，确认后单独停用。程序可以继续运行 |
| 管理开发环境 | 在「全部工具」查看全局 npm、pnpm 和 Yarn Classic 包，核对命令入口。清理时可以分开选择目录和 PATH 条目 |
| 回看任务或恢复备份 | 在「操作记录」查看报告、核对待办或还原已备份的项目。按 **Ctrl + K** 可搜索全部工具 |

[详细操作步骤](./USAGE.md) · [升级、降级与恢复](./RECOVERY.md)

**1.6.4 已重新发布。** 修复了确认更新后误报「已有任务进行中」、下载无法开始的问题。可从软件变化或重启后的卸载提醒定位原目录，也可按文件名或相对路径搜索备份。[发行说明](https://github.com/Tsuki-hash/Remova/releases/tag/v1.6.4)

卸载前可另存 VS Code 或 Notepad++ 的默认快捷键文件，也可从已验证的备份单独取回文件。「只清缓存」支持核实 VS Code 和 Google Chrome 的部分专属缓存。体检可去重，安装诊断和打开方式检查可对比各来源。[查看操作与限制](./USAGE.md#卸载与清理)。

如果本地偏好无法保存，本次仍可切换语言和筛选软件。还原点、复扫和关闭方式也会在本次会话中生效。下次启动时可能恢复到上次保存的设置或默认值。

**清缓存前请核对安装范围。** 当前用户安装的软件只能在普通权限下清缓存，无法同时创建需要管理员权限的安全库备份。需要备份时请保留原文件。

从 1.6.2 或更早的当前用户版升级到 1.6.3 时，请用原账户以普通权限手动安装一次已校验的 EXE。此后从原安装目录启动，即可在 Remova 内确认安装后续签名更新。若需要手动更新，检查结果会说明原因。确认时版本已变化，请重新检查更新。全机 MSI 和便携 ZIP 也需先手动升级到 1.6.3。此后两者都支持应用内更新。MSI 可能要求管理员确认。便携版请完整解压，更新时会保留旧版副本。

已装原 1.6.4 的用户不会收到同版本更新提示。请重新下载并校验，按[重新安装步骤](./RECOVERY.md)手动覆盖。若 1.6.3 空闲时仍提示「已有任务进行中」，请按[手动更新步骤](./USAGE.md)安装同渠道的包。

## 安全与隐私

- **先看清理范围。** 「检查清理计划」只预览。服务和计划任务默认不勾选，删除前还会检查归属、身份和权限。
- **重要资料请先另存。** 常规清理备份默认关闭，启用后通常保留 7 天。还原前会校验备份。备份有变化时，请先重新预览。未完成的空备份请重新加载列表，核对后再确认删除。只有成功备份的项目可恢复，备份无法撤销软件自带卸载器的操作。
- **AI 功能可选。** 卸载和清理无需配置模型。智能筛选可选「仅用本地筛选」。在线筛选只有主动提交后才会发送输入和最多 40 个可见软件名。

[配置与隐私说明](./CONFIGURATION.md) · [安全问题报告](./SECURITY.md)

## 开发与贡献

Remova 使用 Tauri 2、Rust、React 和 TypeScript 构建。开发环境、运行命令与提交规范见[贡献指南](./CONTRIBUTING.md)。

[提交问题](https://github.com/Tsuki-hash/Remova/issues/new/choose) · [参与讨论](https://github.com/Tsuki-hash/Remova/discussions)

## 许可证

[MIT License](./LICENSE) · [第三方许可声明](./THIRD-PARTY-NOTICES.md)

## 免责声明

请在确认删除前核对目标。Remova 的清理备份不能替代完整的系统备份，也不保证能恢复所有数据。
