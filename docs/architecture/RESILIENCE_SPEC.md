# Đặc tả khả năng phục hồi mạng Tier-0 (Resilience Specification)

Đây là **bất biến kiến trúc quan trọng nhất (Tier-0 Invariant)** của VortexDL: **Mất kết nối giữa chừng không bao giờ được làm hỏng dữ liệu hay làm chết tác vụ tải.**

---

## 1. Máy trạng thái tác vụ (Download State Machine)

```mermaid
stateDiagram-v2
    [*] --> Queued
    Queued --> Probing: start()
    Probing --> WaitingForNetwork: TransientNetwork / DNS fail
    Probing --> NeedsRefresh: 401 / 403 / 410
    Probing --> Downloading: 200 / 206 OK

    Downloading --> WaitingForNetwork: Socket drop / Timeout / Stall watchdog
    WaitingForNetwork --> Probing: Backoff elapsed (pre-allocation)
    WaitingForNetwork --> Downloading: Backoff elapsed / OS Network Up

    Downloading --> NeedsRefresh: 401 / 403 / 410 (URL expired)
    NeedsRefresh --> Probing: User provides refreshed URL

    Downloading --> Paused: User pause / App shutdown
    WaitingForNetwork --> Paused: User pause
    Paused --> Probing: User resume (restores .part + .vortex.json)

    Downloading --> Verifying: remaining_bytes == 0
    Verifying --> Completed: Checksum OK & atomic rename
    Verifying --> Failed: Checksum mismatch

    Probing --> Failed: FatalHttp (404/451) / RemoteFileChanged
    Downloading --> Failed: DiskFull / Max fatal server retries
```

---

## 2. Bảng phân loại lỗi (Error Taxonomy)

Mỗi lỗi mạng hoặc mã HTTP được phân loại chính xác thành một trong 8 nhóm:

| Nhóm lỗi (`ErrorClass`) | Tín hiệu nhận diện | Hành động của Engine | Có tính vào ngân sách chết? |
| :--- | :--- | :--- | :--- |
| `TransientNetwork` | Lỗi connect, DNS, reset connection, broken pipe, unexpected EOF, stream read timeout, low-speed stall | Trả segment về hàng đợi (`requeue`), chuyển `WaitingForNetwork`, chờ backoff có jitter và thử lại | **Không** (mặc định chờ vô hạn nếu `max_network_wait = None`) |
| `RateLimited(Option<Duration>)` | HTTP `429` | Đọc `Retry-After`, giảm 50% số luồng đồng thời (`AdaptiveConcurrency::scale_down`), `requeue` segment | Giới hạn riêng cao hoặc chờ theo `Retry-After` |
| `ServerTemporary(Option<Duration>)` | HTTP `500`, `502`, `503`, `504`, `408` | Tôn trọng `Retry-After` nếu có, giảm nhẹ concurrency với `503`, `requeue` segment và thử lại | Có (`max_server_retries`, reset về 0 khi có byte mới chảy) |
| `AuthOrLinkExpired` | HTTP `401`, `403`, `410` | Lưu checkpoint nguyên tử ngay lập tức, dừng các worker anh em, giữ nguyên `.part`, thoát về `NeedsRefresh` | Không retry vô ích — chờ Refresh Address |
| `RangeNotSupported` | HTTP `200` khi yêu cầu `Range` lúc resume / hoặc `Content-Range` sai lệch | Không ghi đè làm hỏng `.part` hiện tại; báo rõ server không còn cho resume | Dừng bảo vệ dữ liệu |
| `RemoteFileChanged` | `size` mới khác `size` cũ, hoặc `ETag`/`Last-Modified` thay đổi | Không ghi đè `.part` cũ; báo lỗi `RemoteFileChanged` để người dùng chọn tải lại | Dừng bảo vệ dữ liệu |
| `DiskFull` | `StorageFull` / `ENOSPC` / Windows `ERROR_DISK_FULL` | Lưu checkpoint, dừng toàn bộ worker ngay lập tức | Dừng ngay, không retry |
| `FatalHttp(u16)` | HTTP `404`, `400`, `414`, `451`, v.v. | Dừng và chuyển `Failed` | Dừng ngay |

---

## 3. Chính sách ngân sách kép (Dual-Budget Policy)

Khác với SwiftDL chỉ có một biến `MAX_RETRIES = 8`, `ResiliencePolicy` của VortexDL dùng hai cơ chế độc lập:

1. **Ngân sách lỗi mạng tạm thời (`max_network_wait: Option<Duration>`):**
   - Mặc định trong thực tế: `None` (chờ **vô hạn** cho tới khi có mạng lại hoặc người dùng bấm Pause/Cancel).
   - Backoff: tăng theo cấp số nhân từ `network_backoff_base` (ví dụ `1s`) đến trần `network_backoff_max` (ví dụ `15s`) + **±20% jitter** để tránh thundering herd.
   - Bất cứ khi nào có ít nhất 1 byte được ghi thành công xuống đĩa, bộ đếm retry và `last_error` đều được reset sạch sẽ.
2. **Ngân sách lỗi server cứng (`max_server_retries: u32`):**
   - Áp dụng cho `ServerTemporary` (`5xx`). Mặc định `16` lần liên tiếp *không tải thêm được byte nào* (cũng được reset về 0 ngay khi stream có tiến triển).

---

## 4. Thuật toán Adaptive Concurrency

- Mỗi tác vụ giữ một `AdaptiveConcurrency` với `initial_connections` (ví dụ 8 hoặc 16) và `active_target` nguyên tử (`AtomicUsize`).
- Khi bất kỳ worker nào gặp `429` hoặc `503`:
  - Gọi `on_rate_limit()`: `active_target = (active_target / 2).max(1)`.
  - Các worker dư thừa khi hoàn thành chunk hiện tại hoặc sau backoff sẽ tự rút lui nhẹ nhàng thay vì nã request dồn dập.
- Khi các worker tải ổn định liên tiếp không lỗi qua một cửa sổ xác nhận (`recovery_threshold` lần đọc/segment thành công):
  - Gọi `on_success()`: tăng dần `active_target` từng `+1` trở lại tối đa bằng `initial_connections`.

---

## 5. Low-Speed Stall Watchdog

Để khắc phục triệt để bệnh "đứng ở 99% vì kết nối nhỏ giọt 50 bytes/giây":
- Mỗi worker đọc stream trong vòng lặp có cửa sổ giám sát:
  - Mỗi lần gọi `stream.next()` bị bao bởi `tokio::time::timeout(policy.read_timeout, ...)`.
  - Đồng thời cứ mỗi `stall_window` (ví dụ `10s`), kiểm tra lượng byte đọc được trong cửa sổ đó. Nếu tốc độ trung bình `< min_speed_bps` (ví dụ `< 4 KiB/s` khi không bị speed limiter bóp thấp hơn mức này):
    - Đóng kết nối TCP hiện tại.
    - Trả phần segment chưa tải `[pos, end)` về `SegmentTable` qua `requeue()`.
    - Kích hoạt mở kết nối mới (hoặc chuyển sang `WaitingForNetwork` nếu toàn bộ kết nối đều đứt).

---

## 6. Cơ chế Refresh Download Address (`FileIdentity`)

Để thay thế URL hết hạn mà **không mất dù chỉ 1 byte đã tải**:
- File checkpoint `.vortex.json` lưu:
  ```json
  {
    "url": "https://cdn.example.com/file.zip?token=old",
    "identity": {
      "size": 1073741824,
      "etag": "\"abc123\"",
      "last_modified": "Wed, 10 Dec 2026 08:00:00 GMT"
    },
    "segments": [[10485760, 134217728], [268435456, 536870912]],
    "updated_at": "2026-12-12T05:30:00Z"
  }
  ```
- Khi resume với URL mới `?token=new`:
  - Engine gọi `probe_with_retry()` tới URL mới.
  - Kiểm tra `saved.identity.is_compatible(&remote_identity)`:
    - Bắt buộc `size` khớp chính xác.
    - Nếu cả hai đều có `etag` -> phải khớp (bỏ qua khác biệt strong/weak `W/` nếu cần hoặc so sánh chuẩn).
    - Nếu không có `etag` nhưng cả hai có `last_modified` -> phải khớp.
    - **KHÔNG** yêu cầu `url` phải giống nhau!
  - Nếu tương thích -> giữ nguyên toàn bộ file `.part`, cập nhật `url` mới vào checkpoint và tiếp tục tải ngay các segment còn thiếu.

---

## 7. Atomic Checkpointing & Dọn dẹp tay cầm file trên Windows

Trên Windows, `std::fs::rename(part, dest)` sẽ lỗi `Access Denied` nếu còn bất kỳ handle `File` nào đang mở `.part`.
1. Khi tải xong (`remaining_bytes == 0`), gọi `file.sync_all()`, **drop hoàn toàn `Arc<Shared>`** (đóng hẳn `File` handle) trước khi thực hiện rename `.part` -> `dest`.
2. Khi ghi checkpoint `.vortex.json`: luôn ghi ra `.vortex.json.tmp` -> `sync_all()` -> thay thế `.vortex.json` (trên Windows nếu đích đã tồn tại thì xử lý thay thế an toàn), đảm bảo tắt máy ngang cũng không bị file JSON rỗng hay cụt nửa chừng.
