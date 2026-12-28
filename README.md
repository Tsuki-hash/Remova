<div align="center">

<img src="src-tauri/icons/icon.png" alt="Remova" width="88" />

# Remova

**Windows 软件卸载与残留清理工具**

[English](./README.en.md) · 简体中文　｜　[使用指南](./USAGE.md) · [更新日志](./CHANGELOG.md)

[![Release](https://img.shields.io/github/v/release/Tsuki-hash/Remova?style=flat-square&label=release)](https://github.com/Tsuki-hash/Remova/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/Tsuki-hash/Remova/total?style=flat-square)](https://github.com/Tsuki-hash/Remova/releases)
[![License](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](./LICENSE)
[![CI](https://img.shields.io/github/actions/workflow/status/Tsuki-hash/Remova/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/Tsuki-hash/Remova/actions)

</div>

Remova 帮你卸载软件，找出遗留的文件、注册表项和启动项。清理前可以逐项查看判断依据，决定哪些删除、哪些保留。你也可以查找占用磁盘空间的大目录，或管理开机时自动运行的程序。

## 下载安装

**[下载最新正式版](https://github.com/Tsuki-hash/Remova/releases/latest)**　适用于 Windows 10 / 11（x64）。

| 选择 | 下载文件 | 适用场景 |
|---|---|---|
| **EXE（推荐）** | `Remova_*_x64-setup.exe` | 只为当前账户安装，直接运行即可 |
| MSI | `Remova_*_x64_zh-CN.msi` | 为所有用户安装，需要管理员权限，安装向导为中文 |
| 便携版 | `Remova_*_x64-portable.zip` | 完整解压后运行 `Remova.exe` |

Windows 安装包未签名。请从同一发布页下载 `SHA256SUMS.txt`，[核对文件校验值](./USAGE.md#下载安装与校验)后再运行。升级时请选择与原安装相同的渠道。

Remova 需要 [Microsoft Edge WebView2](https://developer.microsoft.com/en-us/microsoft-edge/webview2/)。安装程序会在缺少运行时时联网安装，便携版请先自行安装。

## 为什么选择 Remova

- **看清卸载目标。** 同名软件装了多份时，先核对版本、安装位置和所属账户。只看到弹窗时，也能从窗口找到对应软件。
- **知道为什么要清。** 卸载后，Remova 会列出残留及判断依据。遇到共享目录或疑似个人资料时，可以先保留，再单独核对。
- **确认清理结果。** 报告分别显示执行结果和复核结果。即使删除操作已完成，也能再查一遍哪些项目仍然存在。

![Remova 首页，可卸载软件、清理系统盘、查找大文件夹和检查卸载残留，图中使用示例数据](.github/images/home-zh.png)

## 功能一览

| 想做什么 | 在哪里操作 |
|---|---|
| 卸载一个或多个软件 | 在「卸载软件」搜索名称或发布者，按日期或大小排序，再选择单项或批量卸载 |
| 查看最近安装了什么 | 在「卸载软件 → ••• → 软件变化」保存本机清单，下次对比新增、未再发现、版本或位置变化的软件 |
| 清理以前卸载留下的文件 | 打开「清理空间 → 卸载残留」，按来源和位置核对 |
| 找出磁盘空间用在哪里 | 用「磁盘雷达」查看大目录，对比空间变化，或检查缓存和目录迁移选项 |
| 减少开机时自动运行的程序 | 在「开机启动」查看启动项、服务和计划任务 |
| 查看历史与恢复备份 | 在「操作记录」查看报告、核对待办或还原已备份的项目 |
| 查找其他工具 | 按 **Ctrl + K** 搜索文件占用诊断、损坏的安装记录、全局命令行工具等 |

[查看详细操作步骤](./USAGE.md) · [升级、降级与恢复](./RECOVERY.md)

## 安全与隐私

- **先核对，再清理。** 「检查清理计划」只做预览。服务和计划任务默认不勾选，删除前还会核对归属、身份和权限。
- **重要资料请先另存。** 常规清理备份默认关闭，启用后通常保留 7 天。备份只覆盖成功备份的项目，无法撤销软件自带卸载器的操作。
- **AI 功能可选。** 无需配置模型即可卸载和清理。智能筛选可选「仅用本地筛选」。使用在线筛选时，主动提交后才会发送输入和最多 40 个可见软件名。

[配置与隐私说明](./CONFIGURATION.md) · [安全问题报告](./SECURITY.md)

## 开发与贡献

Remova 使用 Tauri 2、Rust、React 和 TypeScript 构建。开发环境、运行命令与提交规范见[贡献指南](./CONTRIBUTING.md)。

[提交问题](https://github.com/Tsuki-hash/Remova/issues/new/choose) · [参与讨论](https://github.com/Tsuki-hash/Remova/discussions) · [项目网站](https://tsuki-hash.github.io/Remova/)

## 许可证

[MIT License](./LICENSE) · [第三方许可声明](./THIRD-PARTY-NOTICES.md)

## 免责声明

请在确认删除前核对目标。Remova 的清理备份不能替代完整的系统备份，也不保证能恢复所有数据。
