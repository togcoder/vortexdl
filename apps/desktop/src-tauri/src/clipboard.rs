//! Lightweight clipboard polling without a clipboard plugin or extra Windows crate.
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tokio_util::sync::CancellationToken;
use vortex_service::DownloadManager;

pub fn spawn_monitor(app: AppHandle, manager: Arc<DownloadManager>, shutdown: CancellationToken) {
    tauri::async_runtime::spawn(async move {
        let mut previous = None;
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(700));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = shutdown.cancelled() => break,
                _ = interval.tick() => {
                    if !manager.get_settings().clipboard_monitor { continue; }
                    if let Ok(Some(text)) = tokio::task::spawn_blocking(read_clipboard_text).await {
                        if let Some(url) = manager.accept_clipboard_url(&text, &mut previous) {
                            let _ = app.emit("vortex://clipboard-url", serde_json::json!({ "url": url }));
                        }
                    }
                }
            }
        }
    });
}

#[cfg(windows)]
fn read_clipboard_text() -> Option<String> {
    use std::ffi::c_void;
    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(owner: *mut c_void) -> i32;
        fn GetClipboardData(format: u32) -> *mut c_void;
        fn CloseClipboard() -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalLock(memory: *mut c_void) -> *const u16;
        fn GlobalUnlock(memory: *mut c_void) -> i32;
        fn GlobalSize(memory: *mut c_void) -> usize;
    }
    struct ClipboardGuard;
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }
    struct MemoryGuard(*mut c_void);
    impl Drop for MemoryGuard {
        fn drop(&mut self) {
            unsafe {
                GlobalUnlock(self.0);
            }
        }
    }
    // Clipboard memory belongs to Windows; copy while both guards are held.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let _clipboard = ClipboardGuard;
        let memory = GetClipboardData(13); // CF_UNICODETEXT
        if memory.is_null() {
            return None;
        }
        let byte_len = GlobalSize(memory);
        if byte_len < 2 || byte_len > 2 * 1024 * 1024 {
            return None;
        }
        let pointer = GlobalLock(memory);
        if pointer.is_null() {
            return None;
        }
        let _memory = MemoryGuard(memory);
        let chars = std::slice::from_raw_parts(pointer, byte_len / 2);
        let len = chars.iter().position(|c| *c == 0).unwrap_or(chars.len());
        String::from_utf16(&chars[..len]).ok()
    }
}

#[cfg(not(windows))]
fn read_clipboard_text() -> Option<String> {
    None
}
