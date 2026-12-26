import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";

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

test("software comparison points to the submenu in both guides", () => {
  const cn=read("README.md"),en=read("README.en.md");
  assert.doesNotMatch(cn,/软件 → 软件变化/);
  assert.ok(cn.match(/卸载软件 → ••• → 软件变化/g)?.length >= 2);
  assert.ok(en.match(/Uninstall apps → ••• → Software changes/g)?.length >= 2);
  assert.match(cn,/仅用本地筛选/);
  assert.match(en,/Use local filters/);
});

test("the current changelog names the actual navigation in both languages", () => {
  const version = JSON.parse(read("package.json")).version;
  const current = read("CHANGELOG.md").split("## [" + version + "]")[1]?.split("\n## ")[0];
  assert.ok(current);
  for (const path of ["清理空间 → 卸载残留", "Free up space → Leftovers", "全部工具 → 修复安装", "All tools → Repair installs"]) {
    assert.ok(current.includes(path), path);
  }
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
  for (const tool of ["还原备份", "全局 CLI 包", "修复安装"]) {
    assert.ok(emergency.split("\n").some(line=>line.includes("1.5.3") && line.includes("工具箱") && line.includes(tool)),tool);
  }
  for (const name of ["Restore backup", "Global CLI packages", "Repair installs"]) assert.ok(emergency.includes(name),name);
  const followup=guide.split("## 7. ")[1];
  for (const name of ["1.5.3", "软件 → 卸载后待复查", "Software → Uninstall follow-up", "操作记录 → 待处理事项", "Activity → Pending tasks", "请勿通过删除保护记录跳过重启"]) assert.ok(followup.includes(name),name);
});

if (existsSync(file("docs/USER-GUIDE.md"))) {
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
