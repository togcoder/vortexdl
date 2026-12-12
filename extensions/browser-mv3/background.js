// VortexDL Companion — MV3 Service Worker
// Uses `chrome.storage.session` so captured per-tab media survives Service Worker sleep,
// and syncs captured streams / downloads / Refresh Address with VortexDL Desktop (127.0.0.1:17171).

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
    let tabInfo = null;
    try {
      tabInfo = await chrome.tabs.get(details.tabId);
    } catch {
      // Tab may already be closed.
    }

    const entry = {
      url: details.url,
      mime: mime || "application/octet-stream",
      headers: reqHeaders,
      page_url: tabInfo?.url || null,
      page_title: tabInfo?.title || null,
      detectedAt: Date.now(),
    };
    await recordTabMedia(details.tabId, entry);
    void pushMediaToDesktop(details.tabId, entry);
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
      // Ignore if browser already completed tiny file.
    }
  }
});

chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  (async () => {
    if (msg?.type === "vortex_get_tab_media") {
      const map = await loadSessionMap();
      sendResponse({ ok: true, streams: map[String(msg.tabId)] || [] });
      return;
    }
    if (msg?.type === "vortex_download_media") {
      const ok = await handoffToDesktop({
        url: msg.url,
        referer: msg.referer,
        extraHeaders: msg.headers || {},
        autoStart: true,
      });
      sendResponse({ ok });
      return;
    }
    if (msg?.type === "vortex_refresh_url") {
      const ok = await refreshExpiredTask(msg.taskId, msg.freshUrl, msg.referer);
      sendResponse({ ok });
      return;
    }
    sendResponse({ ok: false });
  })();
  return true;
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

async function pushMediaToDesktop(tabId, entry) {
  try {
    await fetch(`${BRIDGE_BASE}/media/captured`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        tab_id: tabId,
        page_url: entry.page_url,
        page_title: entry.page_title,
        streams: [
          {
            url: entry.url,
            mime: entry.mime,
            headers: entry.headers || {},
            detected_at: entry.detectedAt,
          },
        ],
      }),
    });
  } catch {
    // Desktop may not be running; local session cache still keeps the stream.
  }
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

export async function refreshExpiredTask(taskId, freshUrl, referer) {
  try {
    const cookieHeader = await collectCookiesHeader(freshUrl);
    const headers = {};
    if (referer) headers.Referer = referer;
    if (cookieHeader) headers.Cookie = cookieHeader;

    const res = await fetch(`${BRIDGE_BASE}/downloads/${encodeURIComponent(taskId)}/url`, {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ url: freshUrl, headers, auto_resume: true }),
    });
    return res.ok;
  } catch {
    return false;
  }
}
