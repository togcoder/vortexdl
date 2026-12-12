# Lộ trình phát triển VortexDL (5 Phases)

Mỗi phase có tiêu chí **"Done when"** rõ ràng để có thể sử dụng hàng ngày ngay từ sớm và nâng cấp dần theo kinh nghiệm thực tế.

---

## Phase 1: Research, Architecture & Resilient Core Engine (Hiện tại)
- **Mục tiêu:** Xây dựng nền móng vững chắc nhất cho lõi tải HTTP/HTTPS và bộ kiểm thử mô phỏng mạng thực tế.
- **Hạng mục:**
  - Phân tích pháp y SwiftDL + ma trận 9 dự án OSS.
  - Đặc tả kiến trúc phân lớp & Tier-0 Network Resilience.
  - `crates/vortex-core`: `HttpEngine`, `SegmentTable` (work-stealing + `requeue`), `ResiliencePolicy` (Dual-Budget, `WaitingForNetwork`, `NeedsRefresh`, `AdaptiveConcurrency`, Low-Speed Stall Watchdog), `Checkpoint` nguyên tử + `FileIdentity`, `SpeedLimiter`, `CategoryRules` ưu tiên MIME.
  - `crates/vortex-cli`: Lệnh `inspect` & `download` chạy thực tế.
  - Bộ 5 integration tests trên mock server (ngắt mạng giữa chừng, work-stealing, 403 Refresh Address, 429 backoff, cold-restart).
- **Done when:** `cargo test --workspace` và `cargo build --workspace` pass 100% không lỗi, CLI tải được file thực tế.

---

## Phase 2: Tauri v2 Desktop App (Windows Experience) & SQLite WAL
- **Mục tiêu:** Đạt trải nghiệm Windows mượt mà kiểu IDM thay thế hoàn toàn app desktop của SwiftDL.
- **Hạng mục:**
  - Nâng cấp lưu trữ danh sách tải sang SQLite (WAL mode) kết hợp atomic checkpoint.
  - Dựng `apps/desktop` với Tauri v2 + React/TypeScript:
    - Cửa sổ chính (danh sách tải, thanh lọc theo `CategoryRules`, bảng hiển thị từng segment thời gian thực).
    - **IDM-style Download Progress Dialog** & **New Download Popup** (bắt link tức thì hoặc Silent Mode).
    - **System Tray**, **Drop Zone** nổi trên desktop, thanh tiến trình trên Windows Taskbar.
    - Trình theo dõi sự kiện mạng Windows (`OS Network Change Monitor`) đánh thức tác vụ `WaitingForNetwork` ngay lập tức (0ms trễ) khi Wi-Fi/VPN vừa lên lại.
  - Local HTTP/WebSocket Bridge chạy nền ở `127.0.0.1:17171`.
- **Done when:** Bộ cài Windows gọn nhẹ (< 10 MB), bắt được link từ Clipboard/UI, hiển thị tiến trình từng kết nối và tự tải tiếp ngay lập tức khi tắt/bật lại Wi-Fi.

---

## Phase 3: Browser Extension MV3 & Refresh Address
- **Mục tiêu:** Hoàn thiện cầu nối trình duyệt chuẩn Manifest V3 (Chrome, Edge, Brave, Firefox).
- **Hạng mục:**
  - Hoàn thiện UI popup & content script của `extensions/browser-mv3` (đã có scaffold ở Phase 1).
  - **Media Sniffer chuẩn MV3** (học mô hình `cat-catch` + `chrome.storage.session`): bắt `.m3u8`, `.mpd`, `.mp4`, `.webm`, giải quyết triệt để Service Worker sleep.
  - **Floating "Download Video" Button** trên trình phát video web (kiểu IDM/XDM).
  - Tự động gửi `Cookie`, `Referer`, `Origin`, `User-Agent` sang `127.0.0.1:17171`.
  - Luồng **One-Click Refresh Address** cho các tác vụ đang ở `NeedsRefresh`.
- **Done when:** Bắt được file tải thường + video trên trình duyệt, và nối lại được một link Google Drive / CDN hết hạn `403` bằng 1 cú click.

---

## Phase 4: Video/Stream Pipeline (`yt-dlp` + `ffmpeg`) & Power Utilities
- **Mục tiêu:** Phủ kín toàn bộ tiện ích nâng cao mà người dùng IDM & power user cần.
- **Hạng mục:**
  - Tích hợp sidecar `yt-dlp` + `ffmpeg` (và tùy chọn `N_m3u8DL-RE`): tải video 4K/HDR, playlist, phụ đề, tự mux audio+video, tải native HLS/DASH khi không cần DRM.
  - **Batch Wildcard Downloader** (`https://example.com/ep-[01..24].mp4`) + **Site/Gallery Grabber** (quét toàn bộ ảnh/video/file theo bộ lọc từ một trang).
  - **Queue & Scheduler:** Hàng đợi đa luồng, hẹn giờ tải đêm, giới hạn băng thông theo lịch, tự kiểm tra SHA-256/MD5, giải nén `.zip`/`.7z`, tự động Sleep/Shutdown Windows sau khi xong hàng đợi.
- **Done when:** Tải trọn bộ playlist/HLS stream và chạy được lịch tải qua đêm có kiểm tra hash + tắt máy.

---

## Phase 5: Multi-Protocol (`librqbit`, FTP/SFTP), TLS Impersonation & Extensibility
- **Mục tiêu:** Trở thành trình tải "tất cả trong một" sánh ngang Gopeed + aria2 nhưng giữ UX kiểu IDM.
- **Hạng mục:**
  - Nhúng **`librqbit`** (thuần Rust, giấy phép thoáng) để hỗ trợ BitTorrent / Magnet / DHT / chọn lọc file trong torrent / sequential streaming.
  - Hỗ trợ FTP / FTPS / SFTP và tải chéo nhiều mirror khác URL cho HTTP.
  - Feature gate **`wreq`** (BoringSSL JA3/JA4 impersonation giả lập Chrome/Firefox) để vượt các CDN/WAF khắt khe.
  - Hệ thống Site-Parser Plugin nhẹ (JS/WASM sandbox tương tự ý tưởng Gopeed) cho phép cộng đồng tự viết resolver cho các host chia sẻ file.
- **Done when:** Một app duy nhất xử lý mượt HTTP/HTTPS, Video/HLS/DASH, BitTorrent/Magnet, và FTP/SFTP.
