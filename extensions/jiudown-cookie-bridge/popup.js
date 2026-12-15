const statusEl = document.getElementById("status");
const portEl = document.getElementById("port");
const tokenEl = document.getElementById("token");
const syncBtn = document.getElementById("syncBtn");
const copyBtn = document.getElementById("copyBtn");

let cachedCookies = [];

async function loadXCookies() {
  const [xCookies, twCookies] = await Promise.all([
    chrome.cookies.getAll({ domain: "x.com" }),
    chrome.cookies.getAll({ domain: "twitter.com" }),
  ]);
  const map = new Map();
  for (const c of [...twCookies, ...xCookies]) {
    const key = `${c.domain}|${c.path}|${c.name}`;
    map.set(key, c);
  }
  return Array.from(map.values());
}

function toNetscape(cookies) {
  const lines = ["# Netscape HTTP Cookie File"];
  for (const c of cookies) {
    const domain = c.domain || ".x.com";
    const includeSub = domain.startsWith(".") ? "TRUE" : "FALSE";
    const path = c.path || "/";
    const secure = c.secure ? "TRUE" : "FALSE";
    const expires = c.expirationDate ? Math.floor(c.expirationDate) : 0;
    lines.push(`${domain}\t${includeSub}\t${path}\t${secure}\t${expires}\t${c.name}\t${c.value}`);
  }
  return lines.join("\n") + "\n";
}

function toAuthHeader(cookies) {
  const auth = cookies.find((c) => c.name === "auth_token" && c.value);
  const ct0 = cookies.find((c) => c.name === "ct0" && c.value);
  const parts = [];
  if (auth) parts.push(`auth_token=${auth.value}`);
  if (ct0) parts.push(`ct0=${ct0.value}`);
  return parts.join("; ");
}

async function init() {
  try {
    cachedCookies = await loadXCookies();
    const hasAuth = cachedCookies.some((c) => c.name === "auth_token" && c.value);
    const hasCt0 = cachedCookies.some((c) => c.name === "ct0" && c.value);
    if (hasAuth) {
      statusEl.textContent = `已检测到 X 登录态（共 ${cachedCookies.length} 条 Cookie，auth_token=${hasAuth ? "有" : "无"}，ct0=${hasCt0 ? "有" : "无"}）`;
      syncBtn.disabled = false;
      copyBtn.disabled = false;
    } else {
      statusEl.textContent = "未检测到 X 登录态，请先在当前浏览器登录 x.com 后再打开此插件。";
    }
  } catch (err) {
    statusEl.textContent = `读取 Cookie 失败：${err.message || err}`;
  }
}

syncBtn.addEventListener("click", async () => {
  const port = (portEl.value || "18427").trim();
  const token = (tokenEl.value || "").trim();
  syncBtn.disabled = true;
  statusEl.textContent = `正在同步到 http://127.0.0.1:${port}/x-auth …`;
  try {
    const headers = { "Content-Type": "text/plain; charset=utf-8" };
    if (token) headers["X-JiuDown-Token"] = token;
    const resp = await fetch(`http://127.0.0.1:${port}/x-auth`, {
      method: "POST",
      headers,
      body: toNetscape(cachedCookies),
    });
    const text = await resp.text();
    if (!resp.ok) {
      throw new Error(text || `HTTP ${resp.status}`);
    }
    statusEl.textContent = "同步成功！本机 JiuDown 已保存你的 X 登录态。";
  } catch (err) {
    statusEl.textContent = `同步失败：${err.message || err}（请确认已运行 jiudown-cli x-auth --listen）`;
  } finally {
    syncBtn.disabled = false;
  }
});

copyBtn.addEventListener("click", async () => {
  const header = toAuthHeader(cachedCookies);
  if (!header) {
    statusEl.textContent = "未找到 auth_token。";
    return;
  }
  const cmd = `jiudown-cli x-auth --header "${header}"`;
  try {
    await navigator.clipboard.writeText(cmd);
    statusEl.textContent = "已复制 x-auth 命令到剪贴板，粘贴到终端或发给 Agent 即可导入。";
  } catch (err) {
    statusEl.textContent = `复制失败：${err.message || err}`;
  }
});

init();
