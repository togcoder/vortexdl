# Ma trận mổ xẻ 9 dự án mã nguồn mở (OSS Teardown Matrix)

Tài liệu này tổng hợp kết quả khảo sát 9 dự án mã nguồn mở tiêu biểu liên quan đến tải xuống, bắt luồng đa phương tiện và điều khiển trình duyệt (cập nhật dữ liệu GitHub tại thời điểm tháng 12/2026) để chắt lọc các mô hình kiến trúc tốt nhất cho **VortexDL**.

---

## Chính sách bản quyền Clean-Room (Clean-Room Licensing Policy)

**VortexDL** phát hành theo giấy phép **MIT**. Để đảm bảo hoàn toàn sạch sẽ về mặt pháp lý và bản quyền:

1. **Không sao chép mã nguồn từ các dự án GPL (`gopeed`, `aria2`, `xdm`, `cat-catch`).** Chúng ta chỉ nghiên cứu *ý tưởng kiến trúc, giao thức công khai, và hành vi hệ thống* rồi tự cài đặt mới hoàn toàn bằng Rust / TypeScript / JavaScript.
2. **Tích hợp công cụ ngoài qua ranh giới tiến trình (Process/CLI Boundary):** Các công cụ mạnh như `yt-dlp` (Unlicense), `ffmpeg` (LGPL/GPL tuỳ bản build người dùng cài), hoặc `N_m3u8DL-RE` (MIT) được gọi dưới dạng external binary / sidecar qua CLI & stdout/stderr JSON, không link tĩnh mã GPL vào `vortex-core`.
3. **Chỉ dùng các crate Rust giấy phép thoáng (`MIT` / `Apache-2.0` / `ISC`):** như `tokio`, `reqwest`, `rustls`, `serde`, `librqbit`, `tauri`.

---

## Hồ sơ chi tiết 9 dự án tham chiếu

### 1. `harshsinghsv/swiftdl` (~891★ | Rust + Tauri | MIT)
- **Điểm mạnh cần kế thừa:**
  - Stack gọn nhẹ: Rust engine + Tauri WebView2 cho bộ cài cực nhỏ (~6 MB) và tiêu thụ RAM thấp.
  - Kiến trúc **Zero-Merge**: Pre-allocate `.part` bằng `set_len(size)` và ghi trực tiếp từng segment theo byte offset (`seek_write` trên Windows / `write_all_at` trên Unix), loại bỏ hoàn toàn bước ghép file tốn I/O cuối phiên.
  - **Dynamic Work-Stealing**: Khi một luồng xong sớm, tự cắt nửa cuối của segment còn dài nhất để giữ toàn bộ kết nối bận rộn tới cuối file.
- **Điểm yếu cần tránh:**
  - Giới hạn `MAX_RETRIES = 8` (~39.5 giây) khiến rớt mạng quá 40s là chết cứng cả tác vụ.
  - Không có `WaitingForNetwork`, không retry lúc `probe()`, không có low-speed stall watchdog, không xử lý riêng `403/401` (hết hạn link) hay `429` (`Retry-After`).
  - Khớp cứng URL khi resume (`state.matches(&req.url, ...)`) nên không Refresh Address được khi token CDN hết hạn.
  - Phân loại sai link video không đuôi file (issue #36), thiếu hàng loạt tiện ích quản lý kiểu IDM. *(Xem chi tiết tại [SWIFTDL_FORENSICS.md](SWIFTDL_FORENSICS.md)).*

### 2. `amir1376/ab-download-manager` (~19.8k★ | Kotlin + Compose Multiplatform | Apache-2.0)
- **Điểm mạnh cần kế thừa:**
  - **Trải nghiệm người dùng gần IDM nhất trong giới OSS:** Giao diện desktop sạch sẽ, bảng tiến trình phân khúc trực quan, hàng đợi (Queue), trình hẹn giờ (Scheduler), phân loại danh mục tốt.
  - **Localhost HTTP Bridge (`127.0.0.1`) ổn định:** Thay vì Native Messaging Host dễ gãy trên đa hệ điều hành/trình duyệt fork, extension gửi payload (URL, cookies, headers, metadata) qua HTTP local server tới ứng dụng desktop.
  - **Refresh Download URL khi hết hạn:** Tách biệt thông tin file & danh sách part khỏi link tải tạm thời, cho phép cập nhật link mới mà giữ nguyên phần đã tải.
  - **Transactional / Atomic Storage:** Tách riêng DB danh sách tải, trạng thái part, queue và dùng `TransactionalFileSaver` tránh hỏng dữ liệu khi mất điện/crash.
- **Điểm yếu cần tránh:**
  - Chạy trên JVM/Compose tiêu tốn RAM nền cao hơn native Rust + Tauri và bộ cài nặng hơn.
  - Chưa có BitTorrent tích hợp sẵn như Gopeed.

### 3. `GopeedLab/gopeed` (~29.7k★ | Go + Flutter | GPL-3.0)
- **Điểm mạnh cần kế thừa:**
  - **Tách rời hoàn toàn Core Backend và UI Frontend:** Core là một service độc lập giao tiếp qua REST API + WebSocket (+ MCP endpoint), giúp cùng một lõi phục vụ được cả Desktop UI, CLI, Web UI, và Browser Extension.
  - **Hệ thống Protocol Handler dạng module:** Hỗ trợ đồng bộ HTTP, HLS/m3u8, BitTorrent/Magnet, FTP, eD2K trong một giao diện thống nhất.
  - **Hệ thống Extension nội bộ (Goja JS runtime):** Cho phép viết script giải mã link trang web bằng `manifest.json` và các hook vòng đời (`onResolve`, `onStart`, `onError`, `onDone`) — ý tưởng rất hay cho Site/Page Parser ở giai đoạn sau.
- **Điểm yếu cần tránh:**
  - Giấy phép GPL-3.0 (không thể dùng trực tiếp mã nguồn trong dự án MIT).
  - Bắt luồng video từ trình duyệt và UX Windows kiểu IDM (floating video button, Refresh Address mượt) chưa bằng IDM/XDM.

### 4. `aria2/aria2` (~43.8k★ | C++ | GPL-2.0)
- **Điểm mạnh cần kế thừa:**
  - **Tiêu chuẩn vàng về độ lì khi tải qua mạng yếu:** Hỗ trợ `--max-tries=0`, `--retry-wait`, và đặc biệt là `--lowest-speed-limit` (tự phát hiện kết nối bị treo/bóp băng thông tốc độ gần 0 để ngắt và nối lại).
  - **Multi-mirror + Metalink + BitTorrent/HTTP kết hợp:** Tự động xoay mirror khi một nguồn chậm hoặc lỗi.
  - **JSON-RPC / XML-RPC:** Chuẩn giao tiếp headless cực kỳ ổn định cho automation và WebUI.
- **Điểm yếu cần tránh:**
  - Không có GUI gốc, không tự bắt video/HLS/DASH hay giải mã stream web hiện đại.

### 5. `subhra74/xdm` (~9.1k★ | Kotlin / Java | GPL-3.0)
- **Điểm mạnh cần kế thừa:**
  - **Bắt video đa phương tiện trực diện trên trình duyệt:** Hơn 10 năm kinh nghiệm thiết kế popup "Download Video" góc trình duyệt, tích hợp trực tiếp `ffmpeg` và `yt-dlp` để gom nhiều định dạng chất lượng (1080p/4K + audio tách rời) thành một lựa chọn gọn cho người dùng.
  - Theo dõi clipboard, hẹn giờ tắt máy, tự kiểm tra cập nhật định dạng video.
- **Điểm yếu cần tránh:**
  - Kiến trúc cũ phụ thuộc JVM nặng nề; giao diện desktop thiếu hiện đại so với AB-DM hay Tauri.

### 6. `nilaoda/N_m3u8DL-RE` (~9.2k★ | C# (.NET) | MIT)
- **Điểm mạnh cần kế thừa:**
  - **Vua xử lý Stream HLS (`.m3u8`), DASH (`.mpd`), ISM:** Tải đa luồng từng phân đoạn `.ts`/`.m4s`, tự giải mã AES-128 / thông số key được cung cấp, tự động mux audio + video + phụ đề qua `ffmpeg` thành `.mp4`/`.mkv` chuẩn chỉnh, hỗ trợ ghi Live Stream.
  - Giấy phép **MIT**, có thể học hỏi thuật toán phân giải playlist M3U8/MPD hoặc gọi trực tiếp như một backend stream chuyên sâu.
- **Điểm yếu cần tránh:**
  - Là công cụ CLI thuần, không phải trình quản lý tải HTTP đa dụng hay quản lý hàng đợi desktop.

### 7. `xifangczy/cat-catch` (~23.6k★ | JavaScript MV3 | GPL-3.0)
- **Điểm mạnh cần kế thừa:**
  - **Kiến trúc Sniffer chuẩn Manifest V3 (MV3) tốt nhất hiện nay:** Giải quyết triệt để bài toán Service Worker bị ngủ sau ~5 phút bằng cách lưu trạng thái tab vào `chrome.storage.session`.
  - Kết hợp `webRequest.onSendHeaders` / `onResponseStarted` + `declarativeNetRequest` để bắt chính xác `.m3u8`, `.mpd`, `.mp4`, WebM cùng đầy đủ `Referer`, `Cookie`, `User-Agent`, `Origin` mà không vi phạm chính sách MV3.
  - Chống trùng lặp (deduplication) theo từng tab, hiển thị kích thước/MIME và đẩy thẳng sang trình tải desktop.
- **Điểm yếu cần tránh:**
  - Chỉ là extension trình duyệt, không có engine tải nặng và lưu trữ đĩa cục bộ đủ mạnh.

### 8. `ikatson/rqbit` (~2.0k★ | Rust + Tauri | Apache-2.0 / MIT-compatible)
- **Điểm mạnh cần kế thừa:**
  - **Engine BitTorrent thuần Rust (`librqbit`) tốt nhất hệ sinh thái Rust:** Hỗ trợ DHT, LSD, magnet link, tải tuần tự (sequential streaming), chọn lọc từng file trong torrent, tích hợp sẵn kiến trúc Rust + Tauri rất sạch.
  - Tái sử dụng trực tiếp `librqbit` ở Phase 5 giúp VortexDL có BitTorrent gốc mà không cần gọi binary ngoài hay dính GPL.
- **Điểm yếu cần tránh:**
  - Chỉ chuyên về BitTorrent, không xử lý HTTP segmented hay video sniffer.

### 9. `yt-dlp/yt-dlp` (~214.8k★ | Python | Unlicense)
- **Điểm mạnh cần kế thừa:**
  - Hệ sinh thái extractor khổng lồ (1000+ trang web video/audio), xử lý cookie, PO token, chữ ký động YouTube/TikTok/Bilibili/Twitch, trích xuất phụ đề, chapter, metadata, SponsorBlock.
  - Giao tiếp qua `--dump-json` + `--newline --progress-template` cực kỳ sạch cho sidecar orchestration.
- **Điểm yếu cần tránh:**
  - Tốc độ tải HTTP thô cho file lớn thông thường không bằng engine phân mảnh Rust trực tiếp; nên dùng `yt-dlp` để **extract stream URLs/metadata** (hoặc tải các site DRM-free đặc thù), sau đó ưu tiên đưa URL trực tiếp về `vortex-core` hoặc phối hợp cùng `ffmpeg`.

---

## Bảng tổng hợp so sánh kiến trúc & tính năng

| Dự án | Ngôn ngữ / UI | License | Dynamic Split | Auto-Resume mạng yếu | Refresh Link 403 | Video / HLS Sniffer | BitTorrent | Batch / Grabber |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **SwiftDL** | Rust + Tauri | MIT | Có | Kém (chết sau ~39.5s) | Kém | `yt-dlp` cơ bản | Không | Sơ khai |
| **AB-DM** | Kotlin + Compose | Apache-2.0 | Có | Khá | Có | Extension cơ bản | Không | Trung bình |
| **Gopeed** | Go + Flutter | GPL-3.0 | Có | Khá | Hạn chế | HLS cơ bản + JS ext | Có | Trung bình |
| **aria2** | C++ (CLI/RPC) | GPL-2.0 | Có | Xuất sắc | Thủ công | Không | Có | URL list |
| **XDM** | Kotlin/Java | GPL-3.0 | Có | Khá | Có | Mạnh (Browser + ffmpeg) | Không | Có |
| **N_m3u8DL-RE** | C# (.NET CLI) | MIT | Segment-based | Tốt cho HLS/DASH | Kèm CLI args | Chuyên sâu HLS/MPD | Không | Không |
| **cat-catch** | JS (MV3 Ext) | GPL-3.0 | N/A (Sniffer) | N/A | N/A | Xuất sắc (MV3) | Không | Batch tab media |
| **rqbit** | Rust + Tauri | Permissive | Piece-based | Tốt (P2P) | N/A | Không | Xuất sắc | Không |
| **yt-dlp** | Python CLI | Unlicense | Frag/Native | Khá (`--retries`) | Re-extract | 1000+ sites | Không | Playlist |
| **VortexDL** | **Rust + Tauri v2** | **MIT** | **Có + Requeue** | **Tier-0 (Vô hạn + Watchdog)** | **Lõi ETag/Size** | **MV3 Sniffer + yt-dlp + ffmpeg** | **Phase 5 (`librqbit`)** | **Batch + Grabber + Queue** |

---

## Kết luận chắt lọc cho VortexDL

1. **Lõi mạng & ổ đĩa:** Giữ kiến trúc **Zero-Merge + Dynamic Work-Stealing** bằng Rust từ *SwiftDL*, nhưng thay toàn bộ máy trạng thái, cơ chế retry, stall watchdog và lưu checkpoint nguyên tử theo tư duy của *aria2* + *AB-DM*.
2. **Giao tiếp Extension <-> App:** Dùng **Localhost HTTP + WebSocket Bridge** giống *AB-DM* & *Gopeed*, kết hợp kỹ thuật bắt luồng **MV3 Service Worker + `chrome.storage.session` + `declarativeNetRequest`** học từ *cat-catch*.
3. **Media & Stream:** Kết hợp **`yt-dlp` sidecar + `ffmpeg` + khả năng xử lý HLS/DASH** theo mô hình *XDM* & *N_m3u8DL-RE*.
4. **Đa giao thức tương lai:** Nhúng **`librqbit`** (*rqbit*) cho BitTorrent/Magnet để giữ toàn bộ core sạch sẽ bằng Rust và giấy phép thoáng (MIT).
