# VortexDL Desktop (`apps/desktop`)

Ứng dụng desktop **Tauri v2 + React + TypeScript** trên Windows (và đa nền tảng), kết nối trực tiếp với `vortex-core` và `vortex-service`.

## Tính năng đã triển khai (Phase 2)
- **Backend (`src-tauri`):** Nhúng `DownloadManager` + SQLite WAL (`vortexdl.db`), OS Network Monitor (tự đánh thức tác vụ `WaitingForNetwork` ngay khi mạng hồi phục), Local HTTP/WebSocket Bridge (`127.0.0.1:17171`), System Tray (`Show`, `Resume All`, `Pause All`, `Quit`), đóng cửa sổ thu gọn xuống Tray.
- **Giao diện (`src/`):** Theme Dark/Light, lọc theo danh mục MIME-first, tìm kiếm, **Bản đồ phân mảnh động (Segment Map)** theo thời gian thực, Popup thêm tải mới kèm probe thông tin file, tải hàng loạt Wildcard (`[01..20]`), gia hạn link hết hạn (`Refresh Address`), và danh sách Media bắt được từ Extension MV3.

## Chạy thử & Build

```powershell
cd apps/desktop
npm install
npm run build
cd src-tauri
cargo run
```

Hoặc chạy chế độ dev nóng (Vite + Tauri):
```powershell
cd apps/desktop
npm run dev
# Terminal khác:
cd apps/desktop/src-tauri
cargo run
```
