# Windows 发行验收与专项检查

## 可选的本机启动记录

从同一批待发布附件生成 `package-exe-reference.json`，解压便携包。用同一台 Windows 电脑，先在普通 PowerShell 运行以下命令，再在管理员 PowerShell 将 `-Mode` 改为 `elevated`、输出改为 `elevated-launch.json`。每次运行前关闭已有 Remova。脚本会读取实际 Remova 进程的令牌，检查令牌与所选模式匹配，并核对进程身份和 WebView2 导航就绪，最后关闭该实例。

```powershell
$reference = Get-Content -Raw 'D:/acceptance/package-exe-reference.json' | ConvertFrom-Json
$commit = '<候选提交的 40 位 SHA>'
$tag = '<vX.Y.Z>'
$candidateVersion = $tag.Substring(1)
pwsh -NoProfile -File scripts/acceptance/record-launch.ps1 `
    -ExePath 'D:/candidate/portable/remova.exe' -CandidateCommit $commit -CandidateVersion $candidateVersion `
    -ExpectedExeSha256 $reference.portable.executable_sha256 -Mode client -Out 'D:/acceptance/client-launch.json'
```

执行这项检查时，用 `release-approval.ps1 -LaunchRecord` 一次传入普通和管理员权限的两份记录。未执行时省略该参数。发布签批仍会重新提取三渠道主程序并核对附件、候选提交和批准的发布信息。以下虚拟机矩阵和性能检查可按需要单独执行。

## 工具页定向验收

在同一版本上分别记录操作就绪、扫描覆盖和保护结果。对照样本、受限样本、现场观察分开出结果，不能互相抵消。

- 正常样本继续用 `secondary-readiness.cjs` 的 `inspectTool` 和 `finishWalk`。每页都要匹配标题、内容、可用控件和预期告警。完整扫描要求所有数据源完成。部分完成、未知、失败、取消、漏页和 30 秒超时均不能通过。
- 现场用 `observeTool` 单独记录 `usable`、`coverage`、`protection`。拒绝提示只说明观察到提示。未检验实际对象时不能据此判定保护通过。核对每个工具的实际操作，不能用页面标题代替。
- 受限场景用独立临时目录和唯一目标，预先指定精确提示。调用 `inspectRestrictedTool(page, name, { notice, blocked }, readEvidence)`。达到上限时设 `blocked` 为 false，预期阻止清理时设为 true。回调从该样本取得目标可选性 `selectable`、实际写入次数 `writes` 和内容及对象身份是否不变 `unchanged`。目标必须不可选、零写入且保持原状。缺少证据直接失败。受限样本通过后仍保留 partial。
- CLI 分别在新进程和再次进入时记录清单、残留和 Yarn 状态。超时保留原失败，附上仍在等待的阶段、窗口可见性和已完成命令耗时。缺少阶段数据或耗时不表示耗时为零。Windows 可在 src-tauri 下运行 `cargo test --lib time_cli_inventory_stages -- --ignored --nocapture --test-threads=1`，对照仅枚举元数据和同时统计目录大小的开销。该命令只读本机包目录，不输出路径、包名或配置内容。

## 一次性 Windows VM 专项

本套件用于在隔离环境专项验证以下场景：

- **凭据与授权**：凭据绑定、重定向、孤儿授权分类与权限矩阵
- **安装矩阵**：安装 / 升级 / 降级 / 回滚与关键路径
- **性能基线**：性能与容量基线（阈值由维护者先定，见第 5 节）

**只能在一次性 Windows VM 快照上运行。** 脚本会在启动时拒绝在非一次性环境执行，但请把这条当作第二道保险，而不是第一道。

---

## 1. 前置条件

| 项目 | 要求 |
|---|---|
| 环境 | Windows 10 或 11 x64，**一次性 VM 快照**，可随时回滚 |
| 权限 | 需要一次管理员令牌与一次普通用户令牌（两组结果都要） |
| 产物 | 待验收的安装包：NSIS、MSI、portable zip，来自同一 commit |
| 校验 | 每个产物的 SHA-256，与 `SHA256SUMS.txt` 一致 |
| 网络 | 重定向检查需要访问本机回环；其余场景建议断网运行，避免真实外部请求 |

**不要在以下环境运行**：日常开发机、生产桌面、共享 CI runner、任何无法整体回滚的机器。

---

## 2. 运行方式

在用于审查发行附件的 Windows 机器上，切换到候选提交，用可信的 7-Zip 和 WiX 3 `dark.exe` 生成可执行文件参考摘要。脚本只解包，并逐字节核对三种包内的 `LICENSE` 和 `THIRD-PARTY-NOTICES.md`。把生成的 JSON 随同一批附件交给各验收环境和签批人。

```powershell
$tag = '<vX.Y.Z>'
$candidateVersion = $tag.Substring(1)
./scripts/acceptance/get-package-exe-reference.ps1 -Artifacts 'D:/artifacts' -CandidateVersion $candidateVersion `
    -SevenZip 'C:/Program Files/7-Zip/7z.exe' -WixDark 'C:/Tools/WiX/bin/dark.exe' |
    Set-Content -Encoding utf8 'D:/acceptance/package-exe-reference.json'
```

`release-approval.ps1` 在签批与发布验证时也会重新解包同一批附件。签批机的提取工具若位于非默认路径，可为该脚本指定 `-SevenZip` 和 `-WixDark`。

```powershell
# 1. 确认是隔离 VM 并接受风险（脚本会二次确认）
$env:REMOVA_ACCEPTANCE_ISOLATED_VM = "1"
$env:REMOVA_ACCEPTANCE_ARTIFACTS  = "D:\artifacts"   # 存放三个安装包
$env:REMOVA_ACCEPTANCE_OUT        = "D:\acceptance"  # 结果输出目录

# 2. 用候选构建记录里的完整提交 SHA 替换占位符
$candidateCommit = "<候选提交的 40 位 SHA>"
$tag = '<vX.Y.Z>'
$candidateVersion = $tag.Substring(1)
$packageExeReference = 'D:/acceptance/package-exe-reference.json'
pwsh -NoProfile -File scripts/acceptance/run-acceptance.ps1 -Suite client -CandidateCommit $candidateCommit `
    -CandidateVersion $candidateVersion -PackageExeReference $packageExeReference

# 3. 在同一隔离 VM 中另开管理员 PowerShell，进入仓库根目录。
# 在新终端重新设置全部变量。两次使用同一提交、标签、附件目录与主程序摘要参考文件。
$env:REMOVA_ACCEPTANCE_ISOLATED_VM = "1"
$env:REMOVA_ACCEPTANCE_ARTIFACTS  = "D:\artifacts"   # 存放三个安装包
$env:REMOVA_ACCEPTANCE_OUT        = "D:\acceptance"  # 结果输出目录

# 请再次使用同一构建记录里的完整提交 SHA 和版本标签
$candidateCommit = "<候选提交的 40 位 SHA>"
$tag = '<vX.Y.Z>'
$candidateVersion = $tag.Substring(1)
$packageExeReference = 'D:/acceptance/package-exe-reference.json'
pwsh -NoProfile -File scripts/acceptance/run-acceptance.ps1 -Suite elevated -CandidateCommit $candidateCommit `
    -CandidateVersion $candidateVersion -PackageExeReference $packageExeReference
```

在 Windows 10 和 11 上各留存两份摘要。脚本核对 `SHA256SUMS.txt` 中的三类发行包。按提示亲自执行各场景，输入观察结果和非空日志或截图路径。结果写入独立运行目录的 `acceptance-summary.json`，并附带与摘要哈希一致的证据副本。跳过、失败、缺包、错包或缺证据均不通过。

到各渠道的首次启动检查时，先按该渠道的提示安装或解压候选包，并关闭已打开的 Remova。输入该渠道 `remova.exe` 的完整路径。脚本启动并关闭这个实例，记录实际进程路径、产品版本、SHA-256、进程 ID，以及通过 UI Automation 核对进程版本对应的两个可见且可用的同语言导航按钮。1.4.x 为「软件、更多」，1.5.x 为「软件、工具箱」，1.6.0 为「卸载软件、全部工具」。英文界面核对相应英文名称。升级和回退均以实际启动的程序版本为准。程序摘要须与同一渠道的独立解包结果一致。此后重新打开同一程序完成手工功能检查。

---

## 3. 凭据与授权验收要点

### 凭据绑定来源

| 步骤 | 预期 |
|---|---|
| 填入云端假 Key，保存 | 保存成功 |
| 切换提供商（不改 Key 输入） | 旧 Key 被清除，面板不再显示「已保存」 |
| 保存后切回原提供商 | 需要重新填写，不复用旧 Key |
| 填入 Key 后改为本地回环端点 | 请求中不出现旧云端 Key |
| 使用显式「清除」 | Key 被删除；重新分析不带鉴权头 |

### 重定向不转发凭据

在隔离 VM 中自行搭建回环服务，记录请求是否抵达以及请求头是否包含测试凭据：

| 场景 | 预期 |
|---|---|
| 301 / 302 / 303 同源 | 不自动跟随，或跟随后不带 `x-api-key` |
| 301 / 302 / 303 跨源 | 目标端点收不到 Key |
| HTTPS → HTTP 降级 | 拒绝，不发出请求 |
| 307 / 308 | 按实现拒绝或安全处理，日志无 Key |

### 孤儿授权分类

| 步骤 | 预期 |
|---|---|
| 正常扫描一个 shared 目录候选 | 该候选默认不勾选 |
| 用测试工具改写 IPC 请求，把 `shared` 置为 false | 执行被拒绝，且不发生任何删除 |
| 同样改写 `service_bound`、`kind` | 逐项被拒绝 |
| 未扫描过的新路径 | 被拒绝 |
| 扫描后取消，再请求该扫描的结果 | 被拒绝（不发布陈旧授权） |
| 普通非保护候选 | 正常清理成功（正例对照） |

提权测试分别验证 AI 配置的 DPAPI 失败路径与备份封印密钥不可读路径。AI 测试应制造用户凭据 DPAPI 操作失败，检查配置无明文凭据。备份测试应在 VM 快照内让备份封印密钥不可读并尝试恢复。两组用例各保留相应结果。

---

## 4. 安装与关键路径

按渠道各跑一遍，记录每一步的实际结果：

1. 全新安装 → 首次启动 → 应用列表可加载
2. 分析隔离样本，点击「检查清理计划」，在确认清理前勾选创建备份。管理员路径用有合格项目的样本验证先创建封印备份、再清理，并在同一账户下以管理员权限从已创建的会话还原。普通权限无法创建封印时，应在清理前停止。备份失败或无备份会话时，不执行恢复。
3. 目录迁移：计划 → 复制 → 切换 → 收尾；再对另一 fixture 走一次回滚
4. 升级：旧版 → 新版覆盖安装 → 数据与历史保留
5. 降级：新版 → 旧版，按 `RECOVERY.md` 步骤，记录是否可读旧数据
6. 卸载 → 残留检查

每个 fixture 必须自建、可清理，且不得指向真实用户目录或系统目录。

普通用户的 NSIS 路径还可用以下矩阵脚本复验。先按本次发行附件选择模式。下面示例采用仅手动下载的 `manual`，附带签名更新清单及三份签名时将 `$updateMode` 改为 `'signed'`。先用应用产生非空 AI 设置和测试清理历史，并关闭 Remova。使用同一批附件生成的 `package-exe-reference.json` 中 `nsis.executable_sha256`。脚本断言实际 EXE 版本、候选 EXE SHA-256、安装位置、WebView2 导航是否就绪和夹具字节是否保留。

```powershell
$reference = Get-Content -Raw 'D:/acceptance/package-exe-reference.json' | ConvertFrom-Json
$tag = '<vX.Y.Z>'
$candidateVersion = $tag.Substring(1)
$updateMode = 'manual'
pwsh -NoProfile -File scripts/acceptance/run-install-matrix.ps1 `
  -PreviousInstaller D:\stable\Remova_1.6.3_x64-setup.exe -PreviousVersion 1.6.3 -UpdateMode $updateMode `
  -CandidateInstaller "D:\artifacts\Remova_${candidateVersion}_x64-setup.exe" -CandidateVersion $candidateVersion `
  -InstallDir D:\vm-fixture\Remova -CandidateExeSha256 $reference.nsis.executable_sha256 `
  -Out D:\acceptance\nsis-matrix -ConfirmReplaceInstalledApp
```

升级和重新安装候选版后，脚本会用已核对摘要的应用运行 `--check-update-channel`。它读取实际渠道、内置更新配置、权限和安装登记，随后退出，不启动界面或下载更新。默认 `-UpdateMode signed` 要求已登记的普通用户安装可更新（40）。只有明确不带更新公钥的手动发行才使用 `-UpdateMode manual`（43）。41 为便携目录不完整，42 为未登记的 MSI 副本，46 为已核实的全机 MSI，47 为已核实的便携目录，44 为已提权，45 为安装登记未确认，49 为未知状态。启动失败或返回非预期值会中止矩阵。

GitHub 托管的 Windows 打包任务使用独立临时普通账户，分别验证全新安装、从 1.6.2 手动升级、从 1.6.3 在原目录更新和其他渠道。旧包的版本、文件名、SHA-256 与 1.6.3 主程序摘要见 `Get-UpgradeSources`。目标版本必须高于所有起点。MSI 以 1.6.2、1.6.3 分别作为升级起点。两轮之间仅在临时运行器上卸载已核验的候选 MSI。第二轮完成后回退重装 1.6.3，原账户复核旧数据，再升级到候选版，由第四个普通账户检查升级结果。三次安装旧包都指定同一全机目录，升级时不传目录。

在 1.6.3 当前用户 EXE 的试验中，普通账户先确认已安装的全机版和解压到另一目录的便携版，核对 EXE、MSI、ZIP 对应的旧程序分别返回 40、46、47。EXE 使用含空格和中文的目录，候选以 `/UPDATE` 参数启动。升级后重新核对登记位置、版本、程序摘要和其他两份程序。便携 ZIP 还需逐一核对四件文件、大小限制及版本说明。未登记 MSI 副本应返回 42，移开便携标记应返回 41。

普通 CI 的无更新公钥候选预期返回 43。启用签名更新的标签任务在生成草稿前验证 EXE 原始标记、错误标记和恢复标记依次返回 40、45、40，并用同一安装包验证更新模式重装。候选 MSI 与便携版分别返回 46、47。以上试验不修改待发布包，也不能证明公开源在线更新已成功。

1.6.3 升级样本使用同一临时账户启动三份旧程序。按当前用户版、全机版、便携版分别重开候选和回退版本，在辅助功能树中核对就绪的导航按钮和恰好一条卸载复查提醒，再核对程序摘要、版本、渠道与合成提醒文件的字节。便携版手动解压到新目录，核对旧四件和同目录个人样本。回退 MSI 时卸载本次候选再装原包。界面启动和文件摘要不能证明所有旧数据可读。

正式版可见后，按实际发行模式分别执行。使用隔离快照，保留取消授权和回退失败的现场，禁止在个人日常安装上运行自动安装脚本。

- **仅手动下载**（五份附件）　核对校验和后分别运行同渠道 EXE、MSI，便携版解压到新目录并保留原目录。核对版本、原数据、个人文件及[回退](../../RECOVERY.md)结果。此模式不要求更新清单、在线安装或旧文件的自动副本。
- **签名更新**（九份附件）　从三份已校验的原版 1.6.3 发起应用内更新。记录确认和交接的包名、版本、摘要、授权结果、重开后的原目录和渠道。便携目录额外比对个人文件、`Remova-1.6.3.previous.exe` 和三个 `.1.6.3.previous` 文档副本。再按[恢复说明](../../RECOVERY.md)分别回退。

两种模式都要核对实际读取的清单、待办、设置、忽略规则、历史和备份预览。保存每次重开、升级及回退的结果。

默认夹具为当前用户的 `Remova\ai-config.json` 和公共应用数据目录下的 `Remova\history.jsonl`。非默认配置可传 `-ConfigDir`，或用 `-FixtureFiles` 指向真实的配置和数据夹具。脚本在失败时也写出 `install-matrix.json`。导出证据后回滚虚拟机快照，以恢复试验前的安装、注册表和配置。

---

## 5. 性能与容量

阈值与命令见 [性能与容量阈值](../../benchmarks/performance-thresholds.md)。在同一机器和 WebView2 环境下测试已固定的候选。冷启动样本须来自三次不同 Windows 启动会话，并观察到软件导航控件就绪。最终判定要求六项指标、匹配的候选身份及阈值摘要。

---

## 6. 结果记录字段

每条记录至少包含：

- 检查项标识（凭据绑定 / 重定向 / 授权分类 / 安装矩阵 / 性能）
- 被测产物 SHA-256
- OS 版本、令牌类型（普通/管理员）、WebView2 版本
- 前置数据与 fixture 说明
- 步骤、预期、实际
- 日志或截图路径
- 负例是否真正到达目标分支
- 执行者与日期

---

## 7. 与报告的关系

完成本套件后，把结果回填到终审报告进度表对应行，并把状态改为「已完成✅️」；未执行的项目保持「未完成」。**不要**用本套件的存在替代执行证据。
