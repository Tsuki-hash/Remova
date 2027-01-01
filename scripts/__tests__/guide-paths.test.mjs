import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync, readdirSync } from "node:fs";

const file = name => new URL("../../" + name, import.meta.url);
const read = name => readFileSync(file(name), "utf8");

test("preservation steps are executable before and after the navigation change", () => {
  const text=read("RECOVERY.md");
  for (const step of ["目录迁移","还原备份"]) {
    assert.ok(text.split("\n").some(line => line.includes("1.5.3") && line.includes("工具箱") && line.includes(step)));
  }
  assert.match(text,/清理空间 → 目录迁移/);
  assert.match(text,/操作记录 → 还原备份/);
});

for (const [suffix, download, features, menu, local] of [
  [".md", "下载安装", "功能一览", "卸载软件 → ••• → 软件变化", "仅用本地筛选"],
  [".en.md", "Download", "Features", "Uninstall apps → ••• → Software changes", "Use local filters"],
]) {
  const name = "README" + suffix;
  test(name + " introduces the product and keeps software comparison in Features", () => {
    const text = read(name).replaceAll("\r\n", "\n");
    const sections = text.split(/^## /m);
    assert.match(sections[0], /Windows/);
    assert.equal(sections[1]?.split("\n")[0], download);
    assert.ok(sections[1].includes("https://github.com/Tsuki-hash/Remova/releases/latest"));
    assert.doesNotMatch(text, /开发中的界面|features in development|^## (?:软件变化|Software changes)/im);
    const overview = sections.find(section => section.startsWith(features + "\n"));
    assert.ok(overview?.includes(menu));
    assert.equal(text.split(menu).length - 1, 1);
    assert.ok(text.includes(local));
    const guide = "USAGE" + suffix;
    assert.ok(text.includes("](./" + guide + ")"));
    const instructions = read(guide);
    assert.ok(instructions.includes(menu));
    assert.doesNotMatch(text + instructions, /软件 → 软件变化/);
  });
}

test("1.6.1 release notes name the actual navigation in both languages", () => {
  const current = read("CHANGELOG.md").split("## [1.6.1]")[1]?.split("\n## ")[0];
  assert.ok(current);
  for (const path of ["清理空间 → 卸载残留", "Free up space → Leftovers", "全部工具 → 修复安装", "All tools → Repair installs"]) {
    assert.ok(current.includes(path), path);
  }
  assert.match(current,/全部工具 → 系统.*损坏的安装记录.*MSI 一致性诊断/);
  assert.match(current,/All tools → System.*Broken install records.*MSI consistency diagnostics/);
  assert.match(current,/重启保护.*异常.*全部工具 → 修复安装/);
  assert.match(current,/restart protection.*All tools → Repair installs/i);
  assert.doesNotMatch(current, /「孤儿残留」|\*\*Orphans\*\*|Toolbox rechecks|工具箱会重新读取/);
});

test("model privacy guidance distinguishes local selection and unsaved credential edits", () => {
  const section = read("CONFIGURATION.md").split("## 2.")[0];
  for (const phrase of ["仅用本地筛选", "本次打开", "最多 40", "保存成功", "取消", "保存失败"]) {
    assert.ok(section.includes(phrase), phrase);
  }
  assert.doesNotMatch(section, /开启后，每次提交|旧 Key 已被清除/);
});

test("exception handling includes the navigation available on each side of a rollback", () => {
  const guide=read("RECOVERY.md");
  const emergency=guide.split("## 5. ")[1].split("## 6. ")[0];
  for (const tool of ["还原备份", "全局命令行工具", "修复安装"]) {
    assert.ok(emergency.split("\n").some(line=>line.includes("1.5.3") && line.includes("工具箱") && line.includes(tool)),tool);
  }
  for (const name of ["Restore backup", "Global command-line tools", "Repair installs"]) assert.ok(emergency.includes(name),name);
  assert.match(emergency, /1\.5\.3 工具箱 → 全局命令行工具（Toolbox → Global command-line tools）/);
  const followup=guide.split("## 7. ")[1];
  for (const name of ["1.5.3", "软件 → 卸载后待复查", "Software → Uninstall follow-up", "操作记录 → 待处理事项", "Activity → Pending tasks", "请勿通过删除保护记录跳过重启"]) assert.ok(followup.includes(name),name);
});

if (existsSync(file("docs/USER-GUIDE.md"))) {
  test("the selection guide distinguishes blocked items and review modes", () => {
    const text = read("docs/USER-GUIDE.md");
    assert.doesNotMatch(text, /默认勾选统一为/);
    assert.match(text, /普通分析.*低风险.*范围/);
    assert.match(text, /强制清理.*复扫.*卸载后.*不预选/);
  });
  test("timeout guidance separates single operations from the batch summary",()=>{
    const line=read("docs/USER-GUIDE.md").split("\n").find(s=>s.includes("等待 5 分钟"));
    assert.match(line,/单项.*本次.*结果/);
    assert.match(line,/批量.*批次汇总/);
    assert.match(line,/不要重复卸载/);
    assert.match(line,/退出 Remova.*核对 Windows 登记/);
  });
  test("local handbook covers tab navigation, explicit local mode and installer-specific codes", () => {
    const text=read("docs/USER-GUIDE.md");
    const appearance=text.split("## 10. ")[1].split(/\r?\n---\r?\n/)[0];
    assert.doesNotMatch(appearance,/顶栏主题按钮|工具栏语言按钮/);
    assert.match(appearance,/侧栏/);
    assert.match(appearance,/设置与帮助 → 通用/);
    assert.doesNotMatch(text,/工具箱 →|从左侧系统管理区|从左侧导航进入「孤儿残留」/);
    for (const term of ["开机启动","清理空间 → 卸载残留","卸载软件 → ••• → 软件变化","仅用本地筛选","批量操作"]) assert.ok(text.includes(term),term);
    for (const line of text.split("\n").filter(l=>/3010|1641/.test(l))) {
      assert.match(line,/Windows Installer/);
      assert.match(line,/普通厂商.*失败/);
    }
  });
}

test("restart recovery keeps earlier fixed archive names distinct from current behavior",()=>{
  const text=read("RECOVERY.md").split("### 5.8 ")[1].split("## 6. ")[0];
  const older=text.split("\n").find(line=>line.includes("1.5.3")&&line.includes(".corrupt"));
  assert.ok(older?.includes("同名")&&older.includes("人工")&&older.includes("1 MiB"));
  assert.ok(text.includes("1.6.0")&&text.includes("独占重读")&&text.includes("`.1`"));
});

test("privacy and restart recovery distinguish independent requests and oversized records", () => {
  const privacy=read("CONFIGURATION.md").split("## 2.")[0];
  assert.ok(!privacy.includes("完全不发送任何请求"));
  for (const word of ["模型请求","启动","GitHub Releases","手动下载"]) assert.ok(privacy.includes(word),word);
  for (const guide of ["RECOVERY.md","docs/USER-GUIDE.md"]) {
    if (!existsSync(file(guide))) continue;
    const limit=read(guide).split("\n").find(line=>line.includes("1 MiB")&&line.includes("重启")&&line.includes("人工"));
    assert.ok(limit?.includes("保留"),guide);
  }
});

test("1.6.1 release notes distinguish suggested cleanup items from explicit selection", () => {
  const current = read("CHANGELOG.md").split("## [1.6.1]")[1]?.split("\n## ")[0];
  assert.ok(current);
  assert.doesNotMatch(current, /缓存和残留需主动选择|Start cache and leftover selection empty/i);
  for (const wording of [
    /普通分析.*卸载后.*预选.*低风险/, /强制清理.*复扫.*专项缓存.*空选/,
    /regular analysis.*after uninstall.*preselect.*low-risk/i,
    /direct cleanup.*report rescans.*cache cleanup.*no selection/i,
  ]) assert.ok(wording.test(current), String(wording));
});

if (existsSync(file("docs/ARCHITECTURE.md"))) {
  for (const type of ["ScanResult", "CleanupItem"]) {
    test("the cleanup data flow lists native " + type + " fields", () => {
      const doc = read("docs/ARCHITECTURE.md").split("## 4. ")[1];
      const source = read("src-tauri/src/scanner/mod.rs");
      const fields = source.match(new RegExp("struct " + type + " \\{([\\s\\S]*?)\\n\\}"))?.[1];
      const contract = doc.match(new RegExp("\\n" + type + " \\{([\\s\\S]*?)\\n\\}"))?.[1];
      assert.ok(fields && contract, type);
      assert.deepEqual([...contract.matchAll(/^\s*(\w+)\??:/gm)].map(m=>m[1]).sort(),
        [...fields.matchAll(/^\s*pub (\w+):/gm)].map(m=>m[1]).sort());
    });
  }
  test("the guide describes the actual analysis and preview dispatch", () => {
    const doc = read("docs/ARCHITECTURE.md");
    const scanner = read("src-tauri/src/scanner/mod.rs");
    const source = read("src-tauri/src/lib.rs");
    const operation = source.match(/scanner::(analyze_\w+)\(/)[1];
    const args = scanner.match(new RegExp("fn " + operation + "\\(([\\s\\S]+?)\\)"))[1];
    const signature = [...args.matchAll(/(\w+):\s/g)].map(m=>m[1]).join(", ");
    assert.ok(doc.includes("scanner::" + operation + "(" + signature + ")"));
    for (const name of ["run_cleanup_dry_run", "run_cleanup_dry_for_app_snapshot"]) {
      assert.ok(source.includes(name) && doc.includes(name));
    }
    const flow = doc.split("### 4.2 ")[1].split("### 4.3 ")[0];
    for (const field of ["scanId", "uninstallReview", "scope_blocked", "keepReport", "fromUninstall", "force"]) {
      assert.ok(flow.includes(field), field);
    }
  });
  // Only the simple, explicitly enumerated return shapes in the command table.
  // A rename or custom serializer needs a corresponding contract check here.
  for (const [label, module, type = label, count = 1] of [
    ["InstalledAppsSnapshot", "apps"],
    ["SizeEstimate", "lib", "SizeEstimate", 2],
    ["work", "scan_task", "WorkProgress"],
    ["BackupSession", "restore", "SessionInfo"],
    ["DiskInfo", "lib"],
    ["ManageItem", "manage"],
    ["TriageScanResult", "triage"],
    ["DirChildrenResult", "diskradar"],
  ]) {
    test("the command table describes the returned fields of " + label, () => {
      const section = read("docs/ARCHITECTURE.md").split("## 3. ")[1].split("## 4. ")[0];
      const shape = new RegExp("\\b" + label + "[\x60: ]*\\{([^}]+)\\}", "g");
      const entries = [...section.matchAll(shape)];
      assert.equal(entries.length, count);
      const source = read("src-tauri/src/" + module + ".rs");
      const body = source.match(new RegExp("struct " + type + "\\s*\\{([\\s\\S]*?)\\n\\}"))?.[1];
      assert.ok(body, type);
      assert.doesNotMatch(body, /serde\([^)]*(?:rename|flatten)/);
      const fields = [...body.matchAll(/^\s*(?:pub(?:\([^)]*\))?\s+)?(\w+)\s*:/gm)].map(m => m[1]).sort();
      assert.ok(fields.length);
      for (const [, entry] of entries) {
        assert.deepEqual(entry.split(",").map(name => name.trim().replace(/\?$/, "")).sort(), fields);
      }
    });
  }
  test("the local command table tracks registered handlers and their execution model", () => {
    const handlers = read("src-tauri/src/lib.rs").match(/tauri::generate_handler!\[([\s\S]+?)\]/)[1]
      .split(",").map(path => path.trim().split("::").at(-1)).filter(Boolean);
    const declared = new Map();
    for (const path of readdirSync(file("src-tauri/src"), { recursive: true })) {
      if (!path.endsWith(".rs")) continue;
      const source = read("src-tauri/src/" + path);
      for (const [, mode, name] of source.matchAll(/#\[tauri::command[^\]]*\]\s*(?:pub(?:\([^)]*\))?\s+)?(async\s+)?fn\s+(\w+)\s*\(/g)) {
        declared.set(name, mode ? "async" : "sync");
      }
    }
    const documented = new Map();
    const section = read("docs/ARCHITECTURE.md").split("## 3. ")[1].split("## 4. ")[0];
    for (const row of section.split("\n").filter(line => line.startsWith("| `"))) {
      const [, names, mode] = row.split("|");
      const modes = mode.trim().split(/\s*\/\s*/).filter(part => part === "sync" || part === "async");
      for (const [index, [, name]] of [...names.matchAll(/`(\w+)`/g)].entries()) {
        assert.ok(!documented.has(name), name);
        documented.set(name, modes.length === 1 ? modes[0] : modes[index]);
      }
    }
    assert.deepEqual([...documented.keys()].sort(), handlers.sort());
    assert.deepEqual(handlers.filter(name => declared.get(name) !== documented.get(name)), []);
  });
}


test("1.6.1 guides identify both save paths, optional backup and read-only diagnostics",()=>{
  const notes=read("CHANGELOG.md").split("## [1.6.1]")[1]?.split("\n## ")[0];
  assert.ok(notes);
  for(const [suffix,terms] of [
    [".md",["先导出配置","单独取回文件","只清缓存","核对占用","核对原记录","对比目标"]],
    [".en.md",["Export settings first","Retrieve a file","Clear cache only","Check disk usage","Review original record","Compare targets"]],
  ]){
    const guide=read("USAGE"+suffix);
    const intro=read("README"+suffix);
    for(const term of terms)assert.ok(guide.includes(term),term);
    for(const name of ["VS Code","Notepad++","Google Chrome"]){
      assert.ok(guide.includes(name)&&intro.includes(name)&&notes.includes(name),name);
    }
    for(const name of ["keybindings.json","shortcuts.xml","SHA256SUMS.txt","MSI","ZIP"]){
      assert.ok(guide.includes(name),name);
    }
  }
  assert.match(read("USAGE.md"),/只清缓存.*默认不选.*备份/);
  assert.match(read("USAGE.en.md"),/Clear cache only.*no caches selected.*backup/i);
  assert.match(read("CONFIGURATION.md"),/副本.*七天/);
  assert.match(read("RECOVERY.md"),/1\.6\.1 与 1\.6\.0/);
  if(existsSync(file("docs/USER-GUIDE.md")))assert.match(read("docs/USER-GUIDE.md"),/1\.6\.1.*取回/);
});

test("update guides distinguish a disabled install button from a busy task", () => {
  const zh = read("USAGE.md");
  const en = read("USAGE.en.md");
  assert.match(zh, /版本.*变化.*焦点.*「检查更新」/);
  assert.match(en, /version.*changes.*focus.*\*\*Check for updates\*\*/i);
  assert.match(zh, /「下载并安装」已禁用.*焦点.*「去下载」/);
  assert.match(zh, /仍可用.*焦点.*「下载并安装」/);
  assert.match(en, /\*\*Download and install\*\* is disabled.*focus.*\*\*Download\*\*/i);
  assert.match(en, /remains enabled.*focus.*\*\*Download and install\*\*/i);
});

test("upgrade guides explain the one-time manual upgrade to the fixed version", () => {
  assert.match(read("README.md"), /1\.6\.2.*1\.6\.3.*手动安装一次/);
  assert.match(read("README.en.md"), /1\.6\.2.*1\.6\.3.*install the EXE once/i);
  assert.match(read("USAGE.md"), /1\.6\.0.*1\.6\.1.*1\.6\.2.*手动下载 1\.6\.3/);
  assert.match(read("USAGE.en.md"), /1\.6\.0.*1\.6\.1.*1\.6\.2.*Download the matching 1\.6\.3 EXE/i);
});

test("both guides distinguish a pending exit from a lost observer",()=>{
  const zh=read("USAGE.md"),en=read("USAGE.en.md");
  assert.match(zh,/无法继续观察.*手动核对.*重复卸载.*暂停清理/);
  assert.match(en,/cannot monitor.*manually.*again.*cleanup.*paused/i);
  assert.match(zh,/等待结果/);
  assert.match(en,/leave Remova open/i);
});

test("uninstall guides explain when to rescan and how to review a receipt",()=>{
  for(const path of ["USAGE.md","docs/USER-GUIDE.md"]){
    if(path.startsWith("docs/")&&!existsSync(file(path)))continue;
    const guide=read(path);
    assert.match(guide,/勾选.*成功.*重启.*回执.*自动.*扫描/);
    assert.match(guide,/取消勾选.*本次会话的卸载复查.*重新扫描该应用.*手动勾选/);
  }
  const en=read("USAGE.en.md");
  assert.match(en,/selected.*success.*restart.*receipt.*automatic/i);
  assert.match(en,/unchecked.*Rescan this app.*select.*manually/i);
});

test("current transition and migration actions match the published channels and UI",()=>{
  const configuration=read("CONFIGURATION.md").split("\n").find(line=>line.includes("**版本检查**"));
  assert.match(configuration,/1\.6\.1.*1\.6\.2.*手动.*1\.6\.3/);
  assert.match(configuration,/MSI.*便携.*手动/);
  const recovery=read("RECOVERY.md");
  for (const section of ["复制中断后","旧版在其他本地文件系统","即使目标目录为空"]) {
    const text=recovery.split("\n").find(line=>line.includes(section));
    assert.match(text,/操作提醒/);
  }
  assert.match(recovery,/1\.6\.0 打开「操作记录 → 待处理事项」/);
  const label=read("src/i18n/en.ts").match(/pendingReviewDismiss: "([^"]+)"/)[1];
  assert.ok(read("USAGE.en.md").includes("**"+label+"**"));
});

test("launch record instructions accept omission and require a matching pair when provided",()=>{
  const local=read(".github/LOCAL_RELEASE.md");
  assert.match(local,/launch records are optional/i);
  assert.match(local,/both records/i);
  assert.doesNotMatch(local,/until both launch records/i);
  assert.match(read("scripts/release-approval.ps1"),/if \(\$verified\.Count -ne 0\)/);
});

test("manual update links and read-only approval verification are documented", () => {
  assert.match(read("USAGE.en.md"), /installer directly.*release page.*SHA256SUMS\.txt/i);
  assert.match(read("USAGE.md"), /直接下载.*发布页.*SHA256SUMS\.txt/);
  const notes = read(".github/RELEASE_SIGNING.md").split("### Correcting published notes")[1];
  assert.match(notes, /-ApprovalJson \$approval -PublicKeyPem \$publicKey/);
  assert.match(notes, /Assert-CorrectedNotes \$before \$current \$publication \$tag \$commit \$currentCommit \$payload.assets/);
  assert.doesNotMatch(notes.split("```powershell")[1].split("```")[0], /-PrivateKeyPath|workflow run|--method/);
});

test("recovery keeps migration reminder metadata separate from copy receipts", () => {
  const list = read("RECOVERY.md").split("## 4.")[1].split("## 5.")[0];
  for(const folder of ["migration-reminders","migration-copies"]) {
    assert.ok(list.includes("%LOCALAPPDATA%\\Remova\\"+folder+"\\"));
  }
});
test("release dates agree with the published record", () => {
  const published = read("RELEASE-STATUS.md").match(/## 1\.6\.2 \(published ([\d-]+)\)/)[1];
  assert.ok(read("CHANGELOG.md").includes("## [1.6.2] - "+published));
});

test("partial cache CSV and package reference sources are documented", () => {
  for (const name of ["USAGE.md","USAGE.en.md","RECOVERY.md","CONFIGURATION.md"]) {
    const body=read(name);
    for (const field of ["cache_members_removed","cache_failure"]) assert.ok(body.includes(field), name+" "+field);
  }
  const signing=read(".github/RELEASE_SIGNING.md");
  assert.match(signing,/channel-hashes\.json/);
  assert.ok(read(".github/workflows/release.yml").includes("channel-hashes.json"));
});

test("upgrade instructions distinguish manual packages from signed in-app updates", () => {
  const matrix = read("scripts/acceptance/README.md");
  assert.match(matrix, /-UpdateMode \$updateMode/);
  assert.match(matrix, /手动下载[^\n]+新目录[^\n]+回退/);
  assert.match(matrix, /签名更新[^\n]+\.previous\.exe/);
  const signing = read(".github/RELEASE_SIGNING.md");
  assert.match(signing, /1\.6\.3[\s\S]+fourth standard account/i);
  assert.doesNotMatch(read(".github/WINGET.md"), /updates remain limited to eligible NSIS/i);
  assert.match(read(".github/WINGET.md"), /1\.6\.3[\s\S]*MSI[\s\S]*portable/);
});

test("backup search guides describe lowercase matching in both languages", () => {
  assert.match(read("USAGE.md"), /转为小写.*星号/);
  assert.match(read("USAGE.en.md"), /lowercase.*asterisk/i);
});

test("the restart guides explain when reminders can be saved and how to proceed without one", () => {
  for (const file of ["USAGE.md", "CONFIGURATION.md"]) {
    assert.match(read(file), /系统.*msiexec.*3010.*1641.*尝试.*厂商.*没有提醒.*软件列表.*普通残留扫描/);
  }
  assert.match(read("USAGE.en.md"), /system.*msiexec.*3010.*1641.*tries.*vendor.*no reminder.*app list.*general scan/);
});

test("both reminder guides put the recheck before locating the original folder", () => {
  assert.match(read("USAGE.en.md"), /Uninstall follow-up.*Activity.*Operation reminders.*Check again.*Check original folder/);
  assert.match(read("USAGE.md"), /卸载后待复查.*操作记录 → 操作提醒.*重新检查.*复查原安装目录/);
});

test("the MSI checklist distinguishes rollback from the two starting versions", () => {
  const matrix = read("scripts/acceptance/README.md");
  assert.match(matrix, /1\.6\.2.*1\.6\.3.*回退重装.*第四个.*升级/);
});
