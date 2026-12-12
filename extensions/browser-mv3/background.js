// VortexDL Companion — MV3 Service Worker
// Captured headers stay in trusted extension storage; content scripts ask this worker
// for their own tab's streams and collapsed state.

const BRIDGE_BASE = "http://127.0.0.1:17171/api/v1";
const BRIDGE_TIMEOUT_MS = 1500;
// Video hand-off may need metadata extraction on the desktop side; allow a longer budget.
const VIDEO_BRIDGE_TIMEOUT_MS = 20000;
const SESSION_KEY = "vortex_captured_media_by_tab";
const PANEL_STATE_PREFIX = "vortex_panel_collapsed_";
const MAX_STREAMS_PER_TAB = 50;
const VIDEO_FALLBACK_MESSAGE = "Bản VortexDL này chưa hỗ trợ yt-dlp — đã thêm như link thường";
const BRIDGE_ERROR = "Không kết nối được VortexDL. Hãy mở ứng dụng rồi thử lại.";

const MEDIA_URL_PATTERN = /\.(m3u8|mpd|mp4|webm|m4v|mkv|mp3|aac|flac)(\?|#|$)/i;
const MEDIA_MIME_PREFIXES = [
  "video/",
  "audio/",
  "application/vnd.apple.mpegurl",
  "application/x-mpegurl",
  "application/dash+xml",
];
const MESSAGE_TYPES = new Set([
  "vortex_get_tab_media",
  "vortex_set_panel_state",
  "vortex_download_media",
  "vortex_download_page_video",
  "vortex_get_bridge_status",
  "vortex_get_refresh_tasks",
  "vortex_refresh_url",
]);

const recentRequestHeaders = new Map();
let sessionWrites = Promise.resolve();

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.create({
    id: "vortex-download-link",
    title: "Tải bằng VortexDL / Download with VortexDL",
    contexts: ["link", "video", "audio", "image"],
  }, () => { void chrome.runtime.lastError; });
});

chrome.webRequest.onSendHeaders.addListener(
  (details) => {
    if (details.tabId < 0 || !details.requestHeaders) return;
    const picked = {};
    for (const h of details.requestHeaders) {
      const name = h.name.toLowerCase();
      if (["referer", "origin", "user-agent", "authorization"].includes(name) && h.value) {
        const canonical = { referer: "Referer", origin: "Origin", "user-agent": "User-Agent", authorization: "Authorization" };
        picked[canonical[name]] = h.value;
      }
    }
    recentRequestHeaders.set(details.requestId, picked);
    if (recentRequestHeaders.size > 500) {
      recentRequestHeaders.delete(recentRequestHeaders.keys().next().value);
    }
  },
  { urls: ["<all_urls>"] },
  ["requestHeaders", "extraHeaders"]
);

chrome.webRequest.onHeadersReceived.addListener(
  (details) => { void captureMediaResponse(details).catch(() => {}); },
  { urls: ["<all_urls>"] },
  ["responseHeaders"]
);

for (const event of [chrome.webRequest.onCompleted, chrome.webRequest.onErrorOccurred]) {
  event.addListener((details) => recentRequestHeaders.delete(details.requestId), {
    urls: ["<all_urls>"],
  });
}

chrome.tabs.onRemoved.addListener((tabId) => {
  void queueSessionWrite(async () => {
    const map = await readSessionMap();
    delete map[String(tabId)];
    await chrome.storage.session.set({ [SESSION_KEY]: map });
    await chrome.storage.session.remove(`${PANEL_STATE_PREFIX}${tabId}`);
  }).catch(() => {});
});

chrome.tabs.onUpdated.addListener((tabId, changeInfo) => {
  if (!changeInfo.url) return;
  // Do not show streams from the previous page after navigating (including SPAs).
  void queueSessionWrite(async () => {
    const map = await readSessionMap();
    delete map[String(tabId)];
    await chrome.storage.session.set({ [SESSION_KEY]: map });
    await updateMediaBadge(tabId, 0);
    notifyTabMedia(tabId, 0);
  }).catch(() => {});
});

chrome.contextMenus.onClicked.addListener((info, tab) => {
  if (info.menuItemId !== "vortex-download-link") return;
  const targetUrl = info.linkUrl || info.srcUrl;
  if (!targetUrl) return;
  void handoffToDesktop({
    url: targetUrl,
    referer: tab?.url || info.pageUrl,
    autoStart: true,
  });
});

chrome.downloads.onCreated.addListener((item) => {
  void interceptDownload(item).catch(() => {});
});

chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  if (!MESSAGE_TYPES.has(msg?.type)) return false;
  void handleMessage(msg, sender).then(
    (result) => { try { sendResponse(result); } catch { /* Caller closed. */ } },
    () => { try { sendResponse({ ok: false, error: BRIDGE_ERROR }); } catch { /* Caller closed. */ } }
  );
  return true;
});

async function handleMessage(msg, sender) {
  // A content script cannot request another tab's captured headers.
  const tabId = sender.tab?.id ?? msg.tabId;
  if (msg.type === "vortex_get_tab_media") {
    if (!Number.isInteger(tabId) || tabId < 0) return { ok: false, streams: [], error: "Không tìm thấy tab." };
    await sessionWrites;
    const map = await readSessionMap();
    const key = `${PANEL_STATE_PREFIX}${tabId}`;
    const panelState = await chrome.storage.session.get(key);
    return { ok: true, tabId, streams: map[String(tabId)] || [], collapsed: panelState[key] !== false };
  }
  if (msg.type === "vortex_set_panel_state") {
    if (!Number.isInteger(tabId) || tabId < 0 || typeof msg.collapsed !== "boolean") return { ok: false };
    await chrome.storage.session.set({ [`${PANEL_STATE_PREFIX}${tabId}`]: msg.collapsed });
    return { ok: true };
  }
  if (msg.type === "vortex_download_media") {
    return handoffToDesktop({
      url: msg.url,
      referer: sender.tab?.url || msg.referer,
      extraHeaders: msg.headers || {},
      autoStart: true,
    });
  }
  if (msg.type === "vortex_download_page_video") {
    return downloadPageVideo({
      url: msg.url,
      formatId: msg.format_id,
      extraHeaders: msg.headers || {},
    });
  }
  if (msg.type === "vortex_get_bridge_status") return getBridgeStatus();
  if (msg.type === "vortex_get_refresh_tasks") {
    const result = await bridgeRequest("/downloads");
    return {
      ok: result.ok,
      tasks: Array.isArray(result.data) ? result.data.filter((task) => task.state?.state === "needs_refresh") : [],
      ...(result.ok ? {} : { error: result.error || BRIDGE_ERROR }),
    };
  }
  if (msg.type === "vortex_refresh_url") {
    const ok = await refreshExpiredTask(msg.taskId, msg.freshUrl, sender.tab?.url || msg.referer);
    return { ok, ...(ok ? {} : { error: "Chưa gia hạn được link. Kiểm tra URL và VortexDL." }) };
  }
  return { ok: false };
}

async function captureMediaResponse(details) {
  if (details.tabId < 0 || details.statusCode < 200 || details.statusCode >= 400) return;
  const mime = (details.responseHeaders?.find((h) => h.name.toLowerCase() === "content-type")?.value || "")
    .split(";")[0].trim().toLowerCase();
  if (!MEDIA_URL_PATTERN.test(details.url) && !MEDIA_MIME_PREFIXES.some((prefix) => mime.startsWith(prefix))) return;
  const headers = recentRequestHeaders.get(details.requestId) || {};
  let tab;
  try { tab = await chrome.tabs.get(details.tabId); } catch { return; }
  const entry = {
    url: details.url,
    mime: mime || "application/octet-stream",
    headers,
    page_url: tab.url || null,
    page_title: tab.title || null,
    detectedAt: Date.now(),
  };
  const added = await recordTabMedia(details.tabId, entry);
  if (added) void pushMediaToDesktop(details.tabId, entry);
}

async function interceptDownload(item) {
  const url = item.finalUrl || item.url;
  if (!isHttpUrl(url) || !(await getBridgeStatus()).online) return;
  const sent = await handoffToDesktop({
    url,
    referer: item.referrer || undefined,
    filename: item.filename || undefined,
    autoStart: false,
  });
  if (sent.ok) {
    try { await chrome.downloads.cancel(item.id); } catch { /* Tiny file may already be complete. */ }
  }
}

function queueSessionWrite(work) {
  const result = sessionWrites.then(work);
  // Keep the queue usable after a closed tab or a storage failure.
  sessionWrites = result.catch(() => {});
  return result;
}

async function readSessionMap() {
  const res = await chrome.storage.session.get(SESSION_KEY);
  return res[SESSION_KEY] || {};
}

function recordTabMedia(tabId, entry) {
  return queueSessionWrite(async () => {
    const map = await readSessionMap();
    const key = String(tabId);
    const list = map[key] || [];
    if (list.some((item) => item.url === entry.url)) return false;
    map[key] = [entry, ...list].slice(0, MAX_STREAMS_PER_TAB);
    await chrome.storage.session.set({ [SESSION_KEY]: map });
    await updateMediaBadge(tabId, map[key].length);
    notifyTabMedia(tabId, map[key].length);
    return true;
  });
}

async function updateMediaBadge(tabId, count) {
  try {
    await chrome.action.setBadgeBackgroundColor({ tabId, color: "#0284c7" });
    await chrome.action.setBadgeText({ tabId, text: count ? String(count) : "" });
  } catch { /* Tab may already be closed. */ }
}

function notifyTabMedia(tabId, count) {
  try {
    chrome.tabs.sendMessage(tabId, { type: "vortex_media_updated", count }, () => {
      void chrome.runtime.lastError; // No content script on restricted pages, or tab just closed.
    });
  } catch { /* Extension/tab may be unloading. */ }
}

async function pushMediaToDesktop(tabId, entry) {
  await bridgeRequest("/media/captured", {
    method: "POST",
    body: JSON.stringify({
      tab_id: tabId,
      page_url: entry.page_url,
      page_title: entry.page_title,
      streams: [{ url: entry.url, mime: entry.mime, headers: entry.headers, detected_at: entry.detectedAt }],
    }),
  });
}

// The timeout covers both response headers and body reads, including a stalled body.
async function bridgeRequest(path, options = {}) {
  const { timeoutMs = BRIDGE_TIMEOUT_MS, ...init } = options;
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), timeoutMs);
  try {
    const response = await fetch(`${BRIDGE_BASE}${path}`, {
      ...init,
      headers: { "Content-Type": "application/json", ...init.headers },
      signal: controller.signal,
    });
    const text = await response.text();
    let data;
    try { data = text ? JSON.parse(text) : undefined; } catch { /* Some bridge errors are plain text. */ }
    return {
      ok: response.ok,
      status: response.status,
      data,
      ...(response.ok ? {} : { error: typeof data?.error === "string" ? data.error : BRIDGE_ERROR }),
    };
  } catch {
    return { ok: false, status: 0, error: BRIDGE_ERROR };
  } finally {
    clearTimeout(timeout);
  }
}

async function getBridgeStatus() {
  const result = await bridgeRequest("/health");
  if (!result.ok) return { online: false };
  return { online: true, version: result.data?.version, port: result.data?.port || 17171 };
}

function isHttpUrl(url) {
  try { return ["http:", "https:"].includes(new URL(url).protocol); } catch { return false; }
}

async function collectCookiesHeader(targetUrl) {
  try {
    const cookies = await chrome.cookies.getAll({ url: targetUrl });
    return cookies.length ? cookies.map((c) => `${c.name}=${c.value}`).join("; ") : undefined;
  } catch { return undefined; }
}

function replaceHeader(headers, name, value) {
  for (const key of Object.keys(headers)) {
    if (key.toLowerCase() === name.toLowerCase()) delete headers[key];
  }
  headers[name] = value;
}

async function downloadHeaders(url, referer, extraHeaders = {}) {
  const headers = {};
  const canonicalNames = { cookie: "Cookie", referer: "Referer", origin: "Origin", "user-agent": "User-Agent", authorization: "Authorization" };
  for (const [name, value] of Object.entries(extraHeaders)) {
    if (typeof value === "string") headers[canonicalNames[name.toLowerCase()] || name] = value;
  }
  if (referer && isHttpUrl(referer)) replaceHeader(headers, "Referer", referer);
  const cookie = await collectCookiesHeader(url);
  if (cookie) replaceHeader(headers, "Cookie", cookie);
  return headers;
}

async function handoffToDesktop({ url, referer, filename, autoStart, extraHeaders = {} }) {
  if (!isHttpUrl(url)) return { ok: false, error: "Chỉ hỗ trợ URL http/https." };
  const headers = await downloadHeaders(url, referer, extraHeaders);
  const result = await bridgeRequest("/downloads", {
    method: "POST",
    body: JSON.stringify({ url, filename, headers, auto_start: Boolean(autoStart) }),
  });
  return { ok: result.ok, ...(result.ok ? {} : { error: result.error }) };
}

async function downloadPageVideo({ url, formatId, extraHeaders }) {
  if (!isHttpUrl(url)) return { ok: false, error: "Hãy mở một trang video http/https." };
  const headers = await downloadHeaders(url, url, extraHeaders);
  // The desktop answers this endpoint immediately (metadata is enriched by its worker),
  // but give it a wider budget than the 1.5 s health/intake calls.
  const result = await bridgeRequest("/video/download", {
    timeoutMs: VIDEO_BRIDGE_TIMEOUT_MS,
    method: "POST",
    body: JSON.stringify({ url, format_id: formatId, headers, auto_start: true }),
  });
  if (result.ok) return { ok: true, fallback: false, message: "Đã gửi video sang VortexDL." };
  // Only an endpoint that does not exist on the desktop app justifies the link fallback.
  // For timeouts/server errors a fallback would enqueue the HTML page (and possibly create
  // a duplicate), so report the real problem instead.
  const endpointMissing = result.status === 404 || result.status === 405;
  if (!endpointMissing) {
    return {
      ok: false,
      fallback: false,
      error: result.error || "VortexDL không phản hồi. Hãy kiểm tra ứng dụng đang chạy rồi thử lại.",
    };
  }
  const fallback = await handoffToDesktop({ url, referer: url, extraHeaders: headers, autoStart: true });
  return fallback.ok
    ? { ok: true, fallback: true, message: VIDEO_FALLBACK_MESSAGE }
    : { ok: false, fallback: true, error: fallback.error || BRIDGE_ERROR };
}

export async function refreshExpiredTask(taskId, freshUrl, referer) {
  if (!taskId || !isHttpUrl(freshUrl)) return false;
  const headers = await downloadHeaders(freshUrl, referer);
  const result = await bridgeRequest(`/downloads/${encodeURIComponent(taskId)}/url`, {
    method: "PATCH",
    body: JSON.stringify({ url: freshUrl, headers, auto_resume: true }),
  });
  return result.ok;
}
