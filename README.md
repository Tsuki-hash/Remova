<div align="center">

<img src="src-tauri/icons/icon.png" alt="Remova" width="96" />

# Remova

**Windows 深度卸载 · 删得干净，也知道删了什么**

[English](./README.en.md) · 简体中文 · [产品与下载](https://tsuki-hash.github.io/Remova/)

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

## 软件变化 · 1.6.0 开发预览

这周安装了转换器，还多出了什么？打开「软件 → 软件变化」，先预览桌面软件登记，再决定是否保存一份清单。下次比较时，同一次安装的版本或位置变化会单独标出。两次清单之间新出现的软件可能互不相关。

![虚构示例中有一款软件新出现，一款升级，一款本次未见](website/assets/install-changes.png)

**已经从 Windows 卸载了软件？** 找到「本次未见」的记录，按原位置筛选一次新的孤儿扫描。找不到相同目录时，小型配置目录、嵌套目录或自定义位置仍可能有文件。首次使用且没有旧清单时，可以直接检查孤儿残留。

**只想关掉登录时的弹窗？** 用「定位窗口」拖选窗口，也可以用方向键和 Enter 选择。核对版本、安装目录和账户后，点「查看启动项」。停用前逐条确认，恢复时再次确认。只改当前账户中核实过的直接启动项，保留正在运行的程序。

[观看 28 秒无声演示，使用虚构数据](website/assets/sign-in-example.mp4) · [查看共享更新器无法确定来源的示例](website/assets/shared-program.png)

以上为开发中的界面。要使用当前正式版，请前往[下载与安装](#下载安装)。

## 为什么选择 Remova

卸载一个软件后，安装目录的缓存和旧配置可能还在。Remova 会列出每项残留的判断依据，并把需要你确认的项目放在前面。下图使用示例数据。

![Remova 残留核对界面](website/assets/leftover-evidence.png)

**深度卸载**先运行软件自带的卸载器，在确认 Windows 已移除软件登记后再扫描残留。你可以核对每一项、选择是否创建备份，然后确认清理。

| 能力 | 说明 |
|---|---|
| **软件详情** | 点行核对安装位置和占用，查看关联项目，选择卸载软件、仅官方卸载或强制清理残留 |
| **深度卸载闭环** | 确认框写清流程；阶段条（识别→官方卸载→扫描→分析→报告）；清理后报告与复核 |
| **证据扫描** | 安装目录、快捷方式、TEMP、注册表、Run、服务、计划任务、**PATH、CLSID/Shell、驱动、跨盘浅根、WebView2 缓存、主目录点目录、MuiCache** |
| **说人话** | 每条残留标明发现的依据，按「可安全清理」「建议确认」「默认跳过」展示 |
| **判断依据** | 孤儿残留可展开：无卸载记录 / 含 exe / 配置文件 / 安装根目录 / 最近修改等证据 |
| **深度卸载补充** | 损坏的 MSI 安装记录、孤儿防火墙规则、失败项锁占用诊断（确认后可结束安装目录内的进程并重新扫描/重试）；报告显示实删/保留/待重启体积，可重新扫描或做只读深度注册表核查 |
| **用户数据红线** | Documents / Downloads / 同步冲突目录默认不勾，避免误删你的文件 |
| **删除保险箱** | 清理前**可选**备份（确认框默认不勾）；会话保留 7 天；报告与历史可打开已有备份 |
| **可验证** | 清理后复核 checklist（路径 / 注册表 / PATH 是否真的清掉） |
| **软件变化** | 在软件页预览并主动保存一份本机桌面软件清单。对比时可按本次未见软件的旧位置筛选一次新的只读扫描。只剩少量配置、嵌套目录及自定义目录可能未被扫描到。实际清理须在孤儿残留页重新核对 |
| **孤儿残留** | 一级页面专列：无安装记录的残留，按来源分组；上次清理结果和保留原因在重扫及离页返回后仍可查看 |
| **系统项语义** | 启动项和服务显示可读名称、来源和可用图标。服务分别显示运行状态与启动类型。选中计划任务即可查看程序、完整任务路径和运行时间。 |
| **智能能力（可选）** | 智能筛选保留手动批选。解释扫描、生成风险简报、总结报告各自按需点击。切换语言或模型后需重新点击，清理确认可直接使用本地判断。 |

---

## 功能一览

### 从首页开始

- **卸载软件**可打开软件列表。首次使用时可以跟随引导，依次选择软件、核对残留和查看报告。
- **系统盘空间不足**可查看系统盘体检。**查找大目录**可打开磁盘雷达。**孤儿残留**列出需要核对来源的项目。
- 首页显示最近一次清理。右上角的「待处理」可打开重启复查、即将到期的备份、目录迁移及安装追踪。可在「设置与帮助」将启动页改为软件列表。

### 已安装软件列表
- 来源：HKLM64 / HKLM32 / HKCU / Microsoft Store（MSIX），保留有身份冲突的安装供核对
- 从 Windows 应用包、卸载记录、MSI 产品或可匹配的本机快捷方式和主程序取图标。
- 智能筛选只筛选或分析。在线样本和本地匹配都会排除按名称、发布者或位置忽略的软件。批量操作栏可逐项移除勾选，默认保留筛选外的勾选但只处理当前结果，明确选择全部才纳入筛选外项目。
- 列表优先标记无卸载命令或大体积软件。用「近 30 天安装」筛选查看包括今天在内的最近 30 个本地自然日安装的软件。
- 搜索、排序、虚拟化大列表；拖放 exe / 安装目录可分析
- 批量卸载前可核对软件名称。按名称或发布者忽略的软件会退出已选队列。
- 软件页可直接打开磁盘雷达。通过磁盘雷达或拖入陌生目录反查本地安装登记、桌面与开始菜单快捷方式、服务程序路径；来源读取不完整时会提示。

### 继续批量任务与保护资料（1.6.0 开发预览）

- 卸载 MSI 软件时，Remova 会核对产品码和安装范围。普通与静默卸载命令指向不同产品，或无法确认目标时，Remova 会停止操作。请刷新软件列表并核对安装来源。
- 清理过程中，其他软件或 Windows 服务可能开始使用某个目录。确认有引用或无法继续核实时，Remova 会保留剩余内容。请先查看报告，再决定是否重新扫描。
- 本次打开 Remova 期间，可以重新打开批次摘要。「继续未执行项」只列从未启动的项目。明确失败的项目另行重试。结果未知时先检查原任务，避免重复运行卸载器。
- 发现聊天记录、密钥或未能完整检查的目录时，批量任务会把相关软件留给你单独核对。Remova 保留受保护的目录及父目录。软件自带的卸载器仍可能移除资料。只有一份副本时请选「暂不卸载」，先用软件自己的导出功能另存一份。
- 勾选备份后，备份失败会中止清理。未勾选仍可清理，此时没有可用于还原的副本。如果报告提示只处理了部分文件，请先复扫并核对备份。原目录仍在时，请将缺少的文件另存到新的空目录。
- 启用忽略规则后，重启复查提醒会隐藏相应的软件名称和版本。清理报告导出和可选的智能摘要会隐去无法核实的位置，即使允许显示完整路径也一样。
- 清理报告会把已执行的删除和复核结果分开。例如，执行了 8 项删除，复核时可能只有 6 项确认已不存在，另 1 项仍在、1 项无法核实。重新核实只读取当前状态。

### 深度卸载流程
1. **识别** 安装类型与关联  
2. **官方卸载** 优先调用软件自带卸载器。登记仍存在或无法读取时，保留相关文件并提示下一步。
3. **扫残留** 实时概况（可安全清理 / 建议确认 / 默认跳过）。卸载后重新扫描时会核对当前登记，软件重新登记后会保留相关文件。
4. **清理报告** 查看已删除、失败、跳过和待重启的项目，以及扫描时估算的项目体积。可打开已验证备份的恢复预览，或重新扫描该应用。

### 清理与备份
- 可以先用「检查清理计划」预览。需要备份时，在确认清理前勾选「创建备份」，它默认关闭。
- 目录和 PATH 条目即使显示同一路径也可分别选择。改选后需要重新检查清理计划。专项清理目标变化时，请重新扫描并确认选中项。
- **分步卸载**先运行厂商卸载器。核实登记已移除后，重新扫描残留，再单独选择备份并确认清理。
- **联合卸载与清理**确认后，若勾选备份，先备份所选且通过检查的残留。备份失败时本次任务中止，厂商卸载器不会启动。核实卸载成功后自动清理仍符合条件的已选项，不再询问。
- **批量卸载**每项按联合流程处理。没有可备份的残留时不创建空会话，仍可能启动卸载器。需要单独核对的项目会暂停，结果未知时请先在汇总中复查，避免重复卸载。
- 在「工具箱 → 还原备份」中可恢复成功备份的文件和设置。备份无法撤销厂商操作，重要资料请先另存。可再生缓存工具会在确认时说明其清理方式。
- **当前用户安装（HKCU）** 请先另存重要资料，再在原账户以普通权限运行厂商卸载器。卸载后可在当前会话核对残留。退出或提权重启 Remova 后，本次复核凭据随即失效。管理员模式不能接续原 HKCU 任务，即使原登记仍存在。
- **需要可验证的清理备份时**，在同一账户以管理员权限打开「孤儿残留」，独立扫描并逐项核对归属。仅对这次重新识别且允许清理的目录勾选备份。仍有登记或归属不明的目录可能不会列出。该入口无法找回原清单中的注册表单值或 PATH 条目。无法确认时请保留。
- 系统还原点开关独立于备份，默认尝试创建。可在「设置与帮助」中关闭。
- 共享运行库（VC++ / .NET 等）默认不勾  
- 备份根目录（仅勾选备份时生成）：`%PROGRAMDATA%\Remova\Backup\`

### 工具箱

「还原备份」和「清理历史」在顶部，其余工具可按用途查找或搜索。
- 孤儿残留页、启动项 / 服务 / 计划任务管理；损坏的安装记录与孤儿网络规则面板  
- 安装包与更新缓存、专项缓存清理：主列表标注「还有 N 项未显示」（缓存清理另列出读不到的位置）
- **磁盘雷达**：只读查看哪些目录占空间；总览为各根合计置顶、子目录按体积排序（系统盘最多 24 行、其他盘与下钻最多 12 行），未能测完的目录标注 `≥` 下限和已检查条目数，下钻列表标注「还有 N 项未显示」，系统盘总览注明仅统计五个已知根  
- **空间追踪**：磁盘空间变少时，在磁盘雷达记住一次测量，再扫描同一卷和范围。对照两次时间、盘符和范围，找出增长最多的目录并反查引用。能核实为可再生缓存时，可重新检查并预览清理该目录，默认不勾选。增长量不是可释放空间。
- **C 盘空间体检**：概览（卷容量、目录链接与死链）、清理与迁移（处置清单，可清理项置顶并可勾选清理，迁移候选交给目录迁移）、组件存储（WinSxS DISM 只读分析）
- **可再生缓存清理**：仅限固定布局（更新下载缓存、临时目录、崩溃转储等），确认时明示不创建备份；只删内容、目录保留，被占用文件如实跳过  
- **目录迁移（junction）**：从空目标开始复制，切换前逐文件核对，已有目标文件会保留。切换后可在目标与备份一致时回滚。切换或回滚中断后，凭有效收据和两份一致的数据可恢复到空缺的原路径。收尾只删除已验证有一致副本的备份，删除后无法回滚。
  自动复制要求 Windows 10 1709 或更新版本，且源目录与目标目录都在本地 NTFS 卷。源目录内有链接、EFS 加密项或目录命名数据流，或目标会继承 EFS 加密时，请按 [恢复手册](RECOVERY.md#57-目录迁移的手工处理) 保留原件并手工迁移。
- **全局 CLI 包**：查看 npm、pnpm 和 Yarn Classic。npm 包可备份后删除。普通权限下，默认位置中的 Yarn Classic 独立包可备份后移除。还原会把原始 Yarn 目录移回原位。pnpm 提供命令入口清单和卸载指引。
- **系统痕迹与便携应用**：核对失效文件关联并登记便携应用位置。管理应用权限请前往 Windows 隐私设置。
- 历史时间线、CSV 导出、安装监控  
- 深色 / 浅色 / 跟随系统主题，中文 / English

---

## 下载安装

前往 **[Releases](https://github.com/Tsuki-hash/Remova/releases)** 下载最新版本：

Windows 安装包未签名。升级到 1.5.3 或从此版本升级时，请从官方发布页手动下载并校验同一渠道的安装包或便携 ZIP。NSIS 维护当前账户的安装目录。全机 MSI 默认安装到 Program Files，后续升级沿用 MSI 记录的机器级目录。 如需自定义 MSI 安装位置，请选择与当前用户版不同的目录。反过来也一样：已安装全机 MSI 时，当前用户版会拒绝写入同一个目录，并提示另选位置。

手动下载时，请从同一发布页获取发行包和 `SHA256SUMS.txt`，在 PowerShell 中运行以下命令并核对同名文件的 SHA-256。匹配后再运行安装程序或解压便携版。

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath (Read-Host '输入下载文件的完整路径（不要加引号）')
```

可输入实际下载的 EXE、MSI 或 ZIP 路径。发布页还提供 `SBOM.cdx.json`，列出 Windows x64 的 Rust 运行依赖和 npm 生产依赖。
>
> Authenticode 标识 Windows 发布者，由 SignPath 单独配置。应用内更新须显式启用并提供三项更新器签名配置，才生成 `latest.json` 与 `.sig`。MSI 和便携版使用手动下载。发布配置见 [签名与发布说明](.github/RELEASE_SIGNING.md)。

遇到问题可以填写 GitHub 反馈表，使用交流可前往 Discussions。上传日志前请核对隐私信息，清理报告可复制脱敏摘要。 [提交反馈](https://github.com/Tsuki-hash/Remova/issues/new/choose) · [使用交流](https://github.com/Tsuki-hash/Remova/discussions)

| 安装包 | 说明 |
|---|---|
| `Remova_*_x64-setup.exe` | NSIS 安装程序（推荐） |
| `Remova_*_x64_zh-CN.msi` | MSI 安装程序（per-machine，仅中文向导；非管理员需 UAC 提权） |
| `Remova_*_x64-portable.zip` | 便携版 zip，解压即用 |

Remova 需要 Windows 10 / 11（x64）和 Microsoft Edge WebView2 Runtime。运行时缺失时，NSIS 和 MSI 安装器会通过内置的 Microsoft 引导程序联网安装。便携版要求启动前已安装运行时。在离线环境使用任一安装包或便携版前，请在联网电脑下载 x64 Evergreen 独立安装程序，转到目标电脑安装运行时。[Microsoft WebView2 下载](https://developer.microsoft.com/en-us/microsoft-edge/webview2/)

NSIS 为当前用户安装。安装、升级或卸载时，请直接运行安装程序或卸载程序，无需选择「以管理员身份运行」。

清理系统级应用、全机 PATH、服务和防火墙规则，或还原到受保护目录时，请以管理员身份运行 Remova。删除防火墙规则前会检查整批权限。已确认使用普通权限时，Remova 会先提示以管理员身份重启，本次不提交删除。重启后请重新扫描、勾选并确认。只有在软件页且已确认使用普通权限时，才会显示提权按钮。

自动还原 RSEAL2 备份前会验证整个会话。请在创建备份的同一 Windows 安装中，以创建备份的账户提升为管理员后运行 Remova。 自动还原文件需要 Windows 10 1709 或更新版本。更早的版本可在预览中找到备份里的文件位置，再打开备份文件夹手工复制。

> **便携版**：从同一发布页下载并校验 `Remova_*_x64-portable.zip`，解压完整 ZIP 后启动 `Remova.exe`。请先安装 WebView2。移除便携版和处理已保存数据的步骤见[恢复手册](RECOVERY.md#7-卸载及保留的数据)。

全机 MSI 使用机器范围的 WebView2。两种安装同时存在时，可按 [恢复手册](RECOVERY.md#辨认和卸载同名安装) 核对目录和渠道后单独卸载或降级。

升级、降级与异常恢复（迁移卡住、备份读不出、清理后找回文件）请按 [升级、降级与恢复操作手册](./RECOVERY.md) 执行；AI、扫描范围与备份的配置位置和数据去向见 [配置与隐私说明](./CONFIGURATION.md)。

---

## 快速开始（开发者）

### 环境

| 工具 | 版本 |
|---|---|
| Rust | ≥ 1.95 |
| Node.js | 22.22.2+（22 系列）、24.15.0+（24 系列）或 26+ |
| Windows | 10 / 11 |

### 命令

```powershell
# 前端
npm ci
npm run build
npm run coverage

# 后端
cd src-tauri
cargo test --workspace
# 热点纯函数微基准（可选，仅本地）
cargo bench

# 开发运行
npx tauri dev

# 打包
npx tauri build
```

贡献规范见 [CONTRIBUTING.md](./CONTRIBUTING.md)。

---

## 安全说明

- 真实删除必须经过 UI 确认，并通过 `safety` 门禁检查。无法长按时，可在长按确认框中选择「使用两步确认」，再确认具体操作。
- 分析和清理依据最近一次扫描的应用身份与路径。HKCU 与 HKLM 同名记录分别处理。管理员模式拒绝分析、卸载和清理 HKCU 应用。切勿改选同名全机安装来继续原任务。
- 先点击**检查清理计划**核对所选项目。预演不会卸载或删除任何内容。
- 备份是尽力而为，**不能替代系统备份**；备份目录使用私有 ACL（SYSTEM / Administrators / 当前用户）。
- 带备份清理会保留备份完成后新建或变更的文件。备份副本缺失、内容无法校验或源文件含有备份格式无法保存的 NTFS 命名数据流时，受影响的原件会保留。
- 预览显示「可继续还原」时，选回同一备份即可在 Remova 创建且身份一致的目录中补齐缺失项，已有文件会保留。若预览显示「已存在」（包括旧版本留下但无法识别的部分还原目录），先核对已有内容。要在原路径还原冲突项，请将对应内容移到安全位置，再重新预览。
- 1641 待重启期间所有清理与还原入口保持阻断；状态文件损坏时按“待重启”处理（fail-closed）。
- 服务和计划任务属于高风险项目，默认不勾选。仅在手动选择、确认并通过归属、身份和权限检查后才可删除。注册表备份不能保证完整重建服务或任务。

---

## 技术栈

```text
UI     React 19 + Vite + TypeScript
壳层   Tauri 2
后端   Rust（注册表 / 文件系统 / 服务 / 任务）
测试   Vitest + cargo test
打包   NSIS / MSI
```

---

## 目录结构（公开）

```text
Remova/
├── src/                 # React 前端
├── public/              # 构建时原样复制的静态资源（logo.png）
├── src-tauri/           # Rust 后端与打包配置
├── scripts/             # 构建 / 辅助脚本
├── .github/
│   ├── workflows/       # CI / Release
│   ├── signpath/        # SignPath 签名工件配置
│   └── RELEASE_SIGNING.md
├── SECURITY.md          # 安全策略与漏洞私下报告渠道
├── RELEASE-STATUS.md    # 发版状态与门槛记录
├── index.html           # Vite 入口 HTML
├── package.json         # 前端依赖与脚本（版本号唯一源）
├── package-lock.json    # 锁定依赖树
├── tsconfig.json        # TypeScript 配置
├── vite.config.ts       # Vite / Vitest 配置
├── eslint.config.mjs    # ESLint 配置
├── CHANGELOG.md
├── CONTRIBUTING.md
├── LICENSE
├── README.md            # 本文件（中文）
└── README.en.md         # English
```

> 版本号以 `package.json` 的 `version` 为准；`Cargo.toml` / `Cargo.lock` / `tauri.conf.json` / `package-lock.json` 由 `npm run check-versions` 对齐。

---

## 贡献

欢迎 Issue 与 Pull Request：

1. Fork 并创建功能分支
2. 运行 `cargo test --workspace` 与 `npm run coverage`
3. 使用 Conventional Commits（`feat:` / `fix:` / `docs:` …）
4. 用户可见变更请更新 `CHANGELOG.md`

详见 [CONTRIBUTING.md](./CONTRIBUTING.md)。

---

## 许可证

[MIT License](./LICENSE)

---

## 免责声明

请在审阅清理列表后自行判断风险再执行。备份为尽力而为，不构成完整系统备份或数据恢复保证。

---

<div align="center">

如果 Remova 对你有帮助，欢迎点个 ⭐ Star 支持

[![Star](https://img.shields.io/github/stars/Tsuki-hash/Remova?style=social)](https://github.com/Tsuki-hash/Remova)

</div>
