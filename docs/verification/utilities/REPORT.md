# Báo cáo kiểm chứng tiện ích VortexDL

Hoàn thành hẹn giờ tải, đối chiếu SHA-256 HTTP/video, countdown tắt/ngủ/ngủ đông, clipboard monitor Win32, tự giải nén ZIP, notification Windows, và grabber HTML tĩnh. Không commit/push; extension, core, CLI, port 17171 và CORS không đổi. Mọi field mới có serde default. DB/settings cũ được kiểm tra bằng payload legacy chèn trực tiếp vào SQLite.

## 1. File tạo/sửa

| File | Thay đổi |
| --- | --- |
| `crates/vortex-service/src/models.rs` | Field schedule/hash/extract/settings và event countdown/cancel/finished tương thích JSON cũ |
| `crates/vortex-service/src/utilities.rs` (mới) | Hàm thuần due-time, normalize/compare SHA, queue idle, clipboard URL/dedupe, HTML href/src parser và test |
| `crates/vortex-service/src/post_action.rs` (mới) | Countdown một lần/phiên, cancel/now, dry-run an toàn và lệnh nguồn Windows |
| `crates/vortex-service/src/manager.rs` | Scheduler, schedule command, hash completion chung HTTP/video, extraction async, scan_site_links, clipboard dedupe |
| `crates/vortex-service/src/bridge.rs` | Endpoint schedule/grab, khởi chạy scheduler cùng bridge |
| `crates/vortex-service/src/lib.rs` | Export PostAction/utilities, module controller |
| `crates/vortex-service/tests/utilities_integration.rs` (mới) | 6 integration test localhost/SQLite legacy, không mạng ngoài |
| `crates/vortex-service/tests/service_integration.rs` | Giữ test cũ, bổ sung giá trị cho field mới |
| `crates/vortex-service/tests/video_integration.rs` | Giữ test cũ, bổ sung expected_sha256=None |
| `crates/vortex-service/examples/video_smoke.rs` | Bổ sung expected_sha256=None để example tiếp tục build |
| `apps/desktop/src-tauri/src/clipboard.rs` (mới) | Poll Win32 CF_UNICODETEXT mỗi 700 ms, guard đóng/unlock, giới hạn clipboard 2 MiB |
| `apps/desktop/src-tauri/src/lib.rs` | Commands mới, monitor clipboard, notification terminal state có dedupe |
| `apps/desktop/src-tauri/Cargo.toml` | Thêm tauri-plugin-notification v2 (resolved 2.8.1) |
| `apps/desktop/src-tauri/capabilities/default.json` | Permission notification:default |
| `apps/desktop/src/types.ts`, `apps/desktop/src/api.ts` | Đồng bộ model, commands và event clipboard/countdown |
| `apps/desktop/src/App.tsx` | Banner clipboard/power, huỷ/now, nối props schedule/extract |
| `apps/desktop/src/components/AddDownloadModal.tsx` | datetime-local, xoá lịch, SHA mong đợi, validation/error |
| `apps/desktop/src/components/VideoDownloadModal.tsx` | SHA mong đợi của file video sau ghép |
| `apps/desktop/src/components/HashBadge.tsx` (mới) | Badge SHA OK/SHA sai dùng chung |
| `apps/desktop/src/components/DownloadTable.tsx` | Chip lịch bấm huỷ, hash badge, nút/lỗi giải nén |
| `apps/desktop/src/components/InspectorDrawer.tsx` | Hash mong đợi/nhận, badge, lỗi và mở thư mục giải nén |
| `apps/desktop/src/components/SettingsModal.tsx` | Toggle clipboard/extract/notify, post action + delay + cảnh báo |
| `apps/desktop/src/components/BatchModal.tsx` | Tab Wildcard/Quét trang, định dạng, chọn link, thêm/tải cả danh sách |
| `apps/desktop/src/utils/utilities.ts` (mới) | Normalize hash và format lịch theo giờ máy tính |
| `apps/desktop/src/styles.css` | Banner, chip, hash, grabber và inspector |
| `README.md`, `docs/architecture/ARCHITECTURE.md` | Cách dùng, hợp đồng, thiết kế và giới hạn |
| `docs/verification/utilities/*` | Runner PS5.1 + Node CDP, kết quả JSON/text và 7 ảnh UI đã đọc bằng read_image |

## 2. Output 5 mục kiểm chứng

### (1) cargo test --workspace — PASS, 42/42

```text
Finished `test` profile [unoptimized + debuginfo] target(s) in 4.66s
core unit:        test result: ok. 10 passed; 0 failed
core integration: test result: ok.  7 passed; 0 failed
service unit:     test result: ok. 15 passed; 0 failed
service existing: test result: ok.  2 passed; 0 failed
utilities integ:  test result: ok.  6 passed; 0 failed
video existing:   test result: ok.  2 passed; 0 failed
Doc-tests vortex_core/vortex_service: 0 failed
```

28 test cũ + 14 test mới; không ignored/filtered. `actual_legacy_sqlite_payloads_load_without_new_fields` đọc JSON cũ trực tiếp từ SQLite. Test extraction-error dùng powershell.exe thật với ZIP hỏng nhưng không đổi state Completed.

### (2) npm run build — PASS

```text
> vortexdl-desktop@0.1.0 build
> tsc --noEmit && vite build
vite v6.4.6 building for production...
✓ 1615 modules transformed.
dist/index.html                   0.44 kB │ gzip:  0.31 kB
dist/assets/index-ChQBogIn.css   11.24 kB │ gzip:  2.88 kB
dist/assets/index-D2fuZ_Q6.js   286.84 kB │ gzip: 86.70 kB
✓ built in 2.65s
```

### (3) cargo build --release --features custom-protocol — PASS

Chạy trong `apps/desktop/src-tauri`:

```text
Compiling vortex-service v0.1.0
Compiling vortexdl-desktop v0.1.0
Finished `release` profile [optimized] target(s) in 1m 55s
```

Binary kiểm chứng: `apps/desktop/src-tauri/target/release/vortexdl-desktop.exe`. Notification plugin/capability biên dịch thành công. Lỗi chữ ký command Tauri phát hiện ở lượt build đầu đã được sửa; bản cuối exit 0.

### (4) Live release + profile tạm + WebView2 CDP — PASS, 28 checks

Nguồn file là Python HTTP server localhost 18773. ZIP 161 byte tạo bằng Compress-Archive, chứa hello.txt. Profile riêng bằng VORTEXDL_APP_DATA_DIR; WebView cache riêng bằng LOCALAPPDATA; WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9224. Node 22 WebSocket global gọi Runtime.evaluate/Page.captureScreenshot trên `http://tauri.localhost/`. Không sửa DOM giả để chụp; dùng state/task thật và click UI thật.

Output chọn lọc từ `live-run.stdout.txt`:

```text
PASS release WebView serves embedded UI {"url":"http://tauri.localhost/"}
PASS 20s schedule starts queued {"id":"bf9adaca-3e0f-49b5-b2d3-3384f05b58d4","scheduled_at":"2026-12-12T14:19:54.769Z"}
PASS correct SHA verifies {"sha256":"cc8becb3897a2344ebb038e907f3ce98174fa31f4f3579d269e7f97f7255da0e"}
PASS wrong SHA fails with expected/actual reason
PASS wrong-hash file preserved
PASS ZIP auto extracts {"path":"C:\\Users\\COMPUTER\\AppData\\Local\\Temp\\vortex-utils-c10fa2d1\\Downloads\\sample"}
PASS schedule does not start early {"elapsed_ms":3407}
PASS schedule PATCH cancels paused task
PASS schedule cancellation leaves queued task Paused
PASS grabber resolves relative links and dedupes
PASS grabber UI adds all selected links Paused
PASS 20s schedule automatically completed {"elapsed_ms":20530}
PASS real task rows show hash badges and extraction button
PASS post action Huỷ removes banner, no power command executed
PASS post action remains one shot after cancel
ALL 28 CHECKS PASSED
```

7 ảnh được capture và đọc: clipboard.png, add-download.png, queue-scheduled.png, settings.png, video-hash.png, grabber.png (3 link/checkbox thật), queue-completed-countdown.png (Inspector có hash mong đợi/nhận/lỗi). Lượt đầu CDP đọc about:blank và lượt mở rộng grabber chọn nhầm tab cùng tên đã được sửa readiness/selector trong runner; lượt cuối 28/28 pass, stderr trống.

### (5) Cleanup — PASS

```text
LIVE_TEST PASS profile=C:\Users\COMPUTER\AppData\Local\Temp\vortex-utils-c10fa2d1
VortexDL/vortexdl-desktop remaining=0
```

Đã dừng app/cây WebView, Node và Python server do runner mở, khôi phục clipboard text trước bài thử. Không có app test đang chạy, không để task trong DB thật. Profile tạm được giữ làm bằng chứng; không xoá dữ liệu người dùng. `git diff --check` exit 0; `git diff --name-only -- extensions crates/vortex-core crates/vortex-cli` rỗng.

## 3. Hợp đồng mới

- Commands: `schedule_task(id, scheduled_at: Option<String>)`, `cancel_post_action()`, `trigger_post_action_now()`, `scan_site_links(url, filters?, limit?)`.
- Bridge: `PATCH /api/v1/downloads/{id}/schedule` `{scheduled_at: string|null}` → TaskRecord; `POST /api/v1/grab` `{url, filters?, limit?}` → string[].
- Events: `vortex://event`/WS `post_action_countdown {action, seconds_remaining}`, `post_action_cancelled {}`, `post_action_finished {action,dry_run}`; riêng desktop `vortex://clipboard-url {url}`.
- Settings: post_action none/shutdown/sleep/hibernate (none), post_action_delay_secs (60), clipboard_monitor (false), auto_extract (false), notify_on_complete (true).
- TaskRecord: scheduled_at, expected_sha256, hash_verified, extracted_path, extract_error. Input HTTP thêm scheduled_at/expected_sha256; input Video thêm expected_sha256. Không thêm lifecycle state.

## 4. Thiết kế và dependency

- Scheduler chạy interval 1 giây cùng bridge, tái sử dụng slot worker hiện có, xoá lịch khi worker bắt đầu. Huỷ lịch Queued → Paused. Resume All/startup không khởi chạy task tương lai trước hạn.
- Hash mismatch giữ file cuối, chỉ emit Failed sau đối chiếu; không chạy auto-extract hoặc tính completion-session cho file sai.
- Power countdown chỉ một lần/phiên và bỏ qua completions DB cũ, NeedsRefresh chặn. Hành động chạy thật khi người dùng chủ động chọn trong Settings; bộ test tự động (`VORTEXDL_TEST_MODE=1`) và `cargo test` luôn dry-run, có thể ép dry-run thủ công bằng `VORTEXDL_ALLOW_POWER_ACTION=0`. Shutdown `/s /t 0`, hibernate `/h`, sleep dùng typed PowerShell P/Invoke SetSuspendState(false,false,false), tránh signature rundll32.
- ZIP dùng Expand-Archive async, timeout 120s, literal path/apostrophe escape, giữ Completed và ghi lỗi phụ. Worker giữ slot khi hook chạy để countdown không tắt máy lúc đang giải nén.
- Clipboard FFI user32/kernel32 thủ công; dùng reqwest::Url re-export thay thêm url crate.
- Dependency mới duy nhất khai báo trực tiếp: tauri-plugin-notification="2", resolved v2.8.1 (notify-rust/tauri-winrt-notification transitive). Không thêm npm package. Cargo.lock được repository ignore từ trước.

## 5. Giới hạn / chưa chạy thật

- Không thực hiện shutdown/sleep/hibernate thật trong bài kiểm chứng (runner đặt `VORTEXDL_TEST_MODE=1` và chỉ test logic/dry-run/cancel để bảo vệ máy); logic lệnh nguồn Windows đã được viết và có thể kiểm tra thủ công.
- Notification được tích hợp/build nhưng tắt trong test tự động bằng VORTEXDL_TEST_MODE=1; cần Windows cho phép toast/Focus Assist để thấy notification thật.
- Lịch cần app còn chạy; không tự đánh thức/mở app theo Windows Task Scheduler. Video có thể hẹn qua command/endpoint sau enqueue Paused; UI lịch trực tiếp chỉ trong Add URL như phạm vi yêu cầu.
- Grabber HTML tĩnh, chỉ lọc đuôi file, không crawl trang con/JavaScript/regex tuỳ ý. Giới hạn 500 link, 8 MiB, timeout 30s.
- Auto-extract hỗ trợ ZIP, timeout 120s, giữ archive gốc. Không chạy tải video mạng ngoài thêm ở phase này; 5 test video cũ vẫn pass và luồng hash final-video dùng complete_task chung.

Không có phần bắt buộc còn dở. Đã đóng toàn bộ app thử nghiệm, remaining=0. Không commit.
