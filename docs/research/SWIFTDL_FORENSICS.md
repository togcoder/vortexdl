# Phân tích pháp y mã nguồn SwiftDL (`harshsinghsv/swiftdl`)

Tài liệu này mổ xẻ trực tiếp mã nguồn thật của `harshsinghsv/swiftdl` (cụ thể trong `crates/engine/src/download.rs`, `crates/engine/src/segment.rs` và danh sách GitHub Issues đang mở/đã đóng) để chỉ rõ **tại sao trải nghiệm thực tế gây thất vọng** — đặc biệt là lỗi **mất kết nối giữa chừng không tự tải tiếp**.

---

## 1. Những gì SwiftDL làm đúng (Cần giữ lại)

1. **`Segment` khóa chung `(pos, end)` trong một `Mutex` (`crates/engine/src/segment.rs`):**
   - `write(&file, data)` và `split(min_half)` dùng chung một mutex nên một luồng vừa ghi vừa bị cắt đuôi (work-stealing) không bao giờ ghi đè byte của nhau.
2. **Zero-Merge Preallocation:**
   - Gọi `file.set_len(size)` từ đầu và ghi thẳng vào byte offset bằng `File::seek_write` (Windows) / `write_all_at` (Unix), không tốn thời gian ghép hàng chục part cuối phiên.
3. **Tauri + Rust:**
   - Giữ ứng dụng gọn nhẹ thay vì đóng gói cả nhân Chromium như Electron.

---

## 2. Phân tích tận gốc 8 lỗi thiết kế chí mạng của SwiftDL

### Lỗi #1: "Vách đá 39.5 giây" (`MAX_RETRIES = 8`) — Nguyên nhân số 1 khiến rớt mạng chết tải
Trong `crates/engine/src/download.rs`:
```rust
const MAX_RETRIES: u32 = 8;
// ...
failures += 1;
if failures > MAX_RETRIES {
    return Err(e);
}
let backoff = Duration::from_millis(250 * 2u64.pow(failures.min(5)));
tokio::time::sleep(backoff).await;
```
**Tính toán thực tế tổng thời gian chờ trước khi chết hẳn:**
- Lần 1: `250ms * 2 = 0.5s`
- Lần 2: `250ms * 4 = 1.0s`
- Lần 3: `250ms * 8 = 2.0s`
- Lần 4: `250ms * 16 = 4.0s`
- Lần 5: `250ms * 32 = 8.0s`
- Lần 6: `250ms * 32 = 8.0s`
- Lần 7: `250ms * 32 = 8.0s`
- Lần 8: `250ms * 32 = 8.0s`
- **Tổng cộng ≈ 39.5 giây!**

Mỗi khi Wi-Fi rớt 1 phút, modem khởi động lại (~90 giây), VPN ngắt kết nối đổi IP, hoặc laptop sleep rồi mở lại:
1. Chỉ cần 1 worker vượt quá 8 lần lỗi (chưa đầy 40 giây), nó trả về `Err(e)`.
2. Vòng lặp `workers.join_next().await` nhận `Err` -> thoát `tokio::select!` -> gọi `workers.shutdown().await` **giết toàn bộ các worker còn lại** và đánh dấu cả tác vụ thất bại!
3. Không hề có cơ chế tự động chờ mạng quay lại để tải tiếp.

### Lỗi #2: Không có trạng thái `WaitingForNetwork` & Không theo dõi sự kiện mạng OS
- SwiftDL không phân biệt được giữa **"máy đang mất mạng / DNS không phân giải được"** (`TransientNetwork`) với **"file trên server trả về 404 Not Found"** (`FatalHttp`).
- Hậu quả: Mất mạng cục bộ bị đốt hết quỹ retry trong 39.5 giây rồi vứt lỗi cho người dùng tự bấm tay. Nếu người dùng đang treo máy tải game 50 GB qua đêm và rớt mạng 2 phút, sáng dậy tác vụ đã chết cứng.

### Lỗi #3: `probe()` lúc khởi động và lúc resume KHÔNG có retry
Trong `download.rs`:
```rust
let remote = tokio::select! {
    r = probe(client, &req.url, &req.headers) => r?,
    _ = cancel.cancelled() => return Ok(Outcome::Paused),
};
```
Chỉ một cú chập chờn DNS hoặc TLS timeout ngay lúc mới bấm tải (hoặc lúc vừa bật lại máy) là `probe()` trả lỗi ngay lập tức, không thử lại dù chỉ 1 lần.

### Lỗi #4: Không có phân loại lỗi HTTP (`403` hết hạn link, `429` giới hạn tốc độ, `503`)
- Khi link CDN có chữ ký tạm thời (như Google Drive, Cloudflare R2, S3 presigned URL, MediaFire, Fshare...) hết hạn giữa chừng và trả `403 Forbidden` / `401 Unauthorized` / `410 Gone`: SwiftDL vẫn cố đấm ăn xôi retry thêm 8 lần vô ích suốt 40 giây rồi báo lỗi chung chung.
- Khi gặp `429 Too Many Requests` hoặc `503 Service Unavailable`: SwiftDL phớt lờ hoàn toàn header `Retry-After` và tiếp tục nã `N` kết nối song song vào server, khiến IP càng bị chặn nặng hơn.

### Lỗi #5: Không có Low-Speed Stall Watchdog
`reqwest` trong `build_client_opts` chỉ đặt `.read_timeout(Duration::from_secs(30))`.
- Nếu một kết nối TCP rơi vào trạng thái nửa mở (half-open) hoặc bị server bóp xuống 100 bytes/s (nhỏ giọt 1 packet mỗi 20 giây), `read_timeout(30s)` **không bao giờ kích hoạt**! Kết quả là toàn bộ tác vụ đứng ở 99% hàng tiếng đồng hồ vì 1 segment bị treo.

### Lỗi #6: Ép `.http1_only()` + `User-Agent` cứng `swiftdl/...` + TLS fingerprint mặc định
Trong `build_client_opts`:
```rust
.http1_only()
.user_agent(concat!("swiftdl/", env!("CARGO_PKG_VERSION")))
```
- Ép HTTP/1.1 có lý do tránh dùng chung congestion window HTTP/2 cho nhiều range, nhưng nhiều CDN hiện đại tối ưu hoặc yêu cầu ALPN `h2`, hoặc chặn thẳng client gửi `User-Agent: swiftdl/...` lạ hoắc cùng TLS JA3/JA4 mặc định của `reqwest`.
- Một trình tải hiện đại phải dùng User-Agent trình duyệt thực (hoặc giữ nguyên User-Agent + Cookie từ Browser Extension) và có tầng `HttpTransport` hỗ trợ cả HTTP/2 lẫn HTTP/1.1 hoặc TLS impersonation khi cần.

### Lỗi #7: Khớp cứng chuỗi URL khi Resume (`state.matches(&req.url, ...)`)
SwiftDL lưu nguyên `url` vào file trạng thái và bắt buộc URL mới phải giống hệt URL cũ khi resume.
- Trên thực tế, rất nhiều link tải có token dạng `?expires=...&sig=...`. Khi link cũ chết, người dùng lấy được link mới cùng một file (cùng `Content-Length`, cùng `ETag` / `Last-Modified`), nhưng SwiftDL từ chối resume và bắt tải lại từ 0%!

### Lỗi #8: Thiếu hàng loạt tiện ích thiết yếu kiểu IDM
Theo quan sát thực tế và các issue trên repo `harshsinghsv/swiftdl`:
- **Phân loại sai link không đuôi (Issue #36):** Chỉ nhìn đuôi URL nên link video/binary dạng `/download?id=123` dù có `Content-Type: video/mp4` vẫn bị xếp vào `"Other"`.
- **Thiếu tính năng quản lý nâng cao:** Chưa có Site/Gallery Grabber, Batch Wildcard hoàn chỉnh, hệ thống hàng đợi nhiều queue kết hợp lịch biểu + hành động sau khi tải (kiểm tra SHA-256, giải nén, tắt/ngủ máy), và không có BitTorrent/FTP.
- **Lưu trạng thái mỗi 1 giây ghi đè trực tiếp:** Chưa dùng cơ chế atomic temp-file swap + `sync_all` (hay SQLite WAL), dễ hỏng file `.swiftdl` nếu máy tắt nguồn đột ngột đúng lúc đang ghi.

---

## 3. Bảng ánh xạ: Lỗi SwiftDL -> Giải pháp dứt điểm trong VortexDL

| Vấn đề ở SwiftDL | Cách VortexDL giải quyết tận gốc |
| :--- | :--- |
| `MAX_RETRIES = 8` (~39.5s) -> chết tải khi mất mạng | **Dual-Budget Policy:** Mất mạng (`TransientNetwork`) chuyển sang `WaitingForNetwork` **kiên nhẫn vô hạn** (backoff tối đa 15s + jitter), tự động nối lại ngay khi có mạng. |
| `probe()` không retry | `probe_with_retry()` dùng chung chính sách mạng; tự fallback từ `HEAD` sang `GET Range: bytes=0-0` nếu server chặn `HEAD` (`405`/`403`/`501`). |
| Không xử lý `401/403/410` và `429` | **Error Taxonomy:** `401/403/410` dừng ngay worker, lưu checkpoint và chuyển `NeedsRefresh`; `429/503` đọc `Retry-After` + gọi `AdaptiveConcurrency::scale_down()`. |
| Treo 99% khi kết nối nhỏ giọt | **Stall Watchdog:** Theo dõi tốc độ trượt từng stream; dưới ngưỡng `min_speed_bps` quá `stall_window` -> ngắt stream, `requeue()` segment về pool và mở kết nối mới. |
| Khớp cứng chuỗi URL khi resume | **Decoupled `FileIdentity`:** Kiểm tra tương thích resume theo `size + etag / last_modified`, cho phép đổi URL có token mới mà vẫn giữ 100% dữ liệu `.part`. |
| Ghi đè file trạng thái thô | **Atomic Checkpointing:** Ghi sang `.vortex.json.tmp`, `sync_all()`, rồi thay thế nguyên tử `.vortex.json` (và nâng lên SQLite WAL ở Phase 2). |
| Phân loại file chỉ theo đuôi URL | **MIME-first `CategoryRules`:** Ưu tiên `Content-Type` + `Content-Disposition` filename trước, đuôi URL sau (dứt điểm lỗi Issue #36). |
| `.http1_only()` + `User-Agent: swiftdl/...` | Hỗ trợ HTTP/2 & HTTP/1.1 tự nhiên, User-Agent trình duyệt, forward đầy đủ `Cookie`/`Referer` từ MV3 Extension, tầng `HttpTransport` sẵn sàng cắm `wreq`. |
