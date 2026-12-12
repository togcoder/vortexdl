// All UI lives in a shadow root. No page scripts or inline event handlers are used.
(() => {
  if (window.top !== window || document.getElementById("vortexdl-companion-root")) return;

  const POSITION_KEY = "vortex_panel_position";
  const VIDEO_SITES = [
    "youtube.com", "youtu.be", "tiktok.com", "facebook.com", "instagram.com",
    "twitter.com", "x.com", "vimeo.com", "bilibili.com", "dailymotion.com", "twitch.tv",
  ];
  const CONTEXT_ERROR = "Extension đã tải lại. Vui lòng tải lại trang để dùng VortexDL.";
  let contextAlive = true;
  let streams = [];
  let collapsed = true;
  let videoAvailable = false;
  let position = { right: 20, bottom: 20 };
  let drag = null;
  let suppressLauncherClick = false;
  let refreshTimer;
  let pageTimer;
  let refreshInFlight = false;
  let refreshAgain = false;
  let mediaRevision = 0;
  let renderedRevision = -1;
  let downloadingAll = false;

  const make = (tag, className, text) => {
    const element = document.createElement(tag);
    if (className) element.className = className;
    if (text != null) element.textContent = text;
    return element;
  };
  const host = make("div");
  host.id = "vortexdl-companion-root";
  host.hidden = true;
  const shadow = host.attachShadow({ mode: "open" });
  const style = make("style");
  // A small fallback keeps the UI contained if the extension is reloaded during CSS fetch.
  style.textContent = ":host{all:initial!important;position:fixed!important;right:var(--vortex-right,20px)!important;bottom:var(--vortex-bottom,20px)!important;z-index:2147483647!important;font:13px 'Segoe UI',sans-serif!important;color:#e5ecf6!important}:host([hidden]),:host [hidden]{display:none!important}:host .vortex-shell{display:flex;flex-direction:column;align-items:flex-end;gap:10px}:host .vortex-panel{width:min(360px,calc(100vw - 24px));max-height:calc(100vh - 100px);overflow:auto;padding:12px;border-radius:12px;background:#111827}:host button{cursor:pointer;padding:8px;border:1px solid #33455f;border-radius:8px;background:#0284c7;color:white}:host .vortex-launcher{width:56px;height:56px;border-radius:50%;touch-action:none}:host .vortex-url{overflow-wrap:anywhere}:host .vortex-header{cursor:move;touch-action:none}";
  const shell = make("div", "vortex-shell");
  const panel = make("section", "vortex-panel");
  panel.id = "vortex-panel";
  panel.setAttribute("aria-label", "Media của trang — VortexDL");
  const header = make("div", "vortex-header");
  header.appendChild(make("span", "vortex-title", "VortexDL · Media trên trang"));
  const collapseButton = make("button", "vortex-collapse", "−");
  collapseButton.type = "button";
  collapseButton.title = "Thu gọn";
  collapseButton.setAttribute("aria-label", "Thu gọn panel VortexDL");
  header.appendChild(collapseButton);
  const body = make("div", "vortex-body");
  const videoButton = make("button", "vortex-primary vortex-video", "Tải video bằng VortexDL");
  videoButton.type = "button";
  const toolbar = make("div", "vortex-toolbar");
  const countText = make("span", "vortex-count");
  const allButton = make("button", "vortex-primary", "Tải tất cả");
  allButton.type = "button";
  toolbar.append(countText, allButton);
  const list = make("div", "vortex-list");
  const status = make("p", "vortex-status");
  status.setAttribute("role", "status");
  status.setAttribute("aria-live", "polite");
  status.hidden = true;
  body.append(videoButton, toolbar, list, status, make("div", "vortex-hint", "Kéo thanh tiêu đề hoặc nút V để đổi vị trí."));
  panel.append(header, body);
  const launcher = make("button", "vortex-launcher");
  launcher.type = "button";
  launcher.appendChild(make("span", "", "V"));
  const badge = make("span", "vortex-badge", "0");
  launcher.appendChild(badge);
  launcher.setAttribute("aria-controls", panel.id);
  shell.append(panel, launcher);
  shadow.append(style, shell);

  // Callback API consumes runtime.lastError and also catches synchronous invalidation.
  function sendMessage(payload) {
    return new Promise((resolve) => {
      let finished = false;
      const finish = (value) => {
        if (finished) return;
        finished = true;
        clearTimeout(timeout);
        resolve(value);
      };
      const timeout = setTimeout(() => finish({ ok: false, error: "VortexDL chưa phản hồi. Hãy thử lại." }), 5000);
      try {
        if (!contextAlive || !chrome.runtime?.id) {
          contextAlive = false;
          finish({ ok: false, error: CONTEXT_ERROR });
          return;
        }
        chrome.runtime.sendMessage(payload, (response) => {
          try {
            const error = chrome.runtime.lastError;
            if (error) {
              if (/invalidated/i.test(error.message)) contextAlive = false;
              finish({ ok: false, error: contextAlive ? "Không liên lạc được với extension. Hãy thử lại." : CONTEXT_ERROR });
            } else {
              finish(response || { ok: false, error: "Extension chưa phản hồi." });
            }
          } catch {
            contextAlive = false;
            finish({ ok: false, error: CONTEXT_ERROR });
          }
        });
      } catch {
        contextAlive = false;
        finish({ ok: false, error: CONTEXT_ERROR });
      }
    });
  }

  function showStatus(message, error = false) {
    status.textContent = message;
    status.dataset.error = String(error);
    status.hidden = !message;
  }

  async function runAction(button, payload, label) {
    button.disabled = true;
    button.textContent = "Đang gửi...";
    const result = await sendMessage(payload);
    button.textContent = result.ok ? "Đã gửi" : "Thử lại";
    showStatus(result.message || result.error || (result.ok ? "Đã gửi sang VortexDL." : "Không gửi được sang VortexDL."), !result.ok);
    setTimeout(() => {
      button.disabled = false;
      button.textContent = label;
    }, 1800);
    return result;
  }

  function pageHasVideo() {
    const hostname = location.hostname.toLowerCase();
    if (VIDEO_SITES.some((site) => hostname === site || hostname.endsWith(`.${site}`))) return true;
    if (Array.from(document.querySelectorAll("video")).some((video) => !video.paused && !video.ended)) return true;
    return Array.from(document.querySelectorAll('meta[property="og:video"], meta[property="og:video:url"], meta[property="og:video:secure_url"], meta[name="og:video"]'))
      .some((meta) => Boolean(meta.content));
  }

  function render() {
    videoAvailable = pageHasVideo();
    host.hidden = streams.length === 0 && !videoAvailable;
    videoButton.hidden = !videoAvailable;
    badge.textContent = String(streams.length);
    countText.textContent = `${streams.length} luồng media`;
    allButton.disabled = downloadingAll || streams.length === 0;
    panel.hidden = collapsed;
    launcher.title = `VortexDL: ${streams.length} luồng media · Bấm để ${collapsed ? "mở" : "thu gọn"}`;
    launcher.setAttribute("aria-label", launcher.title);
    launcher.setAttribute("aria-expanded", String(!collapsed));
    // Page mutation/play events should not reset buttons during an in-flight download.
    if (renderedRevision !== mediaRevision) {
      renderedRevision = mediaRevision;
      list.textContent = "";
      if (!streams.length) list.appendChild(make("div", "vortex-empty", "Chưa bắt được stream. Hãy phát video trên trang."));
      for (const stream of streams) {
        const item = make("div", "vortex-item");
        const url = make("div", "vortex-url", stream.url);
        url.title = stream.url;
        const meta = make("div", "vortex-meta");
        const button = make("button", "vortex-primary", "Tải về");
        button.type = "button";
        button.addEventListener("click", () => {
          void runAction(button, {
            type: "vortex_download_media",
            url: stream.url,
            headers: stream.headers || {},
            referer: location.href,
          }, "Tải về");
        });
        meta.append(make("span", "vortex-mime", stream.mime || "application/octet-stream"), button);
        item.append(url, meta);
        list.appendChild(item);
      }
    }
    if (!host.isConnected) document.documentElement.appendChild(host);
    clampPosition();
  }

  async function refreshMedia() {
    if (!contextAlive) return;
    if (refreshInFlight) { refreshAgain = true; return; }
    refreshInFlight = true;
    try {
      const response = await sendMessage({ type: "vortex_get_tab_media" });
      if (response.ok) {
        streams = Array.isArray(response.streams) ? response.streams : [];
        mediaRevision += 1;
        if (typeof response.collapsed === "boolean") collapsed = response.collapsed;
      }
      render();
    } finally {
      refreshInFlight = false;
      if (refreshAgain) { refreshAgain = false; scheduleMediaRefresh(); }
    }
  }

  function scheduleMediaRefresh() {
    clearTimeout(refreshTimer);
    refreshTimer = setTimeout(() => { void refreshMedia(); }, 100);
  }

  function setCollapsed(value) {
    collapsed = value;
    panel.hidden = collapsed;
    render();
    void sendMessage({ type: "vortex_set_panel_state", collapsed });
  }

  launcher.addEventListener("click", () => {
    if (suppressLauncherClick) { suppressLauncherClick = false; return; }
    setCollapsed(!collapsed);
  });
  collapseButton.addEventListener("click", () => setCollapsed(true));
  videoButton.addEventListener("click", () => {
    void runAction(videoButton, {
      type: "vortex_download_page_video",
      url: location.href,
      pageTitle: document.title,
    }, "Tải video bằng VortexDL");
  });
  allButton.addEventListener("click", () => { void downloadAll(); });

  async function downloadAll() {
    if (downloadingAll) return;
    downloadingAll = true;
    const batch = [...streams];
    allButton.disabled = true;
    let sent = 0;
    for (const stream of batch) {
      allButton.textContent = `Đang gửi ${sent + 1}/${batch.length}...`;
      const response = await sendMessage({
        type: "vortex_download_media",
        url: stream.url,
        headers: stream.headers || {},
        referer: location.href,
      });
      if (response.ok) sent += 1;
      if (!contextAlive) break;
    }
    showStatus(`Đã gửi ${sent}/${batch.length} luồng sang VortexDL.`, sent !== batch.length);
    allButton.textContent = "Tải tất cả";
    downloadingAll = false;
    allButton.disabled = streams.length === 0;
  }

  function applyPosition() {
    host.style.setProperty("--vortex-right", `${position.right}px`, "important");
    host.style.setProperty("--vortex-bottom", `${position.bottom}px`, "important");
  }

  function clampPosition() {
    if (host.hidden) return;
    const rect = host.getBoundingClientRect();
    position.right = Math.max(8, Math.min(position.right, Math.max(8, innerWidth - rect.width - 8)));
    position.bottom = Math.max(8, Math.min(position.bottom, Math.max(8, innerHeight - rect.height - 8)));
    applyPosition();
  }

  function startDrag(event) {
    if (event.button !== 0 || (event.currentTarget === header && event.target.closest("button"))) return;
    drag = { pointerId: event.pointerId, x: event.clientX, y: event.clientY, ...position, moved: false, target: event.currentTarget };
    try { event.currentTarget.setPointerCapture(event.pointerId); } catch { /* Older browser. */ }
  }
  header.addEventListener("pointerdown", startDrag);
  launcher.addEventListener("pointerdown", startDrag);
  window.addEventListener("pointermove", (event) => {
    if (!drag || event.pointerId !== drag.pointerId) return;
    const dx = event.clientX - drag.x;
    const dy = event.clientY - drag.y;
    if (Math.abs(dx) + Math.abs(dy) > 4) drag.moved = true;
    if (!drag.moved) return;
    position = { right: drag.right - dx, bottom: drag.bottom - dy };
    clampPosition();
  });
  function endDrag(event) {
    if (!drag || event.pointerId !== drag.pointerId) return;
    const completed = drag;
    drag = null;
    if (!completed.moved) return;
    if (completed.target === launcher) {
      suppressLauncherClick = true;
      setTimeout(() => { suppressLauncherClick = false; }, 0);
    }
    try {
      chrome.storage.local.set({ [POSITION_KEY]: position }, () => {
        try { void chrome.runtime.lastError; } catch { /* Context invalidated before callback. */ }
      });
    } catch { /* Extension context can be invalidated while dragging. */ }
  }
  window.addEventListener("pointerup", endDrag);
  window.addEventListener("pointercancel", endDrag);
  window.addEventListener("resize", clampPosition);

  function schedulePageCheck() {
    if (!contextAlive) { observer.disconnect(); return; }
    clearTimeout(pageTimer);
    pageTimer = setTimeout(render, 250);
  }
  const observer = new MutationObserver(schedulePageCheck);
  observer.observe(document.documentElement, { subtree: true, childList: true, attributes: true, attributeFilter: ["content", "property"] });
  document.addEventListener("play", schedulePageCheck, true);
  document.addEventListener("pause", schedulePageCheck, true);
  window.addEventListener("popstate", schedulePageCheck);
  document.addEventListener("yt-navigate-finish", schedulePageCheck);
  try {
    chrome.runtime.onMessage.addListener((message) => {
      if (message?.type === "vortex_media_updated") scheduleMediaRefresh();
    });
  } catch { contextAlive = false; }

  async function loadStyle() {
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), 1500);
    try {
      const response = await fetch(chrome.runtime.getURL("content.css"), { signal: controller.signal });
      if (response.ok) style.textContent = await response.text();
    } catch { /* Fallback style remains available, including during invalidation. */ }
    finally { clearTimeout(timeout); }
  }

  function loadPosition() {
    return new Promise((resolve) => {
      try {
        chrome.storage.local.get(POSITION_KEY, (result) => {
          try {
            if (!chrome.runtime.lastError) {
              const saved = result?.[POSITION_KEY];
              if (Number.isFinite(saved?.right) && Number.isFinite(saved?.bottom)) position = saved;
            }
          } catch { /* Extension reloaded. */ }
          resolve();
        });
      } catch { resolve(); }
    });
  }

  void Promise.all([loadStyle(), loadPosition()]).then(() => refreshMedia()).catch(() => {});
})();
