// Bridge requests are made by background.js, where every fetch has a 1500 ms timeout.
function sendMessage(payload) {
  return new Promise((resolve) => {
    let finished = false;
    const finish = (response) => {
      if (finished) return;
      finished = true;
      clearTimeout(timeout);
      resolve(response);
    };
    const timeout = setTimeout(() => finish({ ok: false, error: "Extension chưa phản hồi. Hãy thử lại." }), 5000);
    try {
      chrome.runtime.sendMessage(payload, (response) => {
        try {
          const error = chrome.runtime.lastError;
          finish(error ? { ok: false, error: "Không liên lạc được với extension. Hãy mở lại popup." } : (response || { ok: false }));
        } catch {
          finish({ ok: false, error: "Extension đã tải lại. Hãy mở lại popup." });
        }
      });
    } catch {
      finish({ ok: false, error: "Extension đã tải lại. Hãy mở lại popup." });
    }
  });
}

function isHttpUrl(url) {
  try { return ["http:", "https:"].includes(new URL(url).protocol); } catch { return false; }
}

const make = (tag, className, text) => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text != null) element.textContent = text;
  return element;
};

function showStatus(message, error = false) {
  const status = document.getElementById("status-message");
  status.textContent = message;
  status.classList.toggle("hidden", !message);
  status.classList.toggle("error", error);
}

async function runAction(button, payload, label) {
  button.disabled = true;
  button.textContent = "Đang gửi...";
  const result = await sendMessage(payload);
  button.textContent = result.ok ? "Đã gửi!" : "Thử lại";
  showStatus(result.message || result.error || (result.ok ? "Đã gửi sang VortexDL." : "Không gửi được. Hãy mở VortexDL rồi thử lại."), !result.ok);
  setTimeout(() => {
    button.disabled = false;
    button.textContent = label;
  }, 1500);
  return result;
}

async function init() {
  const badge = document.getElementById("bridge-badge");
  const quickUrl = document.getElementById("quick-url");
  const quickSend = document.getElementById("quick-send");
  const pageTitle = document.getElementById("page-title");
  const pageVideo = document.getElementById("page-video");
  const refreshMediaButton = document.getElementById("refresh-media");
  let tab;
  try { [tab] = await chrome.tabs.query({ active: true, currentWindow: true }); } catch { /* Tab may have closed. */ }
  pageTitle.textContent = tab?.title || tab?.url || "Không tìm thấy tab đang mở";
  pageTitle.title = tab?.url || "";
  pageVideo.disabled = !isHttpUrl(tab?.url);
  if (isHttpUrl(tab?.url)) quickUrl.value = tab.url;

  const quickDownload = () => {
    const url = quickUrl.value.trim();
    if (!isHttpUrl(url)) { showStatus("Hãy nhập một URL http/https hợp lệ.", true); return; }
    if (!quickSend.disabled) void runAction(quickSend, {
      type: "vortex_download_media", url, referer: tab?.url,
    }, "Tải");
  };
  quickSend.addEventListener("click", quickDownload);
  quickUrl.addEventListener("keydown", (event) => { if (event.key === "Enter") quickDownload(); });
  pageVideo.addEventListener("click", () => {
    void runAction(pageVideo, {
      type: "vortex_download_page_video", url: tab?.url, pageTitle: tab?.title || "",
    }, "Tải video trang này");
  });
  refreshMediaButton.addEventListener("click", () => { void loadMedia(tab, refreshMediaButton); });

  const [health] = await Promise.all([
    sendMessage({ type: "vortex_get_bridge_status" }),
    loadMedia(tab, refreshMediaButton),
  ]);
  badge.textContent = health.online ? "Đã kết nối Desktop" : "Desktop chưa chạy";
  badge.className = `badge ${health.online ? "online" : "offline"}`;
  if (health.online) {
    badge.title = `VortexDL ${health.version || ""} · 127.0.0.1:${health.port || 17171}`;
    await loadRefreshTasks(tab);
  }
}

async function loadMedia(tab, refreshButton) {
  const mediaList = document.getElementById("media-list");
  const mediaCount = document.getElementById("media-count");
  if (tab?.id == null) {
    mediaList.textContent = "Không tìm thấy tab đang mở.";
    return;
  }
  refreshButton.disabled = true;
  const result = await sendMessage({ type: "vortex_get_tab_media", tabId: tab.id });
  refreshButton.disabled = false;
  const streams = Array.isArray(result.streams) ? result.streams : [];
  mediaCount.textContent = String(streams.length);
  mediaList.textContent = "";
  mediaList.classList.toggle("empty", streams.length === 0);
  if (!streams.length) {
    mediaList.textContent = result.ok ? "Chưa phát hiện luồng media. Hãy phát video rồi bấm Làm mới." : (result.error || "Chưa đọc được danh sách media.");
  }
  for (const stream of streams) {
    const item = make("div", "item");
    const url = make("div", "item-url", stream.url);
    url.title = stream.url;
    const meta = make("div", "item-meta");
    const button = make("button", "btn primary", "Tải về");
    button.type = "button";
    button.addEventListener("click", () => {
      void runAction(button, {
        type: "vortex_download_media", url: stream.url, referer: tab.url, headers: stream.headers || {},
      }, "Tải về");
    });
    meta.append(make("span", "mime", stream.mime || "application/octet-stream"), button);
    item.append(url, meta);
    mediaList.appendChild(item);
  }
}

async function loadRefreshTasks(tab) {
  const section = document.getElementById("refresh-section");
  const list = document.getElementById("refresh-list");
  const result = await sendMessage({ type: "vortex_get_refresh_tasks" });
  if (!result.ok) { showStatus(result.error || "Chưa đọc được danh sách link hết hạn.", true); return; }
  const tasks = Array.isArray(result.tasks) ? result.tasks.filter((task) => task.state?.state === "needs_refresh") : [];
  section.classList.toggle("hidden", tasks.length === 0);
  list.textContent = "";
  for (const task of tasks) {
    const box = make("div", "item");
    const title = make("div", "item-title", task.filename || task.url || task.id);
    const row = make("div", "row");
    const input = make("input", "input");
    input.type = "url";
    input.placeholder = "Dán URL mới cho file này...";
    input.setAttribute("aria-label", `URL mới cho ${task.filename || task.id}`);
    const button = make("button", "btn warn", "Gia hạn");
    button.type = "button";
    button.addEventListener("click", () => {
      const freshUrl = input.value.trim();
      if (!isHttpUrl(freshUrl)) { showStatus("Hãy nhập URL http/https mới cho file này.", true); return; }
      void runAction(button, {
        type: "vortex_refresh_url", taskId: task.id, freshUrl, referer: tab?.url,
      }, "Gia hạn").then((response) => {
        if (response.ok) {
          showStatus("Đã cập nhật URL và tiếp tục tải.");
          box.remove();
          if (!list.children.length) section.classList.add("hidden");
        }
      });
    });
    row.append(input, button);
    box.append(title, row);
    list.appendChild(box);
  }
}

void init().catch(() => showStatus("Chưa khởi tạo được popup. Hãy đóng và mở lại.", true));
