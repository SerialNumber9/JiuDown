const statusEl = document.getElementById("status");
const siteEl = document.getElementById("site");
const portEl = document.getElementById("port");
const tokenEl = document.getElementById("token");
const syncBtn = document.getElementById("syncBtn");

function normalizeDomain(raw) {
  let s = (raw || "").trim().toLowerCase();
  if (s.includes("://")) {
    try {
      s = new URL(s).hostname.toLowerCase();
    } catch {
      return "";
    }
  }
  s = s.replace(/^\.+|\.+$/g, "").split("/")[0];
  if (!s || !s.includes(".") || !/^[a-z0-9.-]+$/.test(s) || s.includes("..")) {
    return "";
  }
  return s;
}

function updateButtonState() {
  const site = normalizeDomain(siteEl.value);
  const port = (portEl.value || "").trim();
  const token = (tokenEl.value || "").trim();
  syncBtn.disabled = !site || !/^\d{1,5}$/.test(port) || token.length < 8;
}

siteEl.addEventListener("input", updateButtonState);
portEl.addEventListener("input", updateButtonState);
tokenEl.addEventListener("input", updateButtonState);

async function detectActiveTabSite() {
  try {
    const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
    const url = tabs && tabs[0] && tabs[0].url;
    if (url && /^https?:\/\//i.test(url)) {
      const host = normalizeDomain(url);
      if (host && host !== "127.0.0.1" && host !== "localhost") {
        siteEl.value = host;
      }
    }
  } catch {}
  updateButtonState();
}

async function readSiteCookies(domain) {
  // For x.com, keep minimal auth_token + ct0 collection
  if (domain === "x.com" || domain.endsWith(".x.com")) {
    const [auth, ct0] = await Promise.all([
      chrome.cookies.get({ url: "https://x.com", name: "auth_token" }),
      chrome.cookies.get({ url: "https://x.com", name: "ct0" }),
    ]);
    const list = [];
    if (auth && auth.value) list.push(auth);
    if (ct0 && ct0.value) list.push(ct0);
    return list;
  }
  const cookies = await chrome.cookies.getAll({ domain });
  return (cookies || []).filter((c) => c && c.name && c.value);
}

function toNetscape(cookies, fallbackDomain) {
  const lines = ["# Netscape HTTP Cookie File"];
  for (const c of cookies) {
    const domain = c.domain || `.${fallbackDomain}`;
    const includeSub = domain.startsWith(".") ? "TRUE" : "FALSE";
    const path = c.path || "/";
    const secure = c.secure ? "TRUE" : "FALSE";
    const expires = c.expirationDate ? Math.floor(c.expirationDate) : 0;
    lines.push(`${domain}\t${includeSub}\t${path}\t${secure}\t${expires}\t${c.name}\t${c.value}`);
  }
  return lines.join("\n") + "\n";
}

async function sha256Hex(text) {
  const bytes = new TextEncoder().encode(text);
  const hash = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(hash))
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}

function randomNonceHex() {
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  return Array.from(bytes)
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
}

syncBtn.addEventListener("click", async () => {
  const site = normalizeDomain(siteEl.value);
  const port = (portEl.value || "18427").trim();
  const token = (tokenEl.value || "").trim();
  if (!site) {
    statusEl.textContent = "请输入有效的目标站点域名（如 music.163.com 或 x.com）。";
    return;
  }
  if (token.length < 8) {
    statusEl.textContent = "请输入有效的一次性配对 Token。";
    return;
  }

  syncBtn.disabled = true;
  statusEl.textContent = `正在双向校验本机 JiuDown 身份（127.0.0.1:${port}）…`;
  try {
    const nonce = randomNonceHex();
    const expectedProof = await sha256Hex(`${token}:${nonce}`);
    const verifyResp = await fetch(`http://127.0.0.1:${port}/auth/verify`, {
      method: "GET",
      headers: { "X-JiuDown-Challenge": nonce },
    });
    const verifyText = await verifyResp.text();
    if (!verifyResp.ok) {
      throw new Error(verifyText || `身份校验失败（HTTP ${verifyResp.status}）`);
    }
    let verifyData;
    try {
      verifyData = JSON.parse(verifyText);
    } catch {
      throw new Error("本机身份校验响应格式异常，已中止发送凭据");
    }
    if (!verifyData || verifyData.ok !== true || verifyData.proof !== expectedProof) {
      throw new Error("本机端口身份校验不匹配（可能被其他程序占用或 Token 错误），已拒绝发送凭据");
    }

    statusEl.textContent = `身份校验通过，正在读取 ${site} 的登录 Cookie…`;
    const cookies = await readSiteCookies(site);
    if (!cookies.length) {
      statusEl.textContent = `未检测到 ${site} 的登录 Cookie，请先在当前浏览器登录该站点。`;
      return;
    }

    statusEl.textContent = `正在同步 ${site}（${cookies.length} 条）到本机 JiuDown…`;
    const resp = await fetch(`http://127.0.0.1:${port}/auth`, {
      method: "POST",
      headers: {
        "Content-Type": "text/plain; charset=utf-8",
        "X-JiuDown-Token": token,
        "X-JiuDown-Site": site,
      },
      body: toNetscape(cookies, site),
    });
    const text = await resp.text();
    if (!resp.ok) {
      throw new Error(text || `HTTP ${resp.status}`);
    }
    let data;
    try {
      data = JSON.parse(text);
    } catch {
      throw new Error("本机响应格式异常，无法确认同步结果");
    }
    if (!data || data.ok !== true) {
      throw new Error((data && data.error) || "本机未确认同步成功");
    }
    tokenEl.value = "";
    if (data.storage === "dpapi") {
      statusEl.textContent = `同步成功！已通过 Windows DPAPI 加密保存 ${data.site || site} 的登录态。`;
    } else if (data.storage === "file-0600") {
      statusEl.textContent = `同步成功！已以仅当前用户可读权限（0600）保存 ${data.site || site} 的登录态。`;
    } else {
      throw new Error(`未知存储保护类型（${String(data.storage || "unknown")}），请检查本机 JiuDown 版本`);
    }
  } catch (err) {
    statusEl.textContent = `同步失败：${err.message || err}`;
  } finally {
    updateButtonState();
  }
});

detectActiveTabSite();
