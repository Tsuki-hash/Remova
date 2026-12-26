// Standard, idle Simplified Chinese fixture. A page with saved work needs
// its own expectations instead of being silently counted as an idle pass.
const expectedRefusal = "无法检查 Yarn 备份状态。 出于安全考虑，已拒绝链接或重解析点";
const tools = {
  "安装追踪": ["这次安装改了什么？", ".monitor-trial"],
  "目录迁移": ["检查迁移条件", ".move-fields input"],
  "专项缓存清理": ["开发、浏览器与游戏", ".scope-results .tool-page-actions > span"],
  "安装包与更新缓存": ["检查下载和更新文件", ".scope-results .tool-page-actions > span"],
  "可再生缓存": ["清空可再生缓存", ".tool-page-actions button:enabled"],
  "系统盘空间体检": ["查看系统盘占用", "[role=tab]"],
  "磁盘雷达": [/^查看(?:目录| .+ 的)占用$/, ".tool-page-actions button:enabled"],
  "损坏的安装记录": ["检查失效的卸载信息", ".remova-tool-empty, .tool-results"],
  "孤立网络规则": ["找不到原程序的规则", ".remova-tool-empty, input[type=checkbox]"],
  "系统痕迹与便携应用": ["查找独立程序", ".tool-page-actions button:enabled"],
  "同名安装清单": ["核对同名安装", ".tool-page-actions button:enabled"],
  "MSI 一致性诊断": ["安装来源核对", ".tool-page-actions button:enabled"],
  "全局命令行工具": ["全局命令与包", ".cli-manager, .remova-tool-empty", "全局 CLI 包"],
  "工具链审计": ["开发环境", ".tool-page-actions button:enabled"],
  "忽略规则": ["忽略后会隐藏匹配项", "input, .remova-tool-empty"],
  "模型设置": ["选择模型服务", ".model-settings input"],
};

function checkTool(name, state) {
  const [intro, , title = name] = tools[name];
  if (state.title !== title) throw Error("unexpected tool title for " + name);
  const correct = typeof intro === "string" ? state.content === intro : intro.test(state.content);
  if (!correct || state.pending || !state.controls) throw Error("incomplete tool content for " + name);
  if (!state.alerts.length) return "ready";
  if (name === "全局命令行工具" && state.alerts.length === 1 && state.alerts[0] === expectedRefusal) return "protected";
  throw Error("unexpected alert for " + name);
}

function finishWalk(expected, completed) {
  if (expected.length === 0 || completed.length !== expected.length ||
      expected.some((key, i) => completed[i] !== key)) throw Error("missing or unexpected walk steps");
}

function checkFilter(mode, state) {
  if (mode === "ready" && state.input && state.disclosure && !state.setup) return;
  if (mode === "missing" && !state.input && state.setup) return;
  throw Error("unexpected model fixture state");
}

// Executed in the page. Use only the requested panel and visible alerts.
// Returning false keeps the wait pending while the scan is in progress.
function settled(selector) {
  const visible = node => node.getClientRects().length && getComputedStyle(node).visibility !== "hidden";
  const root = document.querySelector("#remova-more-tool-panel");
  const heading = [...document.querySelectorAll(".shell-child-title .remova-tool-title")].filter(visible);
  if (!root || heading.length !== 1) return false;
  const titles = [...root.querySelectorAll(".task-intro h3")].filter(visible);
  if (titles.length !== 1) return false;
  const alerts = [...document.querySelectorAll('[role="alert"]')].filter(visible)
    .map(node => node.innerText.trim().replace(/\s+/g, " "));
  const pending = /加载中…|正在检查 |正在统计磁盘占用|正在核对这个目录/.test(root.innerText) ||
    [...root.querySelectorAll('[aria-busy="true"],[role=progressbar],[title="正在统计磁盘占用…"]')].some(visible);
  const controls = [...root.querySelectorAll(selector)].some(visible);
  if (pending || (!controls && !alerts.length)) return false;
  return { title:heading[0].innerText.trim(), content:titles[0].innerText.trim(), controls, alerts, pending };
}

async function inspectTool(page, name) {
  const snapshot = await page.waitForFunction(settled, tools[name][1], {timeout:30000});
  try { return checkTool(name, await snapshot.jsonValue()); }
  finally { await snapshot.dispose(); }
}

async function inspectFilter(page, mode) {
  const root = page.locator(".software-filter-panel");
  await root.locator(".filter-setup, input").first().waitFor({state:"visible"});
  checkFilter(mode, {
    input:await root.locator("input").isVisible(),
    setup:await root.locator(".filter-setup").isVisible(),
    disclosure:await root.locator(".filter-disclosure [role=status]").isVisible()
  });
  // No model request, real or simulated, is needed to test the gate.
  if (mode === "missing") {
    const local = root.getByRole("button",{name:"仅用本地筛选",exact:true});
    await local.click();
    await root.locator("input").waitFor();
    await page.keyboard.press("Escape");
    await page.getByRole("button",{name:"智能筛选",exact:true}).click();
    await root.getByRole("button",{name:"模型设置",exact:true}).click();
    await page.locator(".model-settings input").first().waitFor();
  } else {
    await root.getByRole("button",{name:"仅用本地筛选",exact:true}).click();
    await root.locator(".filter-disclosure").waitFor({state:"detached"});
    await root.locator("input").waitFor();
  }
}

module.exports = { checkTool, checkFilter, finishWalk, tools, inspectTool, inspectFilter, expectedRefusal };
