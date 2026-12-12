# VortexDL Desktop (`apps/desktop`)

Ứng dụng desktop **Tauri v2 + React + TypeScript** trên Windows (và đa nền tảng), kết nối trực tiếp với `vortex-core` và `vortex-service`.

## Tính năng đã triển khai (Phase 2)
- **Backend (`src-tauri`):** Nhúng `DownloadManager` + SQLite WAL (`vortexdl.db`), OS Network Monitor (tự đánh thức tác vụ `WaitingForNetwork` ngay khi mạng hồi phục), Local HTTP/WebSocket Bridge (`127.0.0.1:17171`), System Tray (`Show`, `Resume All`, `Pause All`, `Quit`), đóng cửa sổ thu gọn xuống Tray.
- **Giao diện (`src/`):** Theme Dark/Light, lọc theo danh mục MIME-first, tìm kiếm, **Bản đồ phân mảnh động (Segment Map)** theo thời gian thực, Popup thêm tải mới kèm probe thông tin file, tải hàng loạt Wildcard (`[01..20]`), gia hạn link hết hạn (`Refresh Address`), và danh sách Media bắt được từ Extension MV3.

## Video (yt-dlp + ffmpeg)

Bấm **Tải video** trên toolbar để dán link video hoặc HLS/DASH, xem thumbnail/tiêu đề/thời lượng và chọn format. Cài công cụ bằng nút trong modal hoặc **Cài đặt → Công cụ video**. Nếu ffmpeg đã trên PATH app dùng lại; có thể nhập tay đường dẫn và chọn format mặc định. Công cụ tải từ GitHub release chính thức, lưu dưới thư mục `tools` cạnh DB, không thay đổi dữ liệu hiện có.

Video dùng chung hàng đợi, giới hạn số tác vụ đồng thời và progress với HTTP. Pause giữ file tạm để resume, ffmpeg tự ghép khi cần; đường dẫn file cuối cập nhật cho nút mở file/thư mục. Bản hiện tại dùng `--no-playlist`, không xử lý DRM. Giới hạn tốc độ video áp dụng khi bắt đầu hoặc resume.

Bridge: `POST /api/v1/video/inspect`, `POST /api/v1/video/download`, `GET /api/v1/video/tools`. Tauri: `inspect_video`, `add_video_download`, `get_video_tool_status`, `download_video_tools`. Event cài công cụ `vortex://video-tools-progress` có payload `{downloaded,total,stage}`; tải video dùng `vortex://event` hiện có.

Kiểm chứng tải thật qua backend (thư mục/DB test riêng):

```powershell
cargo run -p vortex-service --example video_smoke -- https://www.w3schools.com/html/mov_bbb.mp4 best
```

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
