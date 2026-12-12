const BRIDGE_BASE = "http://127.0.0.1:17171/api/v1";

async function init() {
  const badge = document.getElementById("bridge-badge");
  const quickUrl = document.getElementById("quick-url");
  const quickSend = document.getElementById("quick-send");
  const mediaList = document.getElementById("media-list");
  const mediaCount = document.getElementById("media-count");
  const refreshSection = document.getElementById("refresh-section");
  const refreshList = document.getElementById("refresh-list");

  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });

  // 1. Check Desktop Bridge health & fetch tasks needing refresh.
  let online = false;
  try {
    const res = await fetch(`${BRIDGE_BASE}/health`);
    if (res.ok) {
      online = true;
      badge.textContent = "Đã kết nối Desktop";
      badge.className = "badge online";
    }
  } catch {
    online = false;
  }
  if (!online) {
    badge.textContent = "Desktop chưa chạy";
    badge.className = "badge offline";
  }

  quickSend.addEventListener("click", async () => {
    const url = quickUrl.value.trim();
    if (!url) return;
    quickSend.disabled = true;
    const resp = await chrome.runtime.sendMessage({
      type: "vortex_download_media",
      url,
      referer: tab?.url,
    });
    quickSend.textContent = resp?.ok ? "Đã gửi!" : "Lỗi Bridge";
    setTimeout(() => {
      quickSend.disabled = false;
      quickSend.textContent = "Tải";
    }, 1500);
  });

  // 2. Load per-tab captured media streams.
  if (tab?.id != null) {
    const res = await chrome.runtime.sendMessage({
      type: "vortex_get_tab_media",
      tabId: tab.id,
    });
    const streams = res?.streams || [];
    mediaCount.textContent = String(streams.length);
    if (streams.length > 0) {
      mediaList.classList.remove("empty");
      mediaList.textContent = "";
      for (const s of streams) {
        const el = document.createElement("div");
        el.className = "item";
        const urlDiv = document.createElement("div");
        urlDiv.className = "item-url";
        urlDiv.textContent = s.url.length > 96 ? `${s.url.slice(0, 96)}...` : s.url;

        const meta = document.createElement("div");
        meta.className = "item-meta";
        const mimeSpan = document.createElement("span");
        mimeSpan.textContent = s.mime;

        const btn = document.createElement("button");
        btn.className = "btn primary";
        btn.textContent = "Tải về";
        btn.addEventListener("click", async () => {
          btn.disabled = true;
          const r = await chrome.runtime.sendMessage({
            type: "vortex_download_media",
            url: s.url,
            referer: tab.url,
            headers: s.headers || {},
          });
          btn.textContent = r?.ok ? "Đã gửi" : "Thất bại";
        });

        meta.appendChild(mimeSpan);
        meta.appendChild(btn);
        el.appendChild(urlDiv);
        el.appendChild(meta);
        mediaList.appendChild(el);
      }
    }
  }

  // 3. Load NeedsRefresh tasks if Desktop Bridge is online.
  if (online) {
    try {
      const dlRes = await fetch(`${BRIDGE_BASE}/downloads`);
      if (dlRes.ok) {
        const tasks = await dlRes.json();
        const expired = tasks.filter((t) => t.state?.state === "needs_refresh");
        if (expired.length > 0) {
          refreshSection.classList.remove("hidden");
          refreshList.textContent = "";
          for (const task of expired) {
            const box = document.createElement("div");
            box.className = "item";
            const title = document.createElement("div");
            title.style.fontWeight = "600";
            title.textContent = task.filename;

            const row = document.createElement("div");
            row.className = "row";
            const input = document.createElement("input");
            input.className = "input";
            input.placeholder = "Dán URL mới cho file này...";

            const btn = document.createElement("button");
            btn.className = "btn warn";
            btn.textContent = "Gia hạn";
            btn.addEventListener("click", async () => {
              const freshUrl = input.value.trim();
              if (!freshUrl) return;
              btn.disabled = true;
              const r = await chrome.runtime.sendMessage({
                type: "vortex_refresh_url",
                taskId: task.id,
                freshUrl,
                referer: tab?.url,
              });
              btn.textContent = r?.ok ? "Đã nối lại!" : "Lỗi";
            });

            row.appendChild(input);
            row.appendChild(btn);
            box.appendChild(title);
            box.appendChild(row);
            refreshList.appendChild(box);
          }
        }
      }
    } catch {
      // Ignore transient bridge errors.
    }
  }
}

void init();
