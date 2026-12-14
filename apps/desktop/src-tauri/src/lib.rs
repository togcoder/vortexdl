mod clipboard;
use std::collections::HashMap;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use tokio_util::sync::CancellationToken;
use vortex_core::{DownloadState, HttpClientConfig, ResiliencePolicy};
use vortex_service::{
    expand_batch_urls, spawn_network_monitor, start_bridge, AddDownloadInput,
    AddVideoDownloadInput, AppSettings, BridgeStatus, CapturedMediaItem, DownloadManager,
    InspectResult, ManagerEvent, PlaylistInfo, RefreshUrlInput, TaskRecord, VideoInfo,
    VideoToolStatus,
};

struct DesktopState {
    manager: Arc<DownloadManager>,
    shutdown: CancellationToken,
}

#[tauri::command]
fn list_tasks(state: State<'_, DesktopState>) -> Vec<TaskRecord> {
    state.manager.list_tasks()
}

#[tauri::command]
fn get_settings(state: State<'_, DesktopState>) -> AppSettings {
    state.manager.get_settings()
}

#[tauri::command]
fn update_settings(
    state: State<'_, DesktopState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    state
        .manager
        .update_settings(settings)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn set_global_speed_limit_kbps(
    state: State<'_, DesktopState>,
    kbps: u64,
) -> Result<AppSettings, String> {
    state
        .manager
        .set_global_speed_limit_kbps(kbps)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_bridge_status(state: State<'_, DesktopState>) -> BridgeStatus {
    state.manager.bridge_status()
}

#[tauri::command]
async fn inspect_url(
    state: State<'_, DesktopState>,
    url: String,
    headers: Option<HashMap<String, String>>,
) -> Result<InspectResult, String> {
    state
        .manager
        .inspect_url(&url, &headers.unwrap_or_default())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_download(
    state: State<'_, DesktopState>,
    input: AddDownloadInput,
) -> Result<TaskRecord, String> {
    state
        .manager
        .add_download(input)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn inspect_video(
    state: State<'_, DesktopState>,
    url: String,
    headers: Option<HashMap<String, String>>,
) -> Result<VideoInfo, String> {
    state
        .manager
        .inspect_video_url(&url, &headers.unwrap_or_default())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn inspect_playlist(
    state: State<'_, DesktopState>,
    url: String,
    headers: Option<HashMap<String, String>>,
    limit: Option<usize>,
) -> Result<PlaylistInfo, String> {
    state
        .manager
        .inspect_playlist_url(&url, &headers.unwrap_or_default(), limit.unwrap_or(100))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_playlist_downloads(
    state: State<'_, DesktopState>,
    items: Vec<AddVideoDownloadInput>,
) -> Result<Vec<TaskRecord>, String> {
    state
        .manager
        .add_playlist_downloads(items)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn add_video_download(
    state: State<'_, DesktopState>,
    input: AddVideoDownloadInput,
) -> Result<TaskRecord, String> {
    state
        .manager
        .add_video_download(input)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_video_tool_status(state: State<'_, DesktopState>) -> VideoToolStatus {
    state.manager.get_video_tool_status()
}

#[tauri::command]
async fn download_video_tools(
    app: AppHandle,
    state: State<'_, DesktopState>,
) -> Result<VideoToolStatus, String> {
    state
        .manager
        .download_video_tools(|progress| {
            let _ = app.emit("vortex://video-tools-progress", progress);
        })
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn expand_batch_preview(pattern: String) -> Result<Vec<String>, String> {
    expand_batch_urls(&pattern, 250)
}

#[tauri::command]
async fn add_batch_downloads(
    state: State<'_, DesktopState>,
    pattern: String,
    connections: Option<usize>,
    auto_start: bool,
) -> Result<Vec<TaskRecord>, String> {
    state
        .manager
        .add_batch(&pattern, connections, auto_start)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn pause_task(state: State<'_, DesktopState>, id: String) -> Result<(), String> {
    state.manager.pause(&id).map_err(|e| e.to_string())
}

#[tauri::command]
async fn resume_task(state: State<'_, DesktopState>, id: String) -> Result<(), String> {
    state
        .manager
        .start_or_resume(&id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn pause_all(state: State<'_, DesktopState>) {
    state.manager.pause_all();
}

#[tauri::command]
async fn resume_all(state: State<'_, DesktopState>) -> Result<(), String> {
    state.manager.resume_all().await;
    Ok(())
}

#[tauri::command]
fn clear_completed(state: State<'_, DesktopState>) -> Result<usize, String> {
    state.manager.clear_completed().map_err(|e| e.to_string())
}

#[tauri::command]
fn remove_task(
    state: State<'_, DesktopState>,
    id: String,
    delete_files: bool,
) -> Result<(), String> {
    state
        .manager
        .remove_task(&id, delete_files)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn refresh_task_url(
    state: State<'_, DesktopState>,
    id: String,
    url: String,
    headers: Option<HashMap<String, String>>,
) -> Result<TaskRecord, String> {
    state
        .manager
        .refresh_url(
            &id,
            RefreshUrlInput {
                url,
                headers,
                auto_resume: true,
            },
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn schedule_task(
    state: State<'_, DesktopState>,
    id: String,
    scheduled_at: Option<String>,
) -> Result<TaskRecord, String> {
    let scheduled_at = scheduled_at
        .map(|raw| serde_json::from_value(serde_json::Value::String(raw)))
        .transpose()
        .map_err(|e| format!("Thời gian ISO-8601 không hợp lệ: {e}"))?;
    state
        .manager
        .schedule_task(&id, scheduled_at)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn cancel_post_action(state: State<'_, DesktopState>) -> Result<(), String> {
    state.manager.cancel_post_action().await;
    Ok(())
}

#[tauri::command]
async fn trigger_post_action_now(state: State<'_, DesktopState>) -> Result<(), String> {
    state
        .manager
        .trigger_post_action_now()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn scan_site_links(
    state: State<'_, DesktopState>,
    url: String,
    filters: Option<Vec<String>>,
    limit: Option<usize>,
) -> Result<Vec<String>, String> {
    state
        .manager
        .scan_site_links(&url, filters.unwrap_or_default(), limit.unwrap_or(100))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_captured_media(state: State<'_, DesktopState>) -> Vec<CapturedMediaItem> {
    state.manager.list_captured_media()
}

#[tauri::command]
fn open_downloaded_file(app: AppHandle, path: String) -> Result<(), String> {
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn show_in_folder(app: AppHandle, path: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        let _ = &app;
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", path))
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let target = std::path::Path::new(&path)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or(path);
        app.opener()
            .open_path(target, None::<&str>)
            .map_err(|e| e.to_string())
    }
}

fn focus_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn setup_tray(
    app: &AppHandle,
    manager: Arc<DownloadManager>,
    shutdown: CancellationToken,
) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "show", "Mở VortexDL", true, None::<&str>)?;
    let resume_item = MenuItem::with_id(app, "resume_all", "Tiếp tục tất cả", true, None::<&str>)?;
    let pause_item = MenuItem::with_id(app, "pause_all", "Tạm dừng tất cả", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "Thoát hoàn toàn", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &resume_item, &pause_item, &quit_item])?;

    let mut builder = TrayIconBuilder::new()
        .tooltip("VortexDL — Resilient Download Manager")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, ev| match ev.id().as_ref() {
            "show" => focus_main_window(app),
            "resume_all" => {
                let mgr = manager.clone();
                tauri::async_runtime::spawn(async move {
                    mgr.resume_all().await;
                });
            }
            "pause_all" => manager.pause_all(),
            "quit" => {
                manager.pause_all();
                shutdown.cancel();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                focus_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

fn sync_taskbar_progress(
    app: &AppHandle,
    manager: &DownloadManager,
    last_bar: &mut Option<(u8, u64)>,
) {
    let tasks = manager.list_tasks();
    let mut active_downloading = false;
    let mut active_waiting = false;
    let mut active_count = 0usize;
    let mut sum_downloaded: u64 = 0;
    let mut sum_total: u64 = 0;
    let mut has_needs_refresh = false;

    for t in &tasks {
        match &t.state {
            DownloadState::Downloading | DownloadState::Probing | DownloadState::Verifying => {
                active_downloading = true;
                active_count += 1;
                sum_downloaded = sum_downloaded.saturating_add(t.downloaded_bytes);
                sum_total = sum_total.saturating_add(t.total_bytes);
            }
            DownloadState::WaitingForNetwork { .. } => {
                active_waiting = true;
                active_count += 1;
                sum_downloaded = sum_downloaded.saturating_add(t.downloaded_bytes);
                sum_total = sum_total.saturating_add(t.total_bytes);
            }
            DownloadState::NeedsRefresh { .. } => {
                has_needs_refresh = true;
            }
            _ => {}
        }
    }

    let (code, status, pct) = if active_count > 0 {
        if active_waiting && !active_downloading {
            let p = if sum_total > 0 {
                (sum_downloaded.saturating_mul(100) / sum_total).min(100)
            } else {
                0
            };
            (1u8, ProgressBarStatus::Paused, p)
        } else if sum_total > 0 {
            let p = (sum_downloaded.saturating_mul(100) / sum_total).min(100);
            (2u8, ProgressBarStatus::Normal, p)
        } else {
            (3u8, ProgressBarStatus::Indeterminate, 0)
        }
    } else if has_needs_refresh {
        (4u8, ProgressBarStatus::Paused, 100)
    } else {
        (0u8, ProgressBarStatus::None, 0)
    };

    let next_key = (code, pct);
    if *last_bar == Some(next_key) {
        return;
    }
    *last_bar = Some(next_key);

    if let Some(win) = app.get_webview_window("main") {
        let state = match status {
            ProgressBarStatus::None => ProgressBarState {
                status: Some(ProgressBarStatus::None),
                progress: None,
            },
            ProgressBarStatus::Indeterminate => ProgressBarState {
                status: Some(ProgressBarStatus::Indeterminate),
                progress: None,
            },
            other => ProgressBarState {
                status: Some(other),
                progress: Some(pct),
            },
        };
        let _ = win.set_progress_bar(state);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt::try_init();

    let mut builder = tauri::Builder::default();
    // Skip single-instance lock when launched with isolated test/smoke environment variables.
    if std::env::var_os("VORTEXDL_APP_DATA_DIR").is_none()
        && std::env::var_os("VORTEXDL_TEST_MODE").is_none()
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            focus_main_window(app);
        }));
    }

    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            // `VORTEXDL_APP_DATA_DIR` lets scripts/smoke.ps1 run a disposable instance
            // (its own tasks DB + video tools) without touching the real user profile.
            let data_dir = match std::env::var_os("VORTEXDL_APP_DATA_DIR") {
                Some(custom) if !custom.is_empty() => std::path::PathBuf::from(custom),
                _ => app.path().app_data_dir()?,
            };
            std::fs::create_dir_all(&data_dir)?;
            let db_path = data_dir.join("vortexdl.db");
            let manager = DownloadManager::open(
                &db_path,
                HttpClientConfig::default(),
                ResiliencePolicy::default(),
            )
            .map_err(|e| std::io::Error::other(e.to_string()))?;

            let shutdown = CancellationToken::new();
            let port = manager.get_settings().bridge_port;

            setup_tray(app.handle(), manager.clone(), shutdown.clone())?;

            // Bridge ManagerEvent -> Tauri frontend event stream.
            let mut rx = manager.subscribe();
            let app_handle = app.handle().clone();
            let shutdown_events = shutdown.clone();
            let mgr_events = manager.clone();
            let mut notified_states: HashMap<String, String> = HashMap::new();
            let mut last_taskbar: Option<(u8, u64)> = None;
            clipboard::spawn_monitor(app.handle().clone(), manager.clone(), shutdown.clone());
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::select! {
                        _ = shutdown_events.cancelled() => break,
                        res = rx.recv() => {
                            let ev = match res {
                                Ok(ev) => ev,
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                                Err(_) => break,
                            };
                            match &ev {
                                ManagerEvent::TaskAdded { task } | ManagerEvent::TaskUpdated { task } => {
                                    let label = match task.state {
                                        vortex_core::DownloadState::Completed => "Đã tải xong",
                                        vortex_core::DownloadState::Failed { .. } => "Tải thất bại",
                                        vortex_core::DownloadState::NeedsRefresh { .. } => "Cần gia hạn link tải",
                                        _ => "",
                                    };
                                    let changed = notified_states.insert(task.id.clone(), label.into()).as_deref() != Some(label);
                                    if changed && !label.is_empty() && mgr_events.get_settings().notify_on_complete
                                        && !cfg!(test) && std::env::var_os("VORTEXDL_TEST_MODE").is_none() {
                                        if let Err(error) = app_handle.notification().builder().title(format!("VortexDL — {label}"))
                                            .body(&task.filename).show() {
                                            tracing::warn!(%error, "could not show notification");
                                        }
                                    }
                                    sync_taskbar_progress(&app_handle, &mgr_events, &mut last_taskbar);
                                },
                                ManagerEvent::TaskProgress { .. } | ManagerEvent::TaskRemoved { .. } => {
                                    if let ManagerEvent::TaskRemoved { id } = &ev {
                                        notified_states.remove(id);
                                    }
                                    sync_taskbar_progress(&app_handle, &mgr_events, &mut last_taskbar);
                                },
                                _ => {},
                            }
                            if matches!(ev, ManagerEvent::IncomingBridgePrompt { .. }) {
                                focus_main_window(&app_handle);
                            }
                            let _ = app_handle.emit("vortex://event", &ev);
                        }
                    }
                }
            });

            // Start OS network monitor, local HTTP/WS bridge, and optional startup auto-resume.
            let mgr_bg = manager.clone();
            let shutdown_bg = shutdown.clone();
            tauri::async_runtime::spawn(async move {
                spawn_network_monitor(mgr_bg.clone(), shutdown_bg.clone());
                if let Err(err) = start_bridge(mgr_bg.clone(), port, shutdown_bg).await {
                    tracing::error!("failed to start local bridge on port {port}: {err}");
                }
                mgr_bg.resume_interrupted_on_startup().await;
            });

            app.manage(DesktopState { manager, shutdown });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.app_handle().state::<DesktopState>();
                if state.manager.get_settings().close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    state.manager.pause_all();
                    state.shutdown.cancel();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            list_tasks,
            get_settings,
            update_settings,
            set_global_speed_limit_kbps,
            get_bridge_status,
            inspect_url,
            add_download,
            inspect_video,
            inspect_playlist,
            add_playlist_downloads,
            add_video_download,
            get_video_tool_status,
            download_video_tools,
            expand_batch_preview,
            add_batch_downloads,
            pause_task,
            resume_task,
            pause_all,
            resume_all,
            clear_completed,
            remove_task,
            refresh_task_url,
            list_captured_media,
            schedule_task,
            cancel_post_action,
            trigger_post_action_now,
            scan_site_links,
            open_downloaded_file,
            show_in_folder,
        ])
        .run(tauri::generate_context!())
        .expect("error while running VortexDL desktop application");
}
