import test from "node:test";
import assert from "node:assert/strict";
import { checkTool, finishWalk, checkFilter, tools, expectedRefusal } from "../acceptance/secondary-readiness.cjs";

const sample = { title:"全局 CLI 包", content:"全局命令与包", controls:true, pending:false, alerts:[] };
test("a different tool or stale panel cannot satisfy a matching header", () => {
  assert.throws(()=>checkTool("全局命令行工具", {...sample,title:"模型设置"}));
  assert.throws(()=>checkTool("全局命令行工具", {...sample,content:"选择模型服务"}));
  assert.throws(()=>checkTool("全局命令行工具", {...sample,pending:true}));
  assert.throws(()=>checkTool("全局命令行工具", {...sample,controls:false}));
  assert.equal(checkTool("全局命令行工具", sample),"ready");
});
test("only the known Yarn guard can be counted as a protected refusal", () => {
  const inspect = alerts=>checkTool("全局命令行工具", {...sample,alerts});
  assert.throws(()=>inspect(["unreadable"]));
  assert.throws(()=>inspect([expectedRefusal,"unexpected"]));
  assert.throws(()=>inspect([expectedRefusal+" another failure"]));
  assert.equal(inspect([expectedRefusal]),"protected");
});
test("a skipped tool or an untested model state fails the walk", () => {
  const names=Object.keys(tools);
  assert.equal(names.length,16);
  assert.throws(()=>finishWalk(names,[]));
  assert.throws(()=>finishWalk(names,names.slice(1)));
  assert.throws(()=>finishWalk(names,[...names.slice(1),names[1]]));
  finishWalk(names,names);
  assert.throws(()=>checkFilter("missing",{input:true,setup:false}));
  assert.throws(()=>checkFilter("ready",{input:true,setup:false,disclosure:false}));
  assert.throws(()=>checkFilter(undefined,{input:true}));
  assert.throws(()=>finishWalk(["missing","ready"],["ready"]));
  checkFilter("missing",{input:false,setup:true});
  checkFilter("ready",{input:true,setup:false,disclosure:true});
});
