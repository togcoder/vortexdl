# VortexDL Desktop (`apps/desktop`)

Ứng dụng desktop **Tauri v2 + React + TypeScript** trên Windows (và đa nền tảng), kết nối trực tiếp với `vortex-core` và `vortex-service`.

## Tính năng đã triển khai (Phase 2)
- **Backend (`src-tauri`):** Nhúng `DownloadManager` + SQLite WAL (`vortexdl.db`), OS Network Monitor (tự đánh thức tác vụ `WaitingForNetwork` ngay khi mạng hồi phục), Local HTTP/WebSocket Bridge (`127.0.0.1:17171`), System Tray (`Show`, `Resume All`, `Pause All`, `Quit`), đóng cửa sổ thu gọn xuống Tray.
- **Giao diện (`src/`):** Theme Dark/Light, lọc theo danh mục MIME-first, tìm kiếm, **Bản đồ phân mảnh động (Segment Map)** theo thời gian thực, Popup thêm tải mới kèm probe thông tin file, tải hàng loạt Wildcard (`[01..20]`), gia hạn link hết hạn (`Refresh Address`), và danh sách Media bắt được từ Extension MV3.

## Chạy thử & Build

Từ thư mục gốc repo:

```powershell
# Build release + cài đặt (shortcut Desktop/Start Menu) — cách dùng hằng ngày
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
powershell -ExecutionPolicy Bypass -File scripts\install.ps1

# Dev nóng (Vite + Tauri, HMR)
powershell -ExecutionPolicy Bypass -File scripts\dev.ps1
```

Build thủ công tương đương:

```powershell
cd apps/desktop
npm install
npm run build
cd src-tauri
cargo build --release --features custom-protocol
```

> Bắt buộc có `--features custom-protocol` cho bản chạy thật: thiếu feature này Tauri coi là
> dev build, webview sẽ điều hướng tới `devUrl` (`http://localhost:1420`) thay vì nạp UI đã nhúng
> trong `.exe` — đó chính là lỗi `ERR_CONNECTION_REFUSED` khi mở bản debug.
