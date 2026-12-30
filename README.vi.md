[English](README.md) | **Tiếng Việt**

# VortexDL

Trình quản lý tải xuống mã nguồn mở thế hệ mới (Rust Core + Tauri v2 + Browser Extension MV3), được xây dựng để **kế thừa những kiến trúc tốt nhất** từ các dự án OSS hàng đầu và **khắc phục triệt để các điểm yếu chí mạng của SwiftDL** — đặc biệt là khả năng tự động tải tiếp (auto-resume) khi mất mạng giữa chừng, gia hạn link hết hạn (Refresh Address), bắt video/stream kiểu IDM, và hệ sinh thái tiện ích quản lý toàn diện.

---

## Tier-0 Invariant: Tự động khôi phục khi mất kết nối (Bulletproof Auto-Resume)

Nhiều trình tải hiện đại (trong đó có `swiftdl`) sập hoàn toàn khi rớt Wi-Fi, đổi mạng VPN, khởi động lại router, hoặc sleep máy quá ~40 giây vì dùng số lần retry cố định (`MAX_RETRIES = 8` ~ 39.5s) và xem lỗi mất mạng giống hệt lỗi server chết vĩnh viễn.

**VortexDL** tách biệt hoàn toàn giữa **lỗi mạng tạm thời** và **lỗi server / hết hạn link**:

- **`WaitingForNetwork` kiên nhẫn:** Khi mất kết nối giữa chừng hoặc ngay lúc `probe()` ban đầu, tác vụ **không bao giờ tự chết** — chuyển sang `WaitingForNetwork`, giữ nguyên toàn bộ byte đã tải trong `.part` + checkpoint nguyên tử `.vortex.json`, chờ có mạng lại bằng exponential backoff có jitter và tự động tải tiếp ngay từ byte cuối cùng.
- **`NeedsRefresh` cho link CDN hết hạn (`401` / `403` / `410`):** Dừng sạch các worker, lưu checkpoint tức thì, đối chiếu định danh file theo `size + ETag / Last-Modified` (không khóa cứng chuỗi URL cũ có chữ ký hết hạn) để bạn dán link mới hoặc bấm **Refresh Address** từ trình duyệt và tải tiếp 0% mất mát.
- **Low-Speed Stall Watchdog:** Phát hiện kết nối nửa mở / bị bóp băng thông nhỏ giọt (trickle stall) — tự ngắt kết nối zombie, trả segment về hàng đợi và mở luồng mới.
- **Adaptive Concurrency:** Khi gặp `429 Too Many Requests` / `503`, tự đọc header `Retry-After`, giảm số luồng đồng thời đi 50% (tối thiểu 1) rồi phục hồi dần khi ổn định.

---

## 5 Trụ cột tính năng

1. **Core HTTP/HTTPS tốc độ cao & siêu bền bỉ:** Phân mảnh động (Dynamic Work-Stealing), ghi trực tiếp theo offset vào `.part` (zero-merge), hỗ trợ HTTP/2 & HTTP/1.1 tự nhiên, kiểm tra SHA-256, giới hạn băng thông token-bucket, cấu trúc sẵn cho TLS impersonation (`wreq`).
2. **Bắt video & stream kiểu IDM:** Sniffer `.m3u8` (HLS), `.mpd` (DASH), `.mp4`/`.webm` trong Extension MV3, nút nổi tải video, tích hợp pipeline `yt-dlp` + `ffmpeg` / `N_m3u8DL-RE`.
3. **Tiện ích quản lý & tải hàng loạt:** Batch wildcard (`[01..50]`), Site/Gallery Grabber, Clipboard Monitor, tự phân loại thư mục thông minh theo **MIME type trước -> đuôi file sau** (sửa lỗi link không đuôi bị xếp vào "Other"), hàng đợi/hẹn giờ/tự tắt máy khi xong.
4. **Đa giao thức:** Kiến trúc trait `ProtocolHandler` sẵn sàng mở rộng BitTorrent/Magnet (`librqbit`), FTP/SFTP, nhiều mirror song song.
5. **Trải nghiệm Windows mượt kiểu IDM:** Desktop shell Tauri v2 nhẹ (~vài MB), popup bắt link tức thì, system tray, drop zone, dark/light theme.

---

## So sánh nhanh với các công cụ phổ biến

| Tiêu chí | IDM (Đóng) | SwiftDL | AB-DM | Gopeed | aria2 | **VortexDL (Mục tiêu)** |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| Mã nguồn & License | Đóng | MIT (Rust+Tauri) | Apache-2.0 (Kotlin) | GPL-3.0 (Go+Flutter) | GPL-2.0 (C++) | **MIT (Rust+Tauri)** |
| Phân mảnh động (Work-stealing) | Có | Có | Có | Có | Có | **Có + Requeue an toàn** |
| Tự tải tiếp khi mất mạng dài | Tốt | Yếu (~39.5s là chết) | Khá | Khá | Rất tốt (`--max-tries=0`) | **Tier-0 (Vô hạn + Watchdog)** |
| Refresh Address (403 link hết hạn) | Xuất sắc | Rất yếu (khớp cứng URL) | Có | Hạn chế | Thủ công | **Thiết kế lõi theo ETag/Size** |
| Bắt Video / HLS / DASH | Xuất sắc | Cơ bản (`yt-dlp`) | Cơ bản | Khá | Không | **MV3 Sniffer + `yt-dlp`/`ffmpeg`** |
| BitTorrent / Magnet | Không | Không | Không | Có | Có | **Lộ trình Phase 5 (`librqbit`)** |
| Tiêu thụ RAM / Dung lượng | Rất nhẹ | Rất nhẹ | Trung bình (JVM) | Nhẹ | Cực nhẹ (CLI) | **Rất nhẹ (Native Rust + WebView2)** |

---

## Cấu trúc Repository

```text
vortexdl/
├── Cargo.toml                         # Rust workspace (vortex-core, vortex-service, vortex-cli)
├── LICENSE                            # MIT License
├── crates/
│   ├── vortex-core/                   # Engine tải lõi, resilience, segment table, checkpointing
│   ├── vortex-service/                # SQLite WAL, DownloadManager, OS Network Monitor, Local Bridge
│   └── vortex-cli/                    # CLI & headless daemon (`inspect`, `download`, `daemon`)
├── apps/
│   └── desktop/                       # Ứng dụng Desktop Tauri v2 + React/TypeScript (Phase 2)
├── extensions/
│   └── browser-mv3/                   # Extension Manifest V3 (sniffer + popup UI + Refresh Bridge)
└── docs/
    ├── research/
    │   ├── OSS_TEARDOWN_MATRIX.md     # Mổ xẻ 9 dự án OSS (điểm mạnh học hỏi & điểm yếu cần tránh)
    │   └── SWIFTDL_FORENSICS.md       # Phân tích tận gốc mã nguồn SwiftDL & nguyên nhân rớt mạng chết tải
    └── architecture/
        ├── ARCHITECTURE.md            # Kiến trúc phân lớp & hợp đồng Bridge REST/WS
        ├── RESILIENCE_SPEC.md         # Đặc tả máy trạng thái Tier-0 Auto-Resume
        └── ROADMAP.md                 # Lộ trình phát triển 5 giai đoạn
```

---

## Quickstart

### 1. Build & cài ứng dụng Desktop (khuyên dùng — 1 click mỗi ngày)

```powershell
# Build frontend + app release (tự bật feature custom-protocol để UI nhúng thẳng vào .exe)
powershell -ExecutionPolicy Bypass -File scripts\build.ps1

# Cài cho user hiện tại: copy vào %LOCALAPPDATA%\Programs\VortexDL,
# tạo shortcut Desktop + Start Menu, đăng ký mục "Apps & features" để gỡ cài đặt
powershell -ExecutionPolicy Bypass -File scripts\install.ps1

# (tuỳ chọn) tự khởi động cùng Windows
powershell -ExecutionPolicy Bypass -File scripts\install.ps1 -StartWithWindows
```

Sau đó mở **VortexDL** từ shortcut. Gỡ cài đặt bằng `Apps & features` hoặc:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\uninstall.ps1            # giữ dữ liệu tải
powershell -ExecutionPolicy Bypass -File scripts\uninstall.ps1 -PurgeData  # xoá luôn DB/cache
```

> ⚠️ **Đừng chạy `cargo run` trong `src-tauri` để mở app.** Profile debug của Tauri trỏ webview vào
> Vite dev server (`http://localhost:1420`); nếu Vite không chạy bạn sẽ chỉ thấy trang
> `ERR_CONNECTION_REFUSED`. Muốn dev có hot-reload thì dùng `scripts\dev.ps1`.

Desktop App tự khởi chạy SQLite WAL, OS Network Monitor (đánh thức tức thì khi có mạng lại),
System Tray, và Local Bridge tại `http://127.0.0.1:17171`.

Để tải video, mở **Cài đặt → Công cụ video → Tải công cụ** (yt-dlp/ffmpeg), hoặc nhập đường dẫn có sẵn. ffmpeg trên PATH được dùng lại. Sau đó bấm **Tải video** (hoặc dán/kéo thả thẳng link video vào cửa sổ app), chờ metadata và chọn định dạng; hỗ trợ **nhúng phụ đề (vi/en)**, **trích xuất MP3**, **quét Playlist** chọn lọc hàng loạt, và tự động **WaitingForNetwork / tự tải tiếp** khi rớt mạng giữa chừng. Tác vụ video có badge YT-DLP, hỗ trợ pause/resume và xuất hiện chung danh sách tải. Nội dung DRM chưa hỗ trợ.

### Nâng cấp cốt lõi v0.3.0

- **Đa kết nối TCP thực sự & Tên file chuẩn RFC 5987:** Mỗi worker HTTP dùng connection pool riêng để mở nhiều socket TCP độc lập kể cả qua CDN HTTP/2; giải mã chính xác `filename*=UTF-8''...` và tự cập nhật tên file khi probe xong.
- **Bảo mật Local Bridge:** Chặn mọi `Origin` web lạ trên `127.0.0.1:17171` (trả `403 Forbidden`), chỉ cho phép extension trình duyệt, Tauri WebView và `localhost`/`127.0.0.1`.
- **Trải nghiệm Windows gốc:** Single-instance focus cửa sổ đang chạy, thanh tiến trình Windows Taskbar, hộp thoại xác nhận xoá (chỉ xoá danh sách / xoá kèm file trên ổ đĩa), dán `Ctrl+V` hoặc kéo thả URL thông minh, Mirror URLs dự phòng, Copy URL, Proxy HTTP/SOCKS5 tuỳ chỉnh, và lưu theme Dark/Light.

### Tiện ích nâng cao

- **Hẹn giờ:** ô giờ máy tính trong Thêm URL, chip ⏰ cho phép huỷ. Giữ app chạy (có thể thu xuống tray); tác vụ đã đến hạn được phục hồi khi mở lại. Bấm tải tiếp thủ công sẽ bắt đầu ngay và xoá lịch.
- **SHA-256 mong đợi:** nhập 64 ký tự hex (hoặc `sha256:`) cho HTTP/video. Tự tính hash, hiện **SHA OK** hoặc **SHA sai**; sai hash chuyển Failed và giữ file cuối để kiểm tra.
- **Cài đặt → Tiện ích nâng cao:** bật clipboard (chỉ gợi ý Thêm/Bỏ qua, không tự tải), tự giải nén ZIP bằng Windows PowerShell, thông báo Windows và hành động khi hàng đợi hoàn tất.
- **Tắt/ngủ/ngủ đông:** đếm ngược một lần mỗi phiên, chỉ sau khi có task mới hoàn tất; NeedsRefresh và tác vụ đang xử lý chặn hành động. Banner có Huỷ/Thực hiện ngay. Hành động chạy thật khi bạn chủ động chọn trong Cài đặt; các bài kiểm thử tự động chạy ở chế độ mô phỏng (`VORTEXDL_TEST_MODE=1`), và có thể ép mô phỏng thủ công bằng `VORTEXDL_ALLOW_POWER_ACTION=0`.
- **Tải hàng loạt → Quét trang:** lấy href/src của HTML tĩnh, resolve link tương đối, lọc đuôi, chọn link để thêm/tải. Không chạy JavaScript, không crawl trang con; giới hạn 500 link và HTML 8 MiB/30 giây.

### 2. Cài Extension trình duyệt MV3 (Chrome / Edge / Brave)

1. Mở `chrome://extensions` (hoặc `edge://extensions`) và bật **Developer mode**.
2. Chọn **Load unpacked** -> trỏ tới thư mục `extensions/browser-mv3`.

### 3. Dev mode (hot reload) & CLI

```powershell
# Vite dev server + Tauri app (HMR), tự chờ dev server sẵn sàng
powershell -ExecutionPolicy Bypass -File scripts\dev.ps1

# CLI & kiểm thử
cargo test --workspace
cargo run -p vortex-cli -- --help
cargo run -p vortex-cli -- inspect https://speed.hetzner.de/100MB.bin
cargo run -p vortex-cli -- download https://speed.hetzner.de/100MB.bin -o ./100MB.bin -c 8
cargo run -p vortex-cli -- daemon --port 17171
```

---

## Tài liệu chuyên sâu

- [Ma trận mổ xẻ 9 dự án OSS](docs/research/OSS_TEARDOWN_MATRIX.md)
- [Phân tích pháp y mã nguồn SwiftDL](docs/research/SWIFTDL_FORENSICS.md)
- [Kiến trúc hệ thống VortexDL](docs/architecture/ARCHITECTURE.md)
- [Đặc tả khả năng phục hồi mạng Tier-0](docs/architecture/RESILIENCE_SPEC.md)
- [Lộ trình phát triển 5 Phase](docs/architecture/ROADMAP.md)
