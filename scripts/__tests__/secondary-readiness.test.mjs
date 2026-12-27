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

test("limited results can be usable without passing complete coverage or proving safety", async () => {
  const { assessTool } = await import("../acceptance/secondary-readiness.cjs");
  const partial = {...sample,status:"partial",incomplete:true,alerts:[expectedRefusal]};
  const result = assessTool("全局命令行工具",partial);
  assert.equal(result.usable,true);
  assert.equal(result.coverage,"partial");
  assert.equal(result.protection,"refusal-observed");
  assert.throws(()=>checkTool("全局命令行工具",partial),/partial/);
  const full = assessTool("全局命令行工具",sample);
  assert.equal(full.coverage,"complete");
  assert.equal(full.protection,"not-assessed");
  assert.equal(assessTool("全局命令行工具",{...sample,incomplete:true}).coverage,"partial");
  for(const over of [{status:"failed"},{status:"unknown"},{status:"cancelled"},{pending:true},
    {controls:false},{status:undefined},{title:"not this tool"},{alerts:[expectedRefusal,"another error"]}]){
    assert.equal(assessTool("全局命令行工具",{...partial,...over}).usable,false);
  }
});

test("the strict walk still rejects an expected partial result and a partial walk rejects unproven exclusions",async()=>{
  const {checkRestrictedTool}=await import("../acceptance/secondary-readiness.cjs");
  const name="专项缓存清理";
  const state={...sample,title:name,content:tools[name][0],status:"partial",incomplete:true};
  const expected={notice:"3 个位置无法核实，已保留。",blocked:true};
  const proof={observedNotice:expected.notice,selectable:false,writes:0,unchanged:true};
  assert.throws(()=>checkTool(name,state));
  assert.equal(checkRestrictedTool(name,state,expected,proof).protection,"verified");
  for(const missing of [{observedNotice:"other warning"},{selectable:true},{writes:1},{unchanged:false},{unchanged:undefined}]){
    assert.throws(()=>checkRestrictedTool(name,state,expected,{...proof,...missing}));
  }
  assert.throws(()=>checkRestrictedTool(name,{...state,status:"complete",incomplete:false},expected,proof));
  assert.throws(()=>checkRestrictedTool(name,{...state,alerts:["other failure"]},expected,proof));
});

test("a deadline includes the pending CLI phase and never promotes a late response",async()=>{
  const { inspectTool }=await import("../acceptance/secondary-readiness.cjs");
  let calls=0;
  const page={
    async waitForFunction(_fn,_selector,opts){
      calls++;
      assert.equal(opts.timeout,30000);
      assert.equal(typeof opts.polling,"number");
      throw Object.assign(Error("timeout"),{name:"TimeoutError"});
    },
    async evaluate(){return {pending:["inventory"],visibility:"visible",durations:{scan_cli_residue:12}};}
  };
  await assert.rejects(inspectTool(page,"全局命令行工具"),/inventory.*scan_cli_residue/);
  assert.equal(calls,1);
});

test("rejects missing warnings, collateral writes and unknown results on limited fixtures",async()=>{
  const {inspectRestrictedTool}=await import("../acceptance/secondary-readiness.cjs");
  const name="专项缓存清理";
  const expected={notice:"3 个位置无法核实，已保留。",blocked:true};
  const state={...sample,title:name,content:tools[name][0],status:"partial",incomplete:true};
  let visible=true, disposed=0;
  const page={
    waitForFunction:async()=>({jsonValue:async()=>state,dispose:async()=>{disposed++;}}),
    locator(selector){
      assert.equal(selector,"#remova-more-tool-panel");
      return {getByText(notice,options){
        assert.equal(notice,expected.notice);
        assert.equal(options.exact,true);
        return {isVisible:async()=>visible};
      }};
    }
  };
  const evidence=async()=>({selectable:false,writes:0,unchanged:true});
  assert.equal((await inspectRestrictedTool(page,name,expected,evidence)).protection,"verified");
  visible=false;
  await assert.rejects(inspectRestrictedTool(page,name,expected,evidence));
  visible=true;
  state.failedChild=true;
  await assert.rejects(inspectRestrictedTool(page,name,expected,evidence));
  assert.equal(disposed,3);
});

test("reports only current CLI stages and command durations without paths or payloads",async()=>{
  const {observeTool}=await import("../acceptance/secondary-readiness.cjs");
  const page={
    waitForFunction:async()=>({jsonValue:async()=>sample,dispose:async()=>{}}),
    evaluate:fn=>runInNewContext("("+fn.toString()+")()",{
      document:{visibilityState:"visible",querySelector:()=>({dataset:{cliPending:"residue inventory unexpected"}})},
      performance:{getEntriesByType:()=>[
        {name:"https://ipc.localhost/scan_cli_globals?detail=private",duration:37.3},
        {name:"https://ipc.localhost/manage_yarn_classic",duration:2},
        {name:"https://other.localhost/scan_cli_globals",duration:700},
        {name:"https://ipc.localhost/irrelevant",duration:8},
      ]},
    }),
  };
  const report=await observeTool(page,"全局命令行工具");
  assert.deepEqual(JSON.parse(JSON.stringify(report.diagnostics)),{
    pending:["inventory","residue"],visibility:"visible",durations:{scan_cli_globals:37,manage_yarn_classic:2}
  });
});
