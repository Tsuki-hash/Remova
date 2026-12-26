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

if (existsSync(file("docs/USER-GUIDE.md"))) {
  test("local handbook covers tab navigation, explicit local mode and installer-specific codes", () => {
    const text=read("docs/USER-GUIDE.md");
    assert.doesNotMatch(text,/工具箱 →|从左侧系统管理区|从左侧导航进入「孤儿残留」/);
    for (const term of ["开机启动","清理空间 → 卸载残留","卸载软件 → ••• → 软件变化","仅用本地筛选","批量操作"]) assert.ok(text.includes(term),term);
    for (const line of text.split("\n").filter(l=>/3010|1641/.test(l))) {
      assert.match(line,/Windows Installer/);
      assert.match(line,/普通厂商.*失败/);
    }
  });
}
