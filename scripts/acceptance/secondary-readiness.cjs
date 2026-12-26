// Standard idle fixtures in Simplified Chinese and English. A page with saved work needs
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

const english = {
  "Install tracking": ["安装追踪", "What changed during setup?"],
  "Move folders": ["目录迁移", "Check the move requirements"],
  "Tool cache cleanup": ["专项缓存清理", "Developer, browser and game caches"],
  "Installers & update caches": ["安装包与更新缓存", "Review downloads and update files"],
  "Regenerable caches": ["可再生缓存", "Clear regenerable caches"],
  "System drive space overview": ["系统盘空间体检", "Inspect system drive usage"],
  "Disk Radar": ["磁盘雷达", /^(?:Space used by .+|Explore disk usage)$/],
  "Broken install records": ["损坏的安装记录", "Check obsolete uninstall records"],
  "Orphan firewall rules": ["孤立网络规则", "Rules with missing applications"],
  "System traces & portable apps": ["系统痕迹与便携应用", "Find portable apps"],
  "Duplicate installations": ["同名安装清单", "Check apps with the same name"],
  "MSI consistency diagnostics": ["MSI 一致性诊断", "Compare installer sources"],
  "Global command-line tools": ["全局命令行工具", "Global commands and packages", "Global CLI packages"],
  "Toolchain audit": ["工具链审计", "Developer tools"],
  "Ignore rules": ["忽略规则", "Hide matches with ignore rules"],
  "Model settings": ["模型设置", "Choose a model service"],
};
const inventories = new Set(["专项缓存清理","安装包与更新缓存","系统盘空间体检","可再生缓存","磁盘雷达",
  "损坏的安装记录","孤立网络规则","系统痕迹与便携应用","同名安装清单","MSI 一致性诊断","全局命令行工具","工具链审计"]);
function spec(name) {
  const localized = english[name];
  const key = localized?.[0] ?? name;
  if (!Object.hasOwn(tools,key)) throw Error("unknown tool " + name);
  const [intro, selector, title = name] = tools[key];
  return localized ? {key, intro:localized[1], selector, title:localized[2] ?? name} : {key,intro,selector,title};
}

function checkTool(name, state) {
  const {key, intro, title} = spec(name);
  if (state.title !== title) throw Error("unexpected tool title for " + name);
  const correct = typeof intro === "string" ? state.content === intro : intro.test(state.content);
  if (state.incomplete || ((inventories.has(key) || state.status) && state.status !== "complete")) {
    throw Error("scan " + (state.status ?? "missing") + " for " + name);
  }
  if (!correct || state.pending || !state.controls) throw Error("incomplete tool content for " + name);
  if (!state.alerts.length) return "ready";
  const guard = name === key ? expectedRefusal : "Could not check Yarn backup status. Link or reparse point rejected for safety";
  if (key === "全局命令行工具" && state.alerts.length === 1 && state.alerts[0] === guard) return "protected";
  throw Error("unexpected alert for " + name);
}

function finishWalk(expected, completed) {
  if (expected.length === 0 || completed.length !== expected.length ||
      expected.some((key, i) => completed[i] !== key)) throw Error("missing or unexpected walk steps");
}

function checkFilter(mode, state) {
  if (mode === "ready" && state.state === "model" && state.input && state.disclosure && !state.setup) return;
  if (mode === "missing" && state.state === "setup" && !state.input && state.setup && !state.disclosure) return;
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
  const status = titles[0].closest("[data-scan-state]")?.dataset.scanState;
  const incomplete = [...root.querySelectorAll("[data-scan-state]")].some(
    node => visible(node) && !["complete","pending"].includes(node.dataset.scanState)
  );
  const pending = status === "pending" ||
    /加载中…|正在检查 |正在统计磁盘占用|正在核对这个目录|Loading…|Checking (?:Yarn backup status|this folder)|Measuring disk usage…/.test(root.innerText) ||
    [...root.querySelectorAll('[aria-busy="true"],progress,[role=progressbar],[title="正在统计磁盘占用…"]')].some(visible);
  const controls = [...root.querySelectorAll(selector)].some(visible);
  if (pending || (!controls && !alerts.length && !incomplete)) return false;
  return { title:heading[0].innerText.trim(), content:titles[0].innerText.trim(), controls, alerts, pending, status, incomplete };
}

async function inspectTool(page, name) {
  const snapshot = await page.waitForFunction(settled, spec(name).selector, {timeout:30000});
  try { return checkTool(name, await snapshot.jsonValue()); }
  finally { await snapshot.dispose(); }
}

async function inspectFilter(page, mode) {
  const lang = await page.locator("html").getAttribute("lang");
  const labels = {
    "zh-CN": ["仅用本地筛选", "智能筛选", "模型设置"],
    en: ["Use local filters", "Smart filter", "Model settings"],
  }[lang];
  if (!labels) throw Error("unsupported filter language " + lang);
  const [localLabel, filterLabel, settingsLabel] = labels;
  const root = page.locator(".software-filter-panel");
  await root.locator(".filter-setup, input").first().waitFor({state:"visible"});
  checkFilter(mode, {
    state:await root.getAttribute("data-filter-state"),
    input:await root.locator("input").isVisible(),
    setup:await root.locator(".filter-setup").isVisible(),
    disclosure:await root.locator(".filter-disclosure [role=status]").isVisible()
  });
  // No model request, real or simulated, is needed to test the gate.
  await root.getByRole("button",{name:localLabel,exact:true}).click();
  await root.locator(".filter-disclosure").waitFor({state:"detached"});
  await root.locator("input").waitFor();
  if (await root.getAttribute("data-filter-state") !== "local") throw Error("expected local filtering");
  if (mode === "missing") {
    await page.keyboard.press("Escape");
    await page.getByRole("button",{name:filterLabel,exact:true}).click();
    await root.getByRole("button",{name:settingsLabel,exact:true}).click();
    await page.locator(".model-settings input").first().waitFor();
  }
}

module.exports = { checkTool, checkFilter, finishWalk, tools, inspectTool, inspectFilter, expectedRefusal };
