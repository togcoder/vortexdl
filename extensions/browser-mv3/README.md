# VortexDL Companion (`extensions/browser-mv3`)

Extension trình duyệt chuẩn **Manifest V3** (Chrome / Edge / Brave / Firefox MV3) làm cầu nối bắt link, bắt stream video (`.m3u8`, `.mpd`, `.mp4`) và hỗ trợ **Refresh Address** cho VortexDL.

## Tính năng đã triển khai
- **Lưu phiên trong `chrome.storage.session`:** Chống mất danh sách media đã bắt khi MV3 Service Worker tự ngủ sau ~5 phút.
- **Header & Cookie Capture:** Thu thập `Referer`, `Origin`, `User-Agent`, `Cookie` để truyền sang `vortex-service` qua Localhost Bridge (`http://127.0.0.1:17171/api/v1`).
- **Popup UI (`popup.html`):** Hiển thị trạng thái Desktop Bridge, tải nhanh URL, danh sách media bắt được trên tab hiện tại với 1-click gửi sang VortexDL, và mục **Gia hạn link hết hạn (`NeedsRefresh`)** trực tiếp trên popup.
- **Context Menu & Download Interceptor:** Chuột phải chọn *"Download with VortexDL"* hoặc tự động bắt sự kiện `chrome.downloads.onCreated` khi Desktop app đang chạy.

## Cài đặt thử nghiệm (Load Unpacked)
1. Mở `chrome://extensions` (hoặc `edge://extensions`).
2. Bật **Developer mode**.
3. Chọn **Load unpacked** và trỏ tới thư mục `extensions/browser-mv3`.
