// No dependencies, browser, network, or running desktop required.
import assert from "node:assert/strict";
import { readFile, access } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";
import vm from "node:vm";

const root = fileURLToPath(new URL("../", import.meta.url));
const source = Object.fromEntries(await Promise.all(
  ["background.js", "content.js", "content.css", "popup.js", "popup.html", "manifest.json"]
    .map(async (name) => [name, await readFile(path.join(root, name), "utf8")])
));
const plain = (value) => JSON.parse(JSON.stringify(value));
const tick = () => new Promise((resolve) => setImmediate(resolve));
let passed = 0;
const pass = (message) => { passed += 1; console.log(`PASS ${message}`); };

const manifest = JSON.parse(source["manifest.json"]);
assert.equal(manifest.version, "0.2.0");
const references = new Set([
  manifest.background.service_worker,
  manifest.action.default_popup,
  ...Object.values(manifest.icons),
  ...Object.values(manifest.action.default_icon),
  ...manifest.content_scripts.flatMap((script) => [...script.js, ...script.css]),
  ...manifest.web_accessible_resources.flatMap((resource) => resource.resources),
  ...Array.from(source["popup.html"].matchAll(/(?:src|href)=["']([^"']+)["']/g), (match) => match[1]),
]);
for (const file of references) await access(path.join(root, file));
assert.deepEqual(manifest.content_scripts[0].matches, ["http://*/*", "https://*/*"]);
assert.equal(manifest.content_scripts[0].all_frames, false);
assert.equal(manifest.content_scripts[0].run_at, "document_idle");
assert.ok(!manifest.permissions.includes("scripting"));
pass(`manifest 0.2.0: ${references.size} referenced files exist; top frame/document_idle`);

for (const size of [16, 32, 48, 128]) {
  const png = await readFile(path.join(root, `icons/${size}.png`));
  assert.equal(png.subarray(0, 8).toString("hex"), "89504e470d0a1a0a");
  assert.equal(png.subarray(12, 16).toString("ascii"), "IHDR");
  assert.equal(png.readUInt32BE(16), size);
  assert.equal(png.readUInt32BE(20), size);
  console.log(`PNG icons/${size}.png: 89 50 4E 47 0D 0A 1A 0A; ${size}x${size}`);
}
pass("PNG signatures and dimensions: 16, 32, 48, 128");

const scriptTags = [...source["popup.html"].matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script\s*>/gi)];
assert.equal(scriptTags.length, 1);
assert.ok(scriptTags.every((match) => /\bsrc=["'][^"']+["']/.test(match[1]) && !match[2].trim()));
assert.ok(!/\bon\w+\s*=/i.test(source["popup.html"]));
assert.ok(/attachShadow\(/.test(source["content.js"]));
assert.ok(/shadow\.append\(style, shell\)/.test(source["content.js"]));
assert.ok(/:host/.test(source["content.css"]));
pass("popup CSP: external script only, no inline event handlers; content uses Shadow DOM");

const requestBlock = source["background.js"].match(/const MESSAGE_TYPES = new Set\(\[([\s\S]*?)\]\)/)[1];
const received = new Set(Array.from(requestBlock.matchAll(/"(vortex_\w+)"/g), (match) => match[1]));
const sentTypes = (text) => [...new Set(Array.from(text.matchAll(/type:\s*"(vortex_\w+)"/g), (match) => match[1]))].sort();
for (const name of ["content.js", "popup.js"]) {
  const sent = sentTypes(source[name]);
  for (const type of sent) assert.ok(received.has(type), `${name}: ${type} has no background handler`);
  console.log(`MESSAGES ${name} -> background: ${sent.join(", ")}`);
}
for (const type of received) {
  assert.ok(source["content.js"].includes(`"${type}"`) || source["popup.js"].includes(`"${type}"`), `Unused request ${type}`);
  assert.ok(source["background.js"].includes(`msg.type === "${type}"`), `Missing implementation ${type}`);
}
assert.deepEqual(sentTypes(source["background.js"]), ["vortex_media_updated"]);
assert.ok(source["content.js"].includes('message?.type === "vortex_media_updated"'));
assert.equal((source["background.js"].match(/\bfetch\(/g) || []).length, 1);
assert.ok(!/\bfetch\(/.test(source["popup.js"]));
pass(`message contract: ${received.size} requests matched; vortex_media_updated received by content`);

function event() {
  return { listeners: [], addListener(listener) { this.listeners.push(listener); } };
}
const session = {};
const requests = [];
const notifications = [];
const badges = [];
const cancelled = [];
const reply = (status, data) => ({ ok: status >= 200 && status < 300, status, text: async () => JSON.stringify(data) });
let route = () => reply(200, {});
const chromeMock = {
  runtime: { onInstalled: event(), onMessage: event(), lastError: undefined },
  storage: { session: {
    async get(key) { await Promise.resolve(); return { [key]: session[key] == null ? undefined : plain(session[key]) }; },
    async set(data) { Object.assign(session, plain(data)); },
    async remove(key) { delete session[key]; },
  } },
  tabs: {
    onRemoved: event(), onUpdated: event(),
    async get(id) { return { id, url: "https://example.com/watch", title: "Trang video thử" }; },
    sendMessage(tabId, message, callback) { notifications.push({ tabId, ...plain(message) }); callback(); },
  },
  webRequest: { onSendHeaders: event(), onHeadersReceived: event(), onCompleted: event(), onErrorOccurred: event() },
  contextMenus: { onClicked: event(), create(_options, callback) { callback(); } },
  downloads: { onCreated: event(), async cancel(id) { cancelled.push(id); } },
  cookies: { async getAll() { return [{ name: "sid", value: "test-cookie" }]; } },
  action: {
    async setBadgeBackgroundColor() {},
    async setBadgeText(badge) { badges.push(plain(badge)); },
  },
};
const context = vm.createContext({
  chrome: chromeMock, URL, AbortController, setTimeout, clearTimeout, console,
  fetch: async (url, options) => {
    const request = { url, path: new URL(url).pathname, options, body: options.body ? JSON.parse(options.body) : undefined };
    requests.push(request);
    return route(request);
  },
});
vm.runInContext(source["background.js"].replace("export async function refreshExpiredTask", "async function refreshExpiredTask"), context, { filename: "background.js" });
function request(type, payload = {}, sender = {}) {
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error(`Message did not answer: ${type}`)), 4000);
    const handled = chromeMock.runtime.onMessage.listeners[0]({ type, ...payload }, sender, (result) => {
      clearTimeout(timeout);
      resolve(plain(result));
    });
    assert.equal(handled, true);
  });
}

route = () => reply(200, { version: "0.2.test", port: 17171, status: "ok" });
assert.deepEqual(await request("vortex_get_bridge_status"), { online: true, version: "0.2.test", port: 17171 });
pass("bridge health returns online/version/port");

requests.length = 0;
route = () => reply(201, { id: "video-task" });
const videoUrl = "https://www.youtube.com/watch?v=test";
assert.deepEqual(await request("vortex_download_page_video", {
  url: videoUrl, pageTitle: "Video thử", format_id: "best", headers: { "user-agent": "BrowserTest", authorization: "Bearer test" },
}), { ok: true, fallback: false, message: "Đã gửi video sang VortexDL." });
assert.equal(requests.length, 1);
assert.equal(requests[0].path, "/api/v1/video/download");
assert.deepEqual(requests[0].body, {
  url: videoUrl, format_id: "best", headers: { "User-Agent": "BrowserTest", Authorization: "Bearer test", Referer: videoUrl, Cookie: "sid=test-cookie" }, auto_start: true,
});
pass("video endpoint success preserves format_id, Cookie, Referer, User-Agent, Authorization");

// Only a desktop that lacks the endpoint (404/405) justifies the /downloads fallback:
// a 500 or timeout must be reported, otherwise the HTML page would be queued twice.
for (const status of [404, 405]) {
  requests.length = 0;
  route = (req) => reply(req.path.endsWith("/video/download") ? status : 202, {});
  const result = await request("vortex_download_page_video", { url: videoUrl });
  assert.equal(result.ok, true);
  assert.equal(result.fallback, true);
  assert.equal(result.message, "Bản VortexDL này chưa hỗ trợ yt-dlp — đã thêm như link thường");
  assert.deepEqual(requests.map((req) => req.path), ["/api/v1/video/download", "/api/v1/downloads"]);
  assert.equal(requests[1].body.auto_start, true);
  assert.equal(requests[1].body.headers.Cookie, "sid=test-cookie");
}
pass("video 404/405 falls back to /downloads (202 accepted) with Vietnamese notice");

for (const status of [500, 503]) {
  requests.length = 0;
  route = (req) => reply(req.path.endsWith("/video/download") ? status : 202, {});
  const result = await request("vortex_download_page_video", { url: videoUrl });
  assert.equal(result.ok, false);
  assert.equal(result.fallback, false);
  assert.deepEqual(requests.map((req) => req.path), ["/api/v1/video/download"]);
}
pass("video 500/503 reports the real bridge error without queueing the page as a link");

requests.length = 0;
assert.equal((await request("vortex_download_media", { url: "javascript:alert(1)" })).ok, false);
assert.equal(requests.length, 0);
route = () => reply(503, {});
assert.equal((await request("vortex_download_page_video", { url: videoUrl })).ok, false);
pass("invalid URLs and offline fallback report failure");

let aborted = false;
route = ({ options }) => new Promise((_resolve, reject) => options.signal.addEventListener("abort", () => {
  aborted = true; reject(new Error("aborted"));
}, { once: true }));
let started = Date.now();
assert.deepEqual(await request("vortex_get_bridge_status"), { online: false });
let elapsed = Date.now() - started;
assert.ok(aborted && elapsed >= 1400 && elapsed < 3000, `timeout elapsed=${elapsed}`);
console.log(`TIMEOUT stalled fetch: ${elapsed} ms; AbortController aborted`);
route = ({ options }) => ({ ok: true, status: 200, text: () => new Promise((_resolve, reject) => {
  options.signal.addEventListener("abort", () => reject(new Error("body aborted")), { once: true });
}) });
started = Date.now();
assert.deepEqual(await request("vortex_get_bridge_status"), { online: false });
elapsed = Date.now() - started;
assert.ok(elapsed >= 1400 && elapsed < 3000, `body timeout elapsed=${elapsed}`);
console.log(`TIMEOUT stalled body: ${elapsed} ms; AbortController aborted`);
pass("1500 ms timeout covers fetch and body, returns offline without hanging");

route = () => reply(200, {});
const entries = ["one", "two"].map((name) => ({ url: `https://cdn.example.com/${name}.m3u8`, mime: "application/x-mpegurl", headers: {} }));
await Promise.all(entries.map((entry) => context.recordTabMedia(7, entry)));
await context.recordTabMedia(7, entries[0]);
const media = await request("vortex_get_tab_media", { tabId: 999 }, { tab: { id: 7 } });
assert.equal(media.tabId, 7);
assert.equal(media.streams.length, 2);
assert.equal(media.collapsed, true);
assert.equal(notifications.length, 2);
assert.deepEqual(notifications.at(-1), { tabId: 7, type: "vortex_media_updated", count: 2 });
assert.deepEqual(badges.at(-1), { tabId: 7, text: "2" });
await request("vortex_set_panel_state", { collapsed: false, tabId: 999 }, { tab: { id: 7 } });
assert.equal((await request("vortex_get_tab_media", { tabId: 7 })).collapsed, false);
assert.equal(session.vortex_panel_collapsed_999, undefined);
pass("concurrent media writes keep both URLs; dedupe, badge, sender tab isolation, collapsed session state");

const requestHeadersEvent = chromeMock.webRequest.onSendHeaders.listeners[0];
requestHeadersEvent({ tabId: 8, requestId: "r1", requestHeaders: [{ name: "user-agent", value: "CapturedAgent" }, { name: "referer", value: "https://example.com/watch" }] });
await context.captureMediaResponse({ tabId: 8, requestId: "r1", statusCode: 200, url: "https://cdn.example.com/file.mp4", responseHeaders: [{ name: "Content-Type", value: "video/mp4; charset=utf-8" }] });
const captured = await request("vortex_get_tab_media", { tabId: 8 });
assert.equal(captured.streams[0].headers["User-Agent"], "CapturedAgent");
assert.equal(captured.streams[0].headers.Referer, "https://example.com/watch");
assert.equal(captured.streams[0].mime, "video/mp4");
pass("sniffer retains canonical captured headers and video MIME");

requests.length = 0;
route = (req) => reply(200, req.path.endsWith("/downloads") ? [
  { id: "expired", state: { state: "needs_refresh", reason: "HTTP 403" } },
  { id: "active", state: { state: "downloading" } },
] : {});
assert.deepEqual((await request("vortex_get_refresh_tasks")).tasks.map((task) => task.id), ["expired"]);
assert.equal((await request("vortex_refresh_url", { taskId: "task/a", freshUrl: "https://cdn.example.com/new.mp4", referer: "https://example.com/watch" })).ok, true);
const patch = requests.at(-1);
assert.equal(patch.path, "/api/v1/downloads/task%2Fa/url");
assert.equal(patch.options.method, "PATCH");
assert.equal(patch.body.auto_resume, true);
assert.equal(patch.body.headers.Cookie, "sid=test-cookie");
assert.equal(patch.body.headers.Referer, "https://example.com/watch");
pass("NeedsRefresh object state filter; URL refresh PATCH auto_resume with cookies/referer");

route = (req) => reply(req.path.endsWith("/health") ? 200 : 503, {});
await context.interceptDownload({ id: 41, url: "https://cdn.example.com/file.zip" });
assert.equal(cancelled.length, 0);
route = () => reply(201, {});
await context.interceptDownload({ id: 42, url: "https://cdn.example.com/file.zip" });
assert.deepEqual(cancelled, [42]);
assert.equal(requests.at(-1).body.auto_start, false);
pass("download interception only cancels browser download after bridge accepts it");

chromeMock.tabs.onUpdated.listeners[0](7, { url: "https://example.com/next" });
await vm.runInContext("sessionWrites", context);
assert.equal((await request("vortex_get_tab_media", { tabId: 7 })).streams.length, 0);
assert.equal((await request("vortex_get_tab_media", { tabId: 7 })).collapsed, false);
chromeMock.tabs.onRemoved.listeners[0](7);
await vm.runInContext("sessionWrites", context);
assert.equal(session.vortex_panel_collapsed_7, undefined);
pass("navigation clears stale streams; closing tab removes collapsed state");

// Minimal DOM: enough to execute the actual popup/content scripts and click controls.
class Element {
  constructor(tag = "div") {
    this.tagName = tag.toUpperCase(); this.children = []; this.attributes = {}; this.events = {};
    this.className = ""; this._text = ""; this.hidden = false; this.disabled = false; this.value = ""; this.dataset = {};
    this.style = { setProperty: (name, value) => { this.attributes[`style:${name}`] = value; } };
    const classes = () => new Set(this.className.split(/\s+/).filter(Boolean));
    this.classList = {
      toggle: (name, force) => { const names = classes(); const add = force ?? !names.has(name); if (add) names.add(name); else names.delete(name); this.className = [...names].join(" "); },
      add: (name) => this.classList.toggle(name, true), remove: (name) => this.classList.toggle(name, false),
    };
  }
  set textContent(value) { this._text = String(value); this.children = []; }
  get textContent() { return this._text + this.children.map((child) => child.textContent).join(""); }
  get isConnected() { return this.connected || Boolean(this.parentNode?.isConnected); }
  append(...children) { children.forEach((child) => this.appendChild(child)); }
  appendChild(child) { child.parentNode = this; this.children.push(child); return child; }
  remove() { this.parentNode.children = this.parentNode.children.filter((child) => child !== this); this.parentNode = null; }
  setAttribute(name, value) { this.attributes[name] = String(value); }
  getAttribute(name) { return this.attributes[name]; }
  addEventListener(name, listener) { (this.events[name] ||= []).push(listener); }
  fire(name, detail = {}) { for (const listener of this.events[name] || []) listener({ target: this, currentTarget: this, ...detail }); }
  attachShadow() { this.shadowRoot = new Element("shadow-root"); this.shadowRoot.parentNode = this; return this.shadowRoot; }
  closest(selector) { return selector === "button" && this.tagName === "BUTTON" ? this : null; }
  setPointerCapture() {}
  getBoundingClientRect() { return { width: 360, height: 460 }; }
}
function find(rootElement, className) {
  if (rootElement.className.split(/\s+/).includes(className)) return rootElement;
  for (const child of [...rootElement.children, ...(rootElement.shadowRoot ? [rootElement.shadowRoot] : [])]) {
    const found = find(child, className); if (found) return found;
  }
}
const uiTimeout = (fn, ms) => setTimeout(fn, ms === 5000 ? ms : 1);
const uiMessages = [];
const uiStreams = [{ url: "https://cdn.example.com/ui.mp4", mime: "video/mp4", headers: { "User-Agent": "UITest" } }];
const uiReply = (message) => {
  uiMessages.push(plain(message));
  if (message.type === "vortex_get_tab_media") return { ok: true, streams: uiStreams, collapsed: true };
  if (message.type === "vortex_get_bridge_status") return { online: true, version: "ui-test", port: 17171 };
  if (message.type === "vortex_get_refresh_tasks") return { ok: true, tasks: [{ id: "expired-ui", filename: "Video thử.mp4", state: { state: "needs_refresh" } }] };
  if (message.type === "vortex_download_page_video") return { ok: true, fallback: true, message: "Bản VortexDL này chưa hỗ trợ yt-dlp — đã thêm như link thường" };
  return { ok: true };
};
const uiChrome = {
  runtime: { id: "test-extension", lastError: undefined, onMessage: event(), getURL: (name) => `chrome-extension://test/${name}`,
    sendMessage(message, callback) { queueMicrotask(() => callback(uiReply(message))); },
  },
  tabs: { async query() { return [{ id: 9, title: "Trang thử tiếng Việt", url: "https://example.com/watch" }]; } },
};
const elements = Object.fromEntries([...source["popup.html"].matchAll(/id="([^"]+)"/g)].map((match) => [match[1], new Element()]));
const popupDocument = { getElementById: (id) => elements[id], createElement: (tag) => new Element(tag) };
vm.runInNewContext(source["popup.js"], { chrome: uiChrome, document: popupDocument, URL, setTimeout: uiTimeout, clearTimeout }, { filename: "popup.js" });
await tick(); await tick();
assert.equal(elements["page-title"].textContent, "Trang thử tiếng Việt");
assert.equal(elements["bridge-badge"].className, "badge online");
assert.equal(elements["media-count"].textContent, "1");
elements["page-video"].fire("click");
await tick();
assert.ok(elements["status-message"].textContent.includes("chưa hỗ trợ yt-dlp"));
assert.ok(uiMessages.some((message) => message.type === "vortex_download_page_video" && message.pageTitle === "Trang thử tiếng Việt"));
elements["refresh-media"].fire("click"); await tick();
assert.ok(uiMessages.filter((message) => message.type === "vortex_get_tab_media").length >= 2);
const refreshRow = elements["refresh-list"].children[0].children[1];
refreshRow.children[0].value = "https://cdn.example.com/new.mp4";
refreshRow.children[1].fire("click"); await tick();
assert.ok(uiMessages.some((message) => message.type === "vortex_refresh_url" && message.taskId === "expired-ui"));
pass("popup executes in mock DOM: page title, health, streams, video fallback, media refresh, URL refresh");

const docRoot = new Element("html"); docRoot.connected = true;
const contentDocument = new Element("document");
contentDocument.documentElement = docRoot;
contentDocument.title = "Trang video nội dung";
contentDocument.createElement = (tag) => new Element(tag);
contentDocument.getElementById = () => null;
contentDocument.querySelectorAll = () => [];
const contentWindow = new Element("window"); contentWindow.top = contentWindow;
const local = {};
const contentChrome = {
  ...uiChrome,
  runtime: { ...uiChrome.runtime, onMessage: event() },
  storage: { local: {
    get(key, callback) { queueMicrotask(() => callback({ [key]: local[key] })); },
    set(values, callback) { Object.assign(local, plain(values)); callback(); },
  } },
};
const contentLocation = { hostname: "example.com", href: "https://example.com/watch" };
vm.runInNewContext(source["content.js"], {
  chrome: contentChrome, document: contentDocument, window: contentWindow, location: contentLocation,
  innerWidth: 1280, innerHeight: 900, URL, AbortController, setTimeout: uiTimeout, clearTimeout,
  MutationObserver: class { observe() {} disconnect() {} },
  fetch: async () => ({ ok: true, text: async () => source["content.css"] }),
}, { filename: "content.js" });
await tick(); await tick();
const host = docRoot.children[0];
assert.ok(host.shadowRoot);
assert.equal(host.hidden, false);
const launcher = find(host, "vortex-launcher");
assert.equal(find(host, "vortex-panel").hidden, true);
launcher.fire("click"); await tick();
assert.equal(find(host, "vortex-panel").hidden, false);
assert.ok(uiMessages.some((message) => message.type === "vortex_set_panel_state" && message.collapsed === false));
find(host, "vortex-meta").children[1].fire("click"); await tick();
assert.ok(uiMessages.some((message) => message.type === "vortex_download_media" && message.referer === contentLocation.href && message.headers["User-Agent"] === "UITest"));
contentLocation.hostname = "www.youtube.com";
contentDocument.fire("play");
await new Promise((resolve) => setTimeout(resolve, 10));
assert.equal(find(host, "vortex-video").hidden, false);
find(host, "vortex-video").fire("click"); await tick();
assert.ok(find(host, "vortex-status").textContent.includes("chưa hỗ trợ yt-dlp"));
launcher.fire("pointerdown", { button: 0, pointerId: 1, clientX: 100, clientY: 100 });
contentWindow.fire("pointermove", { pointerId: 1, clientX: 80, clientY: 80 });
contentWindow.fire("pointerup", { pointerId: 1 });
assert.ok(Number.isFinite(local.vortex_panel_position.right));
assert.equal(host.attributes["style:--vortex-right"], `${local.vortex_panel_position.right}px`);
assert.equal(host.attributes["style:--vortex-bottom"], `${local.vortex_panel_position.bottom}px`);
assert.match(source["content.css"], /right:\s*var\(--vortex-right,\s*20px\)\s*!important/);
assert.match(source["content.css"], /bottom:\s*var\(--vortex-bottom,\s*20px\)\s*!important/);
uiStreams.push({ url: "https://cdn.example.com/two.webm", mime: "video/webm", headers: {} });
contentChrome.runtime.onMessage.listeners[0]({ type: "vortex_media_updated", count: 2 });
await new Promise((resolve) => setTimeout(resolve, 10));
assert.equal(find(host, "vortex-badge").textContent, "2");
const beforeBatch = uiMessages.filter((message) => message.type === "vortex_download_media").length;
find(host, "vortex-toolbar").children[1].fire("click");
find(host, "vortex-toolbar").children[1].fire("click");
await tick();
assert.equal(uiMessages.filter((message) => message.type === "vortex_download_media").length - beforeBatch, 2);
pass("content executes in mock DOM: Shadow DOM, collapse, headers, video, drag, live update, download-all without duplicate batch");

contentChrome.runtime.sendMessage = () => { throw new Error("Extension context invalidated."); };
find(host, "vortex-meta").children[1].fire("click"); await tick();
assert.ok(find(host, "vortex-status").textContent.includes("tải lại trang"));
Object.defineProperty(contentChrome.runtime, "lastError", {
  configurable: true,
  get() { throw new Error("Extension context invalidated before callback."); },
});
contentChrome.storage.local.set = (_values, callback) => queueMicrotask(callback);
launcher.fire("pointerdown", { button: 0, pointerId: 2, clientX: 100, clientY: 100 });
contentWindow.fire("pointermove", { pointerId: 2, clientX: 50, clientY: 50 });
contentWindow.fire("pointerup", { pointerId: 2 });
await tick();
pass("content catches synchronous runtime invalidation and an asynchronous callback with invalidated lastError getter");

console.log(`SMOKE OK: ${passed} checks passed`);
