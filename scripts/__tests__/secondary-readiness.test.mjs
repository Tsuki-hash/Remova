import test from "node:test";
import { existsSync, readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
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

// The local capture runner includes two secondary tabs outside the tool map.
const runner = new URL("../../docs/verify-160/desktop-ui/shots.cjs", import.meta.url);
if (existsSync(runner)) {
  test("desktop capture checks the terminal outcome on every system volume tab", async () => {
    const source = readFileSync(runner,"utf8").replaceAll("\r","");
    const start = source.indexOf("async function show(page,key,L){");
    const end = source.indexOf("\n}\n\n(async()=>",start);
    assert.ok(start>=0 && end>start);
    const labels = {navHome:"Home",navBoot:"Startup",navSpace:"Space",navMore:"More",
      moreSearchTools:"Search",diskOverviewTitle:"System drive space overview"};
    for(const key of ["diskoverview","diskcleanup","diskcomponents"]) {
      for(const status of ["pending","partial","failed","complete"]) {
        let visited;
        function target(name) {
          return {first(){return this},async click(){},async fill(){},async focus(){},async press(){},
            async getAttribute(k){return k==="aria-current"?"page":"Home"},
            async waitFor(){visited=name},getByRole:target,locator:target,getByLabel:target};
        }
        let inspected = 0;
        const inspectTool = async (_, title) => {
          assert.equal(title,labels.diskOverviewTitle);
          if(key!=="diskoverview") assert.equal(visited,"#disk-overview-panel-"+key.slice(4));
          inspected++;
          if(status!=="complete") throw Error(status);
          return "ready";
        };
        const show = runInNewContext(source.match(/^const tools=.*$/m)[0]+"\n"+source.slice(start,end+2)+"\nshow",
          {inspectTool,phase:"after",launch:"home",console:{log(){}}});
        const result = show(target("page"),key,labels);
        if(status==="complete") await result;
        else await assert.rejects(result,new RegExp(status));
        assert.equal(inspected,1);
      }
    }
  });
}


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
