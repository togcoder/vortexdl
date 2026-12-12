// VortexDL Companion — MV3 Service Worker Scaffold
// Architectural notes:
// - Uses `chrome.storage.session` (learned from cat-catch) so captured per-tab media streams
//   survive MV3 Service Worker suspension (~5 min idle timeout).
// - Communicates with VortexDL Desktop via authenticated localhost bridge (AB-DM / Gopeed pattern).

const BRIDGE_BASE = "http://127.0.0.1:17171/api/v1";
const SESSION_KEY = "vortex_captured_media_by_tab";
const MAX_STREAMS_PER_TAB = 50;

const MEDIA_URL_PATTERN = /\.(m3u8|mpd|mp4|webm|m4v|mkv|mp3|aac|flac)(\?|#|$)/i;
const MEDIA_MIME_PREFIXES = [
  "video/",
  "audio/",
  "application/vnd.apple.mpegurl",
  "application/x-mpegurl",
  "application/dash+xml",
];

// In-memory request header cache keyed by requestId (best-effort within worker wake window).
const recentRequestHeaders = new Map();

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.create({
    id: "vortex-download-link",
    title: "Download with VortexDL",
    contexts: ["link", "video", "audio", "image"],
  });
});

chrome.webRequest.onSendHeaders.addListener(
  (details) => {
    if (details.tabId < 0 || !details.requestHeaders) return;
    const picked = {};
    for (const h of details.requestHeaders) {
      const name = h.name.toLowerCase();
      if (name === "referer" || name === "origin" || name === "user-agent" || name === "authorization") {
        if (h.value) picked[h.name] = h.value;
      }
    }
    recentRequestHeaders.set(details.requestId, picked);
    if (recentRequestHeaders.size > 500) {
      const oldestKey = recentRequestHeaders.keys().next().value;
      recentRequestHeaders.delete(oldestKey);
    }
  },
  { urls: ["<all_urls>"] },
  ["requestHeaders", "extraHeaders"]
);

chrome.webRequest.onHeadersReceived.addListener(
  async (details) => {
    if (details.tabId < 0 || details.statusCode < 200 || details.statusCode >= 400) return;
    const contentTypeHeader = details.responseHeaders?.find(
      (h) => h.name.toLowerCase() === "content-type"
    );
    const mime = (contentTypeHeader?.value || "").split(";")[0].trim().toLowerCase();
    const isMedia =
      MEDIA_URL_PATTERN.test(details.url) ||
      MEDIA_MIME_PREFIXES.some((prefix) => mime.startsWith(prefix));

    if (!isMedia) return;

    const reqHeaders = recentRequestHeaders.get(details.requestId) || {};
    await recordTabMedia(details.tabId, {
      url: details.url,
      mime: mime || "application/octet-stream",
      headers: reqHeaders,
      detectedAt: Date.now(),
    });
  },
  { urls: ["<all_urls>"] },
  ["responseHeaders"]
);

chrome.tabs.onRemoved.addListener(async (tabId) => {
  const data = await loadSessionMap();
  if (data[tabId]) {
    delete data[tabId];
    await chrome.storage.session.set({ [SESSION_KEY]: data });
  }
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId !== "vortex-download-link") return;
  const targetUrl = info.linkUrl || info.srcUrl;
  if (!targetUrl) return;
  await handoffToDesktop({
    url: targetUrl,
    referer: tab?.url || info.pageUrl,
    autoStart: true,
  });
});

// Intercept standard browser downloads when VortexDL desktop bridge is healthy.
chrome.downloads.onCreated.addListener(async (item) => {
  const url = item.finalUrl || item.url;
  if (!url || !/^https?:\/\//i.test(url)) return;

  const healthy = await checkDesktopHealth();
  if (!healthy) return;

  const sent = await handoffToDesktop({
    url,
    referer: item.referrer || undefined,
    filename: item.filename || undefined,
    autoStart: false,
  });
  if (sent) {
    try {
      await chrome.downloads.cancel(item.id);
    } catch {
      // Download may already be complete; ignore safely.
    }
  }
});

async function loadSessionMap() {
  const res = await chrome.storage.session.get(SESSION_KEY);
  return res[SESSION_KEY] || {};
}

async function recordTabMedia(tabId, entry) {
  const map = await loadSessionMap();
  const key = String(tabId);
  const list = map[key] || [];
  if (list.some((item) => item.url === entry.url)) return;
  list.unshift(entry);
  map[key] = list.slice(0, MAX_STREAMS_PER_TAB);
  await chrome.storage.session.set({ [SESSION_KEY]: map });
  await chrome.action.setBadgeText({ tabId, text: String(map[key].length) });
}

async function collectCookiesHeader(targetUrl) {
  try {
    const cookies = await chrome.cookies.getAll({ url: targetUrl });
    if (!cookies.length) return undefined;
    return cookies.map((c) => `${c.name}=${c.value}`).join("; ");
  } catch {
    return undefined;
  }
}

async function checkDesktopHealth() {
  try {
    const res = await fetch(`${BRIDGE_BASE}/health`, { method: "GET" });
    return res.ok;
  } catch {
    return false;
  }
}

async function handoffToDesktop({ url, referer, filename, autoStart, extraHeaders = {} }) {
  try {
    const cookieHeader = await collectCookiesHeader(url);
    const headers = { ...extraHeaders };
    if (referer) headers.Referer = referer;
    if (cookieHeader) headers.Cookie = cookieHeader;

    const res = await fetch(`${BRIDGE_BASE}/downloads`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        url,
        filename,
        headers,
        auto_start: Boolean(autoStart),
      }),
    });
    return res.ok;
  } catch {
    return false;
  }
}

// Phase 3: Refresh Address helper called when desktop asks to re-acquire an expired CDN URL.
export async function refreshExpiredTask(taskId, freshUrl, referer) {
  const cookieHeader = await collectCookiesHeader(freshUrl);
  const headers = {};
  if (referer) headers.Referer = referer;
  if (cookieHeader) headers.Cookie = cookieHeader;

  const res = await fetch(`${BRIDGE_BASE}/downloads/${encodeURIComponent(taskId)}/url`, {
    method: "PATCH",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ url: freshUrl, headers }),
  });
  return res.ok;
}
