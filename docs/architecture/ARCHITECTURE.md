# Kiến trúc hệ thống VortexDL

VortexDL được thiết kế theo mô hình **Core tách rời – Giao diện nhẹ – Đa giao thức**, kết hợp những điểm mạnh nhất từ kiến trúc Rust/Tauri của *SwiftDL/rqbit*, Local Bridge của *AB Download Manager*, Protocol Plugin của *Gopeed*, và MV3 Sniffer của *cat-catch*.

---

## 1. Sơ đồ kiến trúc phân lớp

```mermaid
flowchart TB
    subgraph Presentation["Presentation Layer"]
        CLI["vortex-cli (Rust clap)"]
        Desktop["apps/desktop (Tauri v2 + React/TS)<br/>IDM Popup, Tray, Drop Zone, Queue UI"]
    end

    subgraph Browser["Browser Integration (MV3)"]
        Ext["extensions/browser-mv3<br/>Service Worker Sniffer + Floating Button<br/>+ Refresh Address + DNR Headers"]
    end

    subgraph Bridge["Local Authenticated Bridge"]
        RPC["127.0.0.1:17171<br/>REST API + WebSocket Event Stream"]
    end

    subgraph Orchestration["Orchestration Layer"]
        Queue["Queue & Scheduler"]
        Grabber["Batch Wildcard & Site/Gallery Grabber"]
        Cat["MIME-First Auto-Categorizer"]
        Hooks["Post-Download Hooks<br/>(SHA-256, Extract, Sleep/Shutdown)"]
    end

    subgraph Protocol["Protocol Layer (ProtocolHandler Trait)"]
        HTTP["HTTP/HTTPS Segmented Engine"]
        HLS["HLS/DASH Stream Engine<br/>(+ N_m3u8DL-RE / ffmpeg)"]
        YTDLP["Media Page Extractor<br/>(yt-dlp sidecar)"]
        BT["BitTorrent / Magnet<br/>(Phase 5: librqbit)"]
        FTP["FTP / SFTP Handler"]
    end

    subgraph Transport["Transport & Persistence Layer"]
        Net["HttpTransport<br/>reqwest+rustls (default) / wreq JA3-JA4 (opt)"]
        Disk["Direct-Offset .part Storage<br/>+ Atomic .vortex.json / SQLite WAL"]
    end

    CLI --> Orchestration
    Desktop <-->|Tauri IPC| Orchestration
    Ext <-->|JSON + Bearer Token| RPC
    RPC <--> Orchestration

    Orchestration --> Protocol
    HTTP --> Net
    HLS --> Net
    HTTP --> Disk
    HLS --> Disk
    BT --> Disk
    FTP --> Disk
```

---

## 2. Trách nhiệm từng lớp

### A. Presentation Layer
- **`vortex-cli` (Phase 1):** Công cụ dòng lệnh trực tiếp dùng `vortex-core`, hỗ trợ `inspect` và `download` với log tiến trình & trạng thái mạng theo thời gian thực.
- **`apps/desktop` (Phase 2 - Tauri v2 + React/TypeScript):**
  - Giao diện Windows hiện đại phong cách IDM (Dark/Light/System).
  - Bảng tiến trình từng segment trực quan, danh mục tự động (Video, Audio, Archive, Program, Document, Image, Torrent, Other).
  - Cửa sổ popup bắt link tức thì (hoặc chế độ im lặng Silent Capture vào hàng đợi), System Tray, Drop Zone kéo thả link, thanh tiến trình trên Taskbar.

### B. Browser Integration Layer (`extensions/browser-mv3`)
- Chạy chuẩn **Manifest V3** cho Chrome, Edge, Brave, và Firefox MV3.
- **Media Sniffer:** Học kiến trúc lưu phiên trong `chrome.storage.session` (chống mất dữ liệu khi Service Worker ngủ sau 5 phút), dùng `webRequest` + `declarativeNetRequest` bắt `.m3u8`, `.mpd`, `.mp4`, `.webm` kèm đầy đủ `Cookie`, `Referer`, `Origin`, `User-Agent`.
- **Nút nổi tải video & Capture Interceptor:** Hiển thị nút nổi trên trình phát video và chặn tải mặc định trình duyệt (khi bật) để chuyển sang VortexDL.
- **One-Click Refresh Address:** Khi một tác vụ ở trạng thái `NeedsRefresh`, người dùng bấm "Refresh Address" -> Extension mở trang gốc hoặc lắng nghe lại link CDN mới -> gửi vào `PATCH /api/v1/downloads/:id/url` để tải tiếp từ byte hiện tại.

### C. Orchestration Layer
- **Queue & Scheduler:** Nhiều hàng đợi song song/tuần tự (ví dụ: `Main`, `Overnight`), giới hạn số file tải cùng lúc, đặt lịch bắt đầu/dừng.
- **Batch Wildcard & Site Grabber:** Mở rộng dải số/chữ `[001..120]`, `[a..z]`, lọc ảnh/video/tài liệu trên một URL hoặc danh sách link clipboard.
- **MIME-First Auto-Categorizer:** Phân loại bằng `Content-Type` + `Content-Disposition` filename trước, đuôi URL sau.
- **Post-Download Hooks:** Kiểm tra SHA-256/MD5, giải nén tự động, tắt/ngủ máy khi hoàn tất hàng đợi.

### D. Protocol & Transport Layer
- **`ProtocolHandler` Trait:** Chuẩn hoá đầu vào/đầu ra cho HTTP, HLS/DASH, `yt-dlp`, BitTorrent (`librqbit`), FTP/SFTP.
- **`HttpTransport`:** Mặc định dùng `reqwest` + `rustls` (build thuần Rust 100%, không phụ thuộc C/OpenSSL trên Windows). Hỗ trợ HTTP/2 & HTTP/1.1 tự nhiên, có feature gate cho `wreq` (BoringSSL JA3/JA4 Chrome/Firefox impersonation) ở Phase 5.

---

## 3. Hợp đồng Local Bridge API (`127.0.0.1:17171`)

Local bridge chỉ lắng nghe trên loopback (`127.0.0.1`) và giữ CORS `Any` để extension gọi trực tiếp. Bản hiện tại chưa triển khai xác thực token.

| Method & Endpoint | Mục đích | Payload / Response chính |
| :--- | :--- | :--- |
| `GET /api/v1/health` | Extension kiểm tra Desktop app đang chạy | `{ "version": "0.1.0", "status": "ok" }` |
| `POST /api/v1/downloads` | Đẩy link tải mới từ trình duyệt / CLI | `{ "url", "filename?", "headers": { "Cookie", "Referer", "User-Agent" }, "mirrors?", "category?", "auto_start" }` |
| `POST /api/v1/video/inspect` | Đọc metadata và format qua yt-dlp | `{ "url", "headers?" }` → `VideoInfo {title,thumbnail,duration_secs,webpage_url,extractor,formats}` |
| `POST /api/v1/video/download` | Tạo tác vụ video trong hàng đợi chung | `{ "url", "format_id?", "headers?", "auto_start?" }` → `201 TaskRecord`, mặc định auto-start |
| `GET /api/v1/video/tools` | Kiểm tra công cụ | `{ "ytdlp_path": string|null, "ffmpeg_path": string|null, "ready": boolean }` |
| `POST /api/v1/media/captured` | Gửi danh sách stream (`.m3u8`/`.mpd`/`.mp4`) bắt được từ tab | `{ "tab_id", "page_url", "page_title", "streams": [...] }` |
| `PATCH /api/v1/downloads/:id/url` | **Refresh Address** cho tác vụ đang ở `NeedsRefresh` | `{ "url", "headers?" }` -> đối chiếu `FileIdentity` và tự resume |
| `WS /api/v1/events` | Stream sự kiện thời gian thực cho UI & Extension badge | `DownloadEvent` JSON (tiến trình, `WaitingForNetwork`, `NeedsRefresh`, `Completed`) |


## 4. Video sidecar (yt-dlp + ffmpeg)

`vortex-service::video` quản lý công cụ và tiến trình ngoài; `vortex-core` tiếp tục xử lý HTTP. `TaskRecord.kind` mặc định `http` với JSON cũ; tác vụ mới `video` lưu `source_meta` (title, thumbnail, duration, format, webpage và output template). Settings dùng serde default cấp struct để giữ giá trị người dùng khi thêm trường mới, không cần SQL migration.

Tìm công cụ theo thứ tự đường dẫn người dùng → thư mục `tools` cạnh DB và thư mục dữ liệu Local/Roaming → PATH. Nút **Tải công cụ** tải yt-dlp từ release chính thức vào file tạm, kiểm tra MZ và đổi tên; nếu thiếu ffmpeg thì tải ZIP chính thức và giải nén bằng Windows PowerShell `Expand-Archive`. Không thêm crate giải nén. Download được serialize để tránh cài đồng thời.

Worker video chiếm cùng slot `max_concurrent_downloads` như HTTP, đọc progress và final path từ stdout, đọc stderr song song (giữ tối đa 4 KiB). Pause dừng cây tiến trình trên Windows, giữ `.part`/`.ytdl`; resume dùng cùng template và `--continue`. Khi ghép xong cập nhật `dest_path`, dung lượng thật và SHA-256 nếu bật. Lỗi 401/403/410 chuyển `NeedsRefresh` để dùng endpoint gia hạn URL hiện có. Giới hạn tốc độ video được áp dụng khi khởi chạy/resume.

Tauri commands: `inspect_video(url, headers?)`, `add_video_download(input)`, `get_video_tool_status()`, `download_video_tools()`. Tiến trình cài phát `vortex://video-tools-progress` với `{downloaded,total,stage}` (`yt-dlp`, `ffmpeg`, `completed`). Tiến trình tải dùng `vortex://event`/WS `task_progress` có `segments: []`, `active_connections: 1`, `target_connections: 1`, `resumable: true`. Tác vụ video dùng chung các sự kiện added/updated/removed.

Phạm vi hiện tại là một video/stream (`--no-playlist`); DRM, playlist và phụ đề chưa được triển khai. Lịch tải HTTP được nhập trực tiếp; video có thể hẹn qua command/endpoint sau khi thêm tạm dừng. Format chỉ hình hoặc chỉ tiếng được ghi rõ trong UI; tùy chọn tốt nhất tự ghép khi cần ffmpeg.


## 5. Tiện ích nâng cao (Phase 4)

Mọi trường mới có `serde(default)`; payload JSON trong SQLite và settings cũ vẫn đọc được, không cần SQL migration. Core HTTP và extension giữ nguyên.

### Hợp đồng

| Lớp | Thành phần mới | Payload / kết quả |
| --- | --- | --- |
| Bridge | `PATCH /api/v1/downloads/{id}/schedule` | `{scheduled_at: ISO-8601 string | null}` → `TaskRecord`; chỉ đặt lịch cho task Queued/Paused chưa có worker; null huỷ lịch (Queued trở về Paused) |
| Bridge | `POST /api/v1/grab` | `{url, filters?: string[], limit?: number}` → `string[]`; filter là đuôi file, mặc định rỗng; limit mặc định 100, tối đa 500 |
| Tauri | `schedule_task(id, scheduled_at)` | ISO-8601 có offset, null huỷ; trả TaskRecord |
| Tauri | `cancel_post_action()`, `trigger_post_action_now()` | Huỷ timer (và `shutdown /a` khi cho phép hành động thật); thực hiện ngay yêu cầu có countdown và hàng đợi rảnh |
| Tauri | `scan_site_links(url, filters?, limit?)` | Như endpoint grab |
| Event | `post_action_countdown` | `{action: none/shutdown/sleep/hibernate, seconds_remaining}` mỗi giây qua WS và `vortex://event` |
| Event | `post_action_cancelled`, `post_action_finished` | Cancelled không thêm trường; finished có `{action, dry_run}` để UI đóng banner |
| Event | `vortex://clipboard-url` | `{url}` chỉ phát ở desktop sau polling clipboard ~700ms, bật setting và dedupe URL trước + mọi task hiện có |
| Model | TaskRecord | `scheduled_at`, `expected_sha256`, `hash_verified`, `extracted_path`, `extract_error` |
| Input | AddDownloadInput | `scheduled_at`, `expected_sha256`; giữ nguyên `create_paused` |
| Input | AddVideoDownloadInput | `expected_sha256` (hash của file sau ghép) |
| Settings | AppSettings | `post_action=none`, `post_action_delay_secs=60`, `clipboard_monitor=false`, `auto_extract=false`, `notify_on_complete=true` |

### Luồng thực thi

`start_bridge` khởi tạo scheduler 1 giây, bao gồm daemon lẫn desktop; `spawn_scheduler` cũng có thể dùng trực tiếp với cancellation token. `scheduler_tick` kiểm tra hàm thuần `is_schedule_due`, chỉ start Queued/Paused đến hạn, xoá lịch khi tạo worker; worker vẫn chịu giới hạn slot chung. Startup auto-resume và Resume All bỏ qua task còn lịch. App phải đang chạy; không đăng ký Windows Task Scheduler để mở app tự động.

`expected_sha256` được trim/lowercase/bỏ tiền tố `sha256:` và kiểm tra 64 hex trước enqueue. HTTP bật hashing của engine; video tính hash bằng `spawn_blocking(compute_sha256)` trên final path. Service chỉ emit Completed sau khi đối chiếu; lệch hash emit Failed, lưu cả hai hash trong lý do tiếng Việt và giữ file cuối tại dest_path. Không sửa core promotion; file sai không chạy hook giải nén và không tính là completion trong phiên.

Sau Completed, ZIP có setting bật sẽ chạy `powershell.exe -NoProfile -NonInteractive -Command Expand-Archive -LiteralPath ... -DestinationPath ... -Force`; đường dẫn dùng literal quote thoát apostrophe, timeout 120 giây, process không block runtime. Task vẫn Completed; cập nhật `extracted_path` hoặc `extract_error` bằng TaskUpdated. Worker giữ slot tới khi hook xong, chặn hành động nguồn trong lúc giải nén.

Power controller giữ completed/fired/countdown trong bộ nhớ; task Completed của DB cũ không đủ kích hoạt. Không còn Queued/Probing/Downloading/WaitingForNetwork/Verifying/NeedsRefresh và có completion mới thì đếm ngược một lần/phiên. Có công việc mới hoặc đổi action thì huỷ timer; không tự rearm trong phiên. Pause/Failed không chặn. Huỷ cũng chặn rearm. Hành động nguồn chỉ chạy thật khi người dùng chủ động chọn; test tự động (`VORTEXDL_TEST_MODE=1`) và `cargo test` luôn ở chế độ mô phỏng (`VORTEXDL_ALLOW_POWER_ACTION=0` để ép mô phỏng thủ công). Khi chạy thật: shutdown dùng `shutdown.exe /s /t 0`, hibernate dùng `/h`, sleep gọi P/Invoke `powrprof.SetSuspendState(false,false,false)` qua PowerShell Add-Type để tránh signature rundll32 không đúng. Hệ thống vẫn cần hỗ trợ sleep/hibernate.

Clipboard dùng FFI user32/kernel32 thủ công (CF_UNICODETEXT), khoá/đóng bằng guard, không thêm crate Windows. Notification dùng `tauri-plugin-notification` v2 + capability `notification:default`; phát Completed/Failed/NeedsRefresh theo thay đổi state, không lặp khi cập nhật extraction. Desktop tests hoặc env `VORTEXDL_TEST_MODE` tắt notification; OS có thể ẩn toast bởi cài đặt thông báo/Focus Assist.

### Kiểm chứng

Các test thuần và integration localhost bao phủ due-time, hash case/prefix/validation/mismatch + file giữ nguyên, queue idle/NeedsRefresh, cancel/one-shot/dry-run, clipboard URL+dedupe, parser HTML, schedule/grab API và lỗi giải nén không đổi Completed. JSON cũ được đọc và roundtrip qua TaskStore. Không gọi mạng ngoài hoặc chạy hành động nguồn thật trong test.
