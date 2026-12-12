# VortexDL Companion 0.2.0

Extension Manifest V3 cho Chrome, Microsoft Edge và Brave, kết nối ứng dụng VortexDL đang chạy trên Windows qua `http://127.0.0.1:17171/api/v1`. Không cần chạy Node hay cài gói npm để dùng extension.

## Cài bằng Load unpacked

1. Mở VortexDL Desktop. Bản release phải đang chạy để nhận lệnh tải.
2. Mở `chrome://extensions`, `edge://extensions` hoặc `brave://extensions`.
3. Bật **Developer mode / Chế độ dành cho nhà phát triển**.
4. Chọn **Load unpacked / Tải tiện ích đã giải nén**, trỏ tới thư mục `extensions/browser-mv3` chứa `manifest.json`.
5. Ghim **VortexDL Companion** lên thanh công cụ. Mở popup để kiểm tra huy hiệu **Đã kết nối Desktop**.
6. Khi cập nhật mã, bấm **Reload / Tải lại** trên trang quản lý extension, rồi tải lại các trang web đang mở để nạp content script mới.

## Nút nổi và bắt stream

- Mở một trang HTTP/HTTPS và phát video/âm thanh. Extension bắt URL `.m3u8`, `.mpd`, `.mp4`, `.webm` và response có MIME video/audio/HLS/DASH.
- Nút tròn **V** ở góc dưới bên phải xuất hiện khi tab có stream hoặc có nội dung video được nhận diện. Badge trên nút và biểu tượng extension là số stream của tab, tối đa 50 URL gần nhất, không lặp URL.
- Bấm **V** để mở panel có URL, MIME, nút **Tải về** cho từng stream và **Tải tất cả**. Bấm **−** hoặc **V** để thu gọn. Kéo thanh tiêu đề hoặc nút **V** để đổi vị trí; vị trí được lưu cục bộ dùng chung cho các trang.
- Panel cập nhật khi bắt thêm stream. Toàn bộ UI nằm trong Shadow DOM để không dùng chung CSS với trang. Chỉ frame trên cùng hiển thị UI.
- Danh sách media và trạng thái thu gọn theo tab nằm trong `chrome.storage.session`, tồn tại qua lúc service worker ngủ nhưng mất khi kết thúc phiên trình duyệt. Chuyển trang xóa media cũ của tab; đóng tab xóa cả trạng thái thu gọn. Content script đọc/ghi trạng thái session qua background; không mở quyền truy cập trực tiếp toàn bộ session cho trang.

## Tải video trang hiện tại

Nút **Tải video bằng VortexDL** trong panel xuất hiện trên YouTube/youtu.be, TikTok, Facebook, Instagram, Twitter/X, Vimeo, Bilibili, Dailymotion, Twitch; hoặc trang có video đang phát hay meta `og:video`. Popup cũng có nút **Tải video trang này** cho mọi tab HTTP/HTTPS và hiển thị tên trang đang mở.

Lệnh gửi `POST /api/v1/video/download` với `{url, format_id?, headers, auto_start:true}`. Desktop hỗ trợ endpoint này sẽ dùng yt-dlp và phản hồi ngay (metadata được worker của desktop làm giàu sau đó), nên lệnh này có ngân sách chờ 20 giây thay vì 1,5 giây. Chỉ khi endpoint **không tồn tại** (`404`/`405`, tức bản desktop cũ) extension mới thử thêm URL bằng `POST /api/v1/downloads` và hiển thị:

> Bản VortexDL này chưa hỗ trợ yt-dlp — đã thêm như link thường

Với lỗi `500`/timeout, extension báo lỗi thật và **không** fallback, vì fallback sẽ đẩy chính trang HTML vào hàng đợi (và có thể tạo task trùng).

## Popup, gia hạn link và bắt tải

- **Tải nhanh URL:** Dán URL HTTP/HTTPS hoặc dùng URL tab hiện tại rồi bấm **Tải**.
- **Media trên tab → Làm mới:** Đọc lại danh sách stream đã bắt, rồi gửi stream riêng lẻ bằng **Tải về**.
- **Link hết hạn cần gia hạn (NeedsRefresh):** Khi Bridge online, popup đọc các task có `state.state === "needs_refresh"`. Mở lại trang nguồn, lấy URL mới (có thể lấy từ panel media), dán vào task tương ứng rồi bấm **Gia hạn**. Extension gọi `PATCH /api/v1/downloads/{id}/url` với `auto_resume:true`.
- **Chuột phải:** Chọn **Tải bằng VortexDL / Download with VortexDL** trên link, video, audio hoặc ảnh.
- **Bắt download trình duyệt:** Khi Desktop online, chuyển download mới sang VortexDL với `auto_start:false` và chỉ hủy download của trình duyệt sau khi Bridge nhận thành công.
- `Referer`, `Origin`, `User-Agent`, `Authorization` đã bắt được và cookie của URL tải được chuyển tới Bridge khi có sẵn; các tên header chuẩn được giữ nguyên. Đây là dữ liệu phiên nhạy cảm, chỉ gửi về Bridge localhost. Không phải request nào cũng cho phép đọc đầy đủ header/cookie, đặc biệt khi trình duyệt hạn chế cookie bên thứ ba hoặc phân vùng cookie.

## Firefox và các giới hạn

Firefox Manifest V3 hiện chưa tương thích đầy đủ với `background.service_worker` của gói này. Không coi đây là gói Firefox dùng trực tiếp: cần bản manifest/background riêng, rà soát API `chrome`/`browser`, `storage.session`, `webRequest` và kiểm thử trước khi phân phối. Hướng dẫn Load unpacked ở trên áp dụng cho Chrome/Edge/Brave.

Content script không chạy trên `chrome://`, `edge://`, trang quản lý extension, cửa hàng extension và các trang bị trình duyệt cấm chèn script. Không bắt được URL `blob:` làm nguồn tải thông thường, không giải mã DRM, không ghép mọi stream audio/video bằng chính extension. Khả năng tải video, ghép HLS/DASH và đăng nhập phụ thuộc Desktop/yt-dlp, nguồn phát và header/cookie có sẵn. Nhận diện site chỉ là gợi ý hiển thị nút, không bảo đảm mọi video đều tải được. Nếu request media đầu tiên xảy ra đúng lúc service worker vừa khởi động lại sau khi ngủ, stream đó có thể không được bắt — tải lại trang hoặc bấm **Làm mới** trong popup rồi phát lại video. Sau timeout của một lệnh POST, Bridge có thể đã nhận lệnh; cần kiểm tra danh sách task trước khi gửi lại để tránh thêm trùng.

## Kiểm chứng bằng Node (không cài dependency)

Chạy từ root repo:

```powershell
node --check extensions/browser-mv3/background.js
node --check extensions/browser-mv3/content.js
node --check extensions/browser-mv3/popup.js
node extensions/browser-mv3/test/smoke.mjs
```

Smoke test kiểm tra manifest và mọi tài nguyên được tham chiếu, chữ ký/kích thước PNG, CSP popup, hợp đồng message, mock Bridge (timeout, fallback, cookie/header, gia hạn), bộ nhớ media theo tab và UI popup/content với DOM tối giản. Bộ test không thay thế kiểm thử thao tác thật trong trình duyệt.

## Hợp đồng message

Các request UI → background trả qua callback `chrome.runtime.sendMessage`. `tabId` trong request chỉ dùng khi gửi từ popup; content script luôn dùng `sender.tab.id`.

| Type | Payload | Response chính |
| --- | --- | --- |
| `vortex_get_tab_media` | `{tabId?}` | `{ok, tabId, streams:[{url,mime,headers,page_url,page_title,detectedAt}], collapsed}` |
| `vortex_set_panel_state` | `{collapsed, tabId?}` | `{ok}`; trạng thái lưu session theo tab |
| `vortex_download_media` | `{url, headers?, referer?}` | `{ok, error?}`; POST `/downloads`, `auto_start:true` |
| `vortex_download_page_video` | `{url, pageTitle?, headers?, format_id?}` | `{ok, fallback, message?, error?}`; `pageTitle` là metadata UI, không thêm field ngoài schema Bridge |
| `vortex_get_bridge_status` | `{}` | `{online, version?, port?}` |
| `vortex_get_refresh_tasks` | `{}` | `{ok, tasks, error?}`; chỉ task có `state.state === "needs_refresh"` |
| `vortex_refresh_url` | `{taskId, freshUrl, referer?}` | `{ok, error?}` |
| `vortex_media_updated` | background → tab: `{count}` | Thông báo một chiều; content script đọc lại danh sách |
