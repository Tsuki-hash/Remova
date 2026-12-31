### 应用内更新

从 1.6.1、1.6.2 或更早版本升级时，请先手动安装一次已校验的同渠道 1.6.3。当前用户 EXE 用原账户以普通权限运行，全机 MSI 按提示安装，便携 ZIP 完整解压到新目录。

该构建已嵌入更新公钥。以普通权限启动后，三个版本都可在 Remova 中安装后续签名更新。选择「下载并安装」并确认，Remova 会验证与你当前版本对应的更新包。

- 当前用户 EXE 在原安装目录更新。
- 全机 MSI 会更新所有用户的安装，Windows 可能要求管理员确认。
- 便携 ZIP 在当前目录更新并保留旧版副本。请保留完整的四个发行文件，更新后重新打开 `Remova.exe`。

### In-app updates

From 1.6.1, 1.6.2 or earlier, verify and install 1.6.3 manually once using the same package type. Run the per-user EXE under the original account without elevation, follow the installer for the all-users MSI, or extract the full portable ZIP to a new folder.

This build includes the update verification key. Open Remova without elevation to receive later signed updates in all three editions. Choose **Download and install** and confirm. Remova verifies the package for your edition before applying it.

- The per-user EXE updates the original installation.
- The MSI updates all users and Windows may ask for administrator approval.
- The portable ZIP updates the current folder and keeps the previous files. Keep all four distribution files together and reopen `Remova.exe` after updating.
