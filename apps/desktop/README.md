# VortexDL Desktop (`apps/desktop` — Phase 2)

Thư mục này chứa thiết kế và hợp đồng tích hợp cho ứng dụng desktop **Tauri v2 + React + TypeScript** trên Windows (và đa nền tảng), kết nối trực tiếp với `crates/vortex-core`.

---

## Kiến trúc tích hợp Tauri v2

1. **Rust Backend (`src-tauri`):**
   - Nhúng trực tiếp `vortex-core` (`HttpEngine`, `ResiliencePolicy`, `SpeedLimiter`, `CategoryRules`).
   - Khởi chạy **Local Authenticated Bridge** (`127.0.0.1:17171`) để nhận link & cookie từ `extensions/browser-mv3`.
   - Khởi chạy **OS Network Monitor** (Windows NetworkListManager / NLA) để đánh thức tức thì các tác vụ đang ở `WaitingForNetwork` khi Wi-Fi/Ethernet/VPN có lại.
   - Lưu danh sách tác vụ, lịch sử và queue vào **SQLite (WAL mode)** kết hợp `.vortex.json` checkpoint nguyên tử.

2. **Tauri Commands (Frontend -> Rust):**
   - `add_download(url, dest, connections, headers, auto_start)` -> trả về `task_id`
   - `pause_download(task_id)` / `resume_download(task_id)`
   - `refresh_download_url(task_id, new_url, new_headers)` (dành cho trạng thái `NeedsRefresh`)
   - `list_downloads(filter_category)`
   - `set_global_speed_limit(kbps)`
   - `inspect_url(url, headers)`

3. **Tauri Events (Rust -> Frontend):**
   - Phát trực tiếp `vortex_core::DownloadEvent` (`state_changed`, `progress`, `rate_limit_scaled_down`, `resumed_from_checkpoint`) xuống React store để vẽ bảng phân khúc segment theo thời gian thực.

4. **Các cửa sổ giao diện (IDM-style Windows UX):**
   - **Main Window:** Danh sách tải + cây danh mục (`CategoryRules`) + hàng đợi & lịch biểu + biểu đồ từng kết nối.
   - **New Download Popup:** Bật lên ngay khi trình duyệt/clipboard bắt được file (hỗ trợ Silent Mode).
   - **Download Progress Dialog:** Cửa sổ tiến trình gọn nhẹ kiểu IDM cho từng file đang tải.
   - **Drop Zone & System Tray:** Kéo thả link trực tiếp + thanh tiến trình trên Taskbar.
