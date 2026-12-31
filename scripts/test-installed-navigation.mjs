// Observe the accessibility tree of the disposable Windows test user's Remova page.
import { readFile, stat } from "node:fs/promises";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

// A task card can have the same caption as the sidebar. Require both controls
// under one navigation landmark, even when WebView2 inserts grouping nodes.
export function hasReadyNavigation(nodes = [], requireReminder = false) {
  // The upgrade profile has one pre-existing reminder. The heading alone
  // also appears for empty and failed reads, so require the exact count.
  if (requireReminder && !nodes.some(node => !node.ignored &&
    /^(?:卸载后待复查|Uninstall follow-up)\s*·\s*1$/u.test(node.name?.value?.trim()))) return false;
  const lookup = new Map(nodes.filter(node => node.nodeId != null).map(node => [node.nodeId, node]));
  const controls = new Map();
  for (const node of nodes) {
    if (node.ignored || node.role?.value !== "button" ||
        node.properties?.some(prop => prop.name === "disabled" && prop.value?.value === true)) continue;
    let parent = lookup.get(node.parentId);
    let depth = 0;
    while (parent && parent.role?.value !== "navigation" && depth++ < lookup.size) {
      parent = lookup.get(parent.parentId);
    }
    if (parent?.role?.value !== "navigation" || parent.ignored) continue;
    const labels = controls.get(parent) ?? new Set();
    labels.add(node.name?.value);
    controls.set(parent, labels);
    if ((labels.has("卸载软件") && labels.has("全部工具")) ||
        (labels.has("Uninstall apps") && labels.has("All tools"))) return true;
  }
  return false;
}

async function hasCurrentNavigation(endpoint, requireReminder) {
  const socket = new WebSocket(endpoint);
  try {
    return await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("Accessibility request timed out")), 2000);
      socket.onopen = () => socket.send(JSON.stringify({ id: 1, method: "Accessibility.getFullAXTree" }));
      socket.onerror = () => { clearTimeout(timer); reject(new Error("Accessibility connection failed")); };
      socket.onmessage = ({ data }) => {
        const reply = JSON.parse(data);
        if (reply.id !== 1) return;
        clearTimeout(timer);
        resolve(hasReadyNavigation(reply.result?.nodes, requireReminder));
      };
    });
  } finally { socket.close(); }
}

async function observeNavigation([profile, startTime, mode]) {
  if (mode && mode !== "reminder") throw new Error("Unknown navigation check");
  const requireReminder = mode === "reminder";
  if (!profile || !startTime || !Number.isFinite(Number(startTime))) throw new Error("Expected the test user's WebView directory and launch time");
  let observed = "waiting for the test user's WebView";
  const deadline = Date.now() + 55000;
  while (Date.now() < deadline) {
    for (const folder of [join(profile, "EBWebView"), profile]) {
      try {
        const file = join(folder, "DevToolsActivePort");
        if ((await stat(file)).mtimeMs + 1000 < Number(startTime)) continue;
        const port = (await readFile(file, "utf8")).split(/\r?\n/, 1)[0].trim();
        if (!/^[1-9]\d{0,4}$/.test(port) || Number(port) > 65535) continue;
        observed = "the WebView listener is available";
        const response = await fetch("http://127.0.0.1:" + port + "/json/list", { signal: AbortSignal.timeout(1500), redirect: "error" });
        for (const page of await response.json()) {
          if (page.type !== "page" || !/^(?:https?:\/\/tauri\.localhost|tauri:\/\/localhost)(?:\/|$)/i.test(page.url)) continue;
          const endpoint = new URL(page.webSocketDebuggerUrl);
          if (endpoint.protocol !== "ws:" || endpoint.username || endpoint.password ||
              !["localhost", "127.0.0.1"].includes(endpoint.hostname) ||
              endpoint.port !== port || !endpoint.pathname.startsWith("/devtools/page/")) continue;
          endpoint.hostname = "127.0.0.1";
          observed = "the Remova document is available";
          if (await hasCurrentNavigation(endpoint, requireReminder)) {
            if (requireReminder) console.log("The application loaded one existing uninstall reminder.");
            console.log("Remova rendered its enabled Uninstall apps and All tools navigation buttons.");
            return;
          }
        }
      } catch (error) {
        if (error.code !== "ENOENT") observed = error.message;
      }
    }
    await delay(200);
  }
  throw new Error("Installed WebView did not render navigation: " + observed);
}

if (import.meta.main) await observeNavigation(process.argv.slice(2));
