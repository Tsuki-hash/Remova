import test from "node:test";
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";
import { inspectFilter, checkTool, finishWalk, checkFilter, tools, expectedRefusal } from "../acceptance/secondary-readiness.cjs";

const sample = { status:"complete", title:"全局 CLI 包", content:"全局命令与包", controls:true, pending:false, alerts:[] };
test("a different tool or stale panel cannot satisfy a matching header", () => {
  assert.throws(()=>checkTool("全局命令行工具", {...sample,title:"模型设置"}));
  assert.throws(()=>checkTool("全局命令行工具", {...sample,content:"选择模型服务"}));
  assert.throws(()=>checkTool("全局命令行工具", {...sample,pending:true}));
  assert.throws(()=>checkTool("全局命令行工具", {...sample,controls:false}));
  assert.equal(checkTool("全局命令行工具", sample),"ready");
});


test("only complete scans can pass, including a known refusal on a separate query", () => {
  for(const status of ["failed","partial","cancelled","unknown","pending",undefined]){
    for (const alerts of [[],[expectedRefusal]]) {
      assert.throws(() => checkTool("全局命令行工具", {...sample,status,alerts}));
    }
  }
  assert.throws(()=>checkTool("全局命令行工具",{...sample,incomplete:true}));
  assert.equal(checkTool("全局命令行工具",sample),"ready");
  assert.throws(()=>checkFilter("missing",{input:false,setup:true,disclosure:true}));
  assert.throws(()=>checkFilter("missing",{input:false,setup:true,disclosure:false,state:"error"}));
});

for(const lang of ["en","zh-CN"]) for(const mode of ["missing","ready"]) {
  test("walks exact " + lang + " filter controls for " + mode, async () => {
    const dict = readFileSync(new URL("../../src/i18n/" + lang.slice(0,2) + ".ts",import.meta.url),"utf8");
    const label = key => dict.match(new RegExp("    " + key + ': "([^"]+)"'))[1];
    const actions = [];
    let state = mode === "ready" ? "model" : "setup";
    const root = {
      first:()=>root, waitFor:async()=>{},
      getAttribute:async key => key === "lang" ? lang : state,
      locator:selector=>({...root,isVisible:async()=>selector==="input"?state==="model"||state==="local":
        selector===".filter-setup"?state==="setup":state==="model"}),
      getByRole:(role,options)=>({click:async()=>{
        assert.equal(role,"button");assert.equal(options.exact,true);
        const next = ["filterLocal","smartFilter","aiSettings"][actions.length];
        assert.equal(options.name,label(next));
        actions.push(next);state=actions.length===1?"local":"setup";
      }}),
    };
    await inspectFilter({...root,keyboard:{press:async key=>assert.equal(key,"Escape")}},mode);
    assert.deepEqual(actions,mode==="ready"?["filterLocal"]:["filterLocal","smartFilter","aiSettings"]);
  });
}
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
  checkFilter("missing",{input:false,setup:true,disclosure:false,state:"setup"});
  checkFilter("ready",{input:true,setup:false,disclosure:true,state:"model"});
});
