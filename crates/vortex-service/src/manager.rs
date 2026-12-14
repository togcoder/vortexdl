use crate::batch::expand_batch_urls;
use crate::db::{DbError, TaskStore};
use crate::models::{
    AddDownloadInput, AddVideoDownloadInput, AppSettings, BridgeStatus, CapturedMediaBatch,
    CapturedMediaItem, InspectResult, ManagerEvent, RefreshUrlInput, TaskKind, TaskRecord,
    VideoSourceMeta,
};
use crate::post_action::PostActionController;
use crate::utilities::{
    clipboard_url_is_new, extract_first_http_url, is_schedule_due, normalize_expected_sha256,
    parse_site_links, powershell_quote, sha256_mismatch,
};
use crate::video::{
    self, PlaylistInfo, VideoInfo, VideoOutcome, VideoRunOptions, VideoToolStatus,
    VideoToolsProgress,
};
use chrono::{DateTime, Utc};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use thiserror::Error;
use tokio::sync::{broadcast, Notify};
use tokio_util::sync::CancellationToken;
use vortex_core::{
    detect_protocol, Category, CategoryRules, DownloadEvent, DownloadOutcome, DownloadRequest,
    DownloadState, HttpClientConfig, HttpEngine, ResiliencePolicy, SpeedLimiter, VortexError,
};

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error("{0}")]
    Video(#[from] video::VideoError),
    #[error("database error: {0}")]
    Db(#[from] DbError),
    #[error("engine error: {0}")]
    Engine(#[from] VortexError),
    #[error("task not found: {0}")]
    NotFound(String),
    #[error("invalid request: {0}")]
    InvalidInput(String),
    #[error("bridge I/O error: {0}")]
    Io(#[from] std::io::Error),
}

struct RunningSlotGuard {
    active: Arc<AtomicUsize>,
    notify: Arc<Notify>,
}

impl Drop for RunningSlotGuard {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::AcqRel);
        self.notify.notify_waiters();
    }
}

/// Central download orchestrator backing both the Tauri Desktop UI and Local HTTP/WS Bridge.
pub struct DownloadManager {
    store: Arc<TaskStore>,
    tools_dir: PathBuf,
    video_tool_install: tokio::sync::Mutex<()>,
    pending_video_deletes: Mutex<HashMap<String, TaskRecord>>,
    engine_cfg: HttpClientConfig,
    policy: ResiliencePolicy,
    global_limiter: Arc<SpeedLimiter>,
    network_wakeup: Arc<Notify>,
    slot_notify: Arc<Notify>,
    active_running: Arc<AtomicUsize>,
    active_cancels: Mutex<HashMap<String, CancellationToken>>,
    live_tasks: RwLock<HashMap<String, TaskRecord>>,
    settings: RwLock<AppSettings>,
    captured_media: RwLock<Vec<CapturedMediaItem>>,
    events: broadcast::Sender<ManagerEvent>,
    bridge_running: AtomicBool,
    bridge_port: AtomicU16,
    interrupted_ids: Mutex<Vec<String>>,
    schedule_lock: tokio::sync::Mutex<()>,
    post_action: PostActionController,
}

impl DownloadManager {
    pub fn open(
        db_path: &Path,
        engine_cfg: HttpClientConfig,
        policy: ResiliencePolicy,
    ) -> Result<Arc<Self>, ServiceError> {
        let store = Arc::new(TaskStore::open(db_path)?);
        let tools_dir = db_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("tools");
        Self::from_store(store, tools_dir, engine_cfg, policy)
    }

    pub fn open_in_memory(
        engine_cfg: HttpClientConfig,
        policy: ResiliencePolicy,
    ) -> Result<Arc<Self>, ServiceError> {
        let store = Arc::new(TaskStore::open_in_memory()?);
        let tools_dir = std::env::temp_dir().join(format!("vortex-tools-{}", uuid::Uuid::new_v4()));
        Self::from_store(store, tools_dir, engine_cfg, policy)
    }

    fn from_store(
        store: Arc<TaskStore>,
        tools_dir: PathBuf,
        engine_cfg: HttpClientConfig,
        policy: ResiliencePolicy,
    ) -> Result<Arc<Self>, ServiceError> {
        let interrupted_ids = store.mark_interrupted_tasks_paused()?;
        let tasks = store.list_tasks()?;
        let settings = store.load_settings()?;
        let global_limiter = Arc::new(SpeedLimiter::new(
            settings.global_speed_limit_kbps.saturating_mul(1024),
        ));

        let mut map = HashMap::with_capacity(tasks.len());
        for t in tasks {
            map.insert(t.id.clone(), t);
        }

        let (events, _) = broadcast::channel(512);
        let bridge_port = settings.bridge_port;

        Ok(Arc::new(Self {
            store,
            tools_dir,
            video_tool_install: tokio::sync::Mutex::new(()),
            pending_video_deletes: Mutex::new(HashMap::new()),
            engine_cfg,
            policy,
            global_limiter,
            network_wakeup: Arc::new(Notify::new()),
            slot_notify: Arc::new(Notify::new()),
            active_running: Arc::new(AtomicUsize::new(0)),
            active_cancels: Mutex::new(HashMap::new()),
            live_tasks: RwLock::new(map),
            settings: RwLock::new(settings),
            captured_media: RwLock::new(Vec::new()),
            events,
            bridge_running: AtomicBool::new(false),
            bridge_port: AtomicU16::new(bridge_port),
            interrupted_ids: Mutex::new(interrupted_ids),
            schedule_lock: tokio::sync::Mutex::new(()),
            post_action: PostActionController::default(),
        }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ManagerEvent> {
        self.events.subscribe()
    }

    pub fn emit_event(&self, ev: ManagerEvent) {
        let _ = self.events.send(ev);
    }

    pub fn notify_network_up(&self) {
        self.network_wakeup.notify_waiters();
    }

    pub fn set_bridge_status(&self, running: bool, port: u16) {
        self.bridge_running.store(running, Ordering::Release);
        self.bridge_port.store(port, Ordering::Release);
    }

    pub fn bridge_status(&self) -> BridgeStatus {
        let tasks = self.live_tasks.read().expect("live_tasks lock poisoned");
        let active_tasks = tasks
            .values()
            .filter(|t| {
                matches!(
                    t.state,
                    DownloadState::Queued
                        | DownloadState::Probing
                        | DownloadState::Downloading
                        | DownloadState::WaitingForNetwork { .. }
                )
            })
            .count();
        let needs_refresh_count = tasks
            .values()
            .filter(|t| matches!(t.state, DownloadState::NeedsRefresh { .. }))
            .count();
        BridgeStatus {
            version: env!("CARGO_PKG_VERSION").to_string(),
            status: if self.bridge_running.load(Ordering::Acquire) {
                "ok".to_string()
            } else {
                "starting".to_string()
            },
            port: self.bridge_port.load(Ordering::Acquire),
            active_tasks,
            needs_refresh_count,
        }
    }

    pub async fn resume_interrupted_on_startup(self: &Arc<Self>) {
        let auto = self
            .settings
            .read()
            .expect("settings lock")
            .auto_resume_on_startup;
        if !auto {
            return;
        }
        let ids: Vec<String> = {
            let mut guard = self.interrupted_ids.lock().expect("interrupted lock");
            std::mem::take(&mut *guard)
        };
        for id in ids {
            if self.get_task(&id).is_some_and(|t| t.scheduled_at.is_none()) {
                let _ = self.start_or_resume(&id).await;
            }
        }
    }

    /// Starts the one-second timer; the caller owns shutdown for the whole application.
    pub fn spawn_scheduler(
        self: &Arc<Self>,
        shutdown: CancellationToken,
    ) -> tokio::task::JoinHandle<()> {
        let manager = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    biased;
                    _ = shutdown.cancelled() => break,
                    _ = interval.tick() => {
                        manager.scheduler_tick().await;
                        manager.post_action_tick().await;
                    }
                }
            }
        })
    }

    pub async fn scheduler_tick(self: &Arc<Self>) -> usize {
        let _lock = self.schedule_lock.lock().await;
        let now = Utc::now();
        let mut due: Vec<_> = self
            .list_tasks()
            .into_iter()
            .filter(|task| {
                matches!(task.state, DownloadState::Queued | DownloadState::Paused)
                    && is_schedule_due(task.scheduled_at, now)
            })
            .collect();
        due.sort_by_key(|task| task.scheduled_at);
        let mut started = 0;
        for task in due {
            if self.start_or_resume(&task.id).await.is_ok() {
                started += 1;
            }
        }
        started
    }

    pub async fn schedule_task(
        &self,
        id: &str,
        scheduled_at: Option<DateTime<Utc>>,
    ) -> Result<TaskRecord, ServiceError> {
        let _lock = self.schedule_lock.lock().await;
        let task = self
            .get_task(id)
            .ok_or_else(|| ServiceError::NotFound(id.into()))?;
        if scheduled_at.is_some()
            && (!matches!(task.state, DownloadState::Queued | DownloadState::Paused)
                || self
                    .active_cancels
                    .lock()
                    .expect("cancels lock")
                    .contains_key(id))
        {
            return Err(ServiceError::InvalidInput(
                "Hãy tạm dừng tác vụ trước khi đặt lịch tải.".into(),
            ));
        }
        self.mutate_task(id, true, |task| {
            // A scheduled Queued task has no worker. Cancelling must leave a resumable
            // Paused task rather than a permanently queued row without an executor.
            if scheduled_at.is_none() && task.scheduled_at.is_some()
                && matches!(task.state, DownloadState::Queued) {
                task.state = DownloadState::Paused;
            }
            task.scheduled_at = scheduled_at;
        }).ok_or_else(|| ServiceError::NotFound(id.into()))
    }

    async fn post_action_tick(&self) {
        let states: Vec<_> = self
            .list_tasks()
            .into_iter()
            .map(|task| task.state)
            .collect();
        self.post_action
            .tick(
                &self.get_settings(),
                &states,
                self.active_running.load(Ordering::Acquire) > 0,
                |ev| self.emit_event(ev),
            )
            .await;
    }

    pub async fn cancel_post_action(&self) {
        self.post_action.cancel(|ev| self.emit_event(ev)).await;
    }

    pub async fn trigger_post_action_now(&self) -> Result<(), ServiceError> {
        let states: Vec<_> = self
            .list_tasks()
            .into_iter()
            .map(|task| task.state)
            .collect();
        self.post_action
            .trigger_now(
                &states,
                self.active_running.load(Ordering::Acquire) > 0,
                |ev| self.emit_event(ev),
            )
            .await
            .map_err(ServiceError::InvalidInput)
    }

    /// Records the last clipboard URL even when it already exists in the task list.
    pub fn accept_clipboard_url(
        &self,
        text: &str,
        previous: &mut Option<String>,
    ) -> Option<String> {
        let url = extract_first_http_url(text)?;
        let tasks = self.live_tasks.read().expect("live_tasks lock");
        let is_new = clipboard_url_is_new(
            &url,
            previous.as_deref(),
            tasks.values().map(|t| t.url.as_str()),
        );
        *previous = Some(url.clone());
        is_new.then_some(url)
    }

    pub async fn scan_site_links(
        &self,
        url: &str,
        filters: Vec<String>,
        limit: usize,
    ) -> Result<Vec<String>, ServiceError> {
        let url = reqwest::Url::parse(url.trim())
            .map_err(|e| ServiceError::InvalidInput(e.to_string()))?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err(ServiceError::InvalidInput(
                "URL trang phải bắt đầu bằng http:// hoặc https://.".into(),
            ));
        }
        let cfg = self.effective_client_config();
        let mut builder = reqwest::Client::builder()
            .user_agent(&cfg.user_agent)
            .connect_timeout(cfg.connect_timeout)
            .timeout(std::time::Duration::from_secs(30));
        if cfg.no_proxy {
            builder = builder.no_proxy();
        } else if let Some(proxy) = cfg.proxy.as_deref().filter(|s| !s.trim().is_empty()) {
            builder = builder.proxy(
                reqwest::Proxy::all(proxy)
                    .map_err(|e| ServiceError::InvalidInput(e.to_string()))?,
            );
        }
        let client = builder
            .build()
            .map_err(|e| ServiceError::InvalidInput(e.to_string()))?;
        let mut response = client
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| ServiceError::InvalidInput(format!("Không đọc được trang: {e}")))?;
        let base = response.url().clone();
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| ServiceError::InvalidInput(e.to_string()))?
        {
            if body.len() + chunk.len() > 8 * 1024 * 1024 {
                return Err(ServiceError::InvalidInput(
                    "Trang vượt giới hạn 8 MiB.".into(),
                ));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(parse_site_links(
            &String::from_utf8_lossy(&body),
            &base,
            &filters,
            limit.min(500),
        ))
    }

    pub fn get_settings(&self) -> AppSettings {
        self.settings.read().expect("settings lock").clone()
    }

    pub fn update_settings(&self, new_settings: AppSettings) -> Result<AppSettings, ServiceError> {
        self.store.save_settings(&new_settings)?;
        self.global_limiter
            .set_limit_bps(new_settings.global_speed_limit_kbps.saturating_mul(1024));
        *self.settings.write().expect("settings lock") = new_settings.clone();
        self.slot_notify.notify_waiters();
        self.emit_event(ManagerEvent::SettingsUpdated {
            settings: new_settings.clone(),
        });
        Ok(new_settings)
    }

    pub fn set_global_speed_limit_kbps(&self, kbps: u64) -> Result<AppSettings, ServiceError> {
        let mut s = self.get_settings();
        s.global_speed_limit_kbps = kbps;
        self.update_settings(s)
    }

    pub fn list_tasks(&self) -> Vec<TaskRecord> {
        let mut list: Vec<TaskRecord> = self
            .live_tasks
            .read()
            .expect("live_tasks lock")
            .values()
            .cloned()
            .collect();
        list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        list
    }

    pub fn get_task(&self, id: &str) -> Option<TaskRecord> {
        self.live_tasks
            .read()
            .expect("live_tasks lock")
            .get(id)
            .cloned()
    }

    pub fn list_captured_media(&self) -> Vec<CapturedMediaItem> {
        self.captured_media.read().expect("media lock").clone()
    }

    pub fn record_captured_media_batch(&self, batch: CapturedMediaBatch) {
        let mut media = self.captured_media.write().expect("media lock");
        for mut item in batch.streams {
            if item.tab_id.is_none() {
                item.tab_id = batch.tab_id;
            }
            if item.page_url.is_none() {
                item.page_url = batch.page_url.clone();
            }
            if item.page_title.is_none() {
                item.page_title = batch.page_title.clone();
            }
            if media.iter().any(|existing| existing.url == item.url) {
                continue;
            }
            media.insert(0, item.clone());
            self.emit_event(ManagerEvent::MediaCaptured { item });
        }
        if media.len() > 200 {
            media.truncate(200);
        }
    }

    fn effective_client_config(&self) -> HttpClientConfig {
        let mut cfg = self.engine_cfg.clone();
        if cfg.proxy.is_none() {
            let proxy = self.get_settings().proxy_url;
            let trimmed = proxy.trim();
            if !trimmed.is_empty() {
                cfg.proxy = Some(trimmed.to_string());
            }
        }
        cfg
    }

    fn effective_proxy_url(&self) -> Option<String> {
        self.effective_client_config().proxy
    }

    /// Probes a URL and returns metadata plus a collision-free suggested destination path.
    pub async fn inspect_url(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
    ) -> Result<InspectResult, ServiceError> {
        let engine = HttpEngine::new(self.effective_client_config(), self.policy.clone())?;
        let hdrs = to_header_map(headers)?;
        let cancel = CancellationToken::new();
        let remote = engine.probe(url, &hdrs, &cancel, None).await?;
        let filename = sanitize_filename(
            remote
                .filename
                .as_deref()
                .unwrap_or_else(|| fallback_filename_from_url(&remote.final_url)),
        );
        let category = CategoryRules::classify(
            Some(&filename),
            &remote.final_url,
            remote.content_type.as_deref(),
        );
        let protocol = detect_protocol(&remote.final_url, remote.content_type.as_deref());
        let suggested_dest = self.build_unique_dest(&filename, category);

        Ok(InspectResult {
            final_url: remote.final_url,
            filename,
            size_bytes: remote.identity.size,
            size_known: remote.size_known,
            resumable: remote.resumable,
            content_type: remote.content_type,
            category,
            protocol,
            etag: remote.identity.etag,
            suggested_dest: suggested_dest.to_string_lossy().to_string(),
        })
    }

    pub async fn add_download(
        self: &Arc<Self>,
        input: AddDownloadInput,
    ) -> Result<TaskRecord, ServiceError> {
        let trimmed_url = input.url.trim();
        if trimmed_url.is_empty() {
            return Err(ServiceError::InvalidInput("URL cannot be empty".into()));
        }

        let expected_sha256 = normalize_expected_sha256(input.expected_sha256.as_deref())
            .map_err(ServiceError::InvalidInput)?;
        let settings = self.get_settings();
        let raw_name = input
            .filename
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| fallback_filename_from_url(trimmed_url));
        let filename = sanitize_filename(raw_name);
        let category = CategoryRules::classify(Some(&filename), trimmed_url, None);
        let protocol = detect_protocol(trimmed_url, None);

        let dest = match input
            .dest_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(explicit) => PathBuf::from(explicit),
            None => self.build_unique_dest(&filename, category),
        };

        let final_filename = dest
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string())
            .unwrap_or(filename);

        let now = Utc::now();
        let initial_state = if input.auto_start && !input.create_paused {
            DownloadState::Queued
        } else {
            DownloadState::Paused
        };

        let task = TaskRecord {
            kind: TaskKind::Http,
            source_meta: None,
            id: uuid::Uuid::new_v4().to_string(),
            url: trimmed_url.to_string(),
            final_url: trimmed_url.to_string(),
            dest_path: dest.to_string_lossy().to_string(),
            filename: final_filename,
            category,
            protocol,
            state: initial_state,
            total_bytes: 0,
            downloaded_bytes: 0,
            speed_bps: 0,
            active_connections: 0,
            target_connections: input
                .connections
                .unwrap_or(settings.default_connections)
                .clamp(1, 64),
            resumable: false,
            etag: None,
            last_modified: None,
            headers: input.headers,
            mirrors: input.mirrors,
            connections: input
                .connections
                .unwrap_or(settings.default_connections)
                .clamp(1, 64),
            verify_sha256: input.verify_sha256 || expected_sha256.is_some(),
            expected_sha256,
            hash_verified: false,
            scheduled_at: input.scheduled_at,
            extracted_path: None,
            extract_error: None,
            sha256: None,
            error_message: None,
            segments: Vec::new(),
            created_at: now,
            updated_at: now,
        };

        self.store.upsert_task(&task)?;
        self.live_tasks
            .write()
            .expect("live_tasks lock")
            .insert(task.id.clone(), task.clone());
        self.emit_event(ManagerEvent::TaskAdded { task: task.clone() });

        if input.auto_start && !input.create_paused && input.scheduled_at.is_none() {
            self.start_or_resume(&task.id).await?;
        }

        Ok(task)
    }

    pub fn get_video_tool_status(&self) -> VideoToolStatus {
        video::resolve_video_tools(&self.get_settings(), &self.tools_dir).into()
    }

    pub async fn download_video_tools<F>(
        &self,
        on_progress: F,
    ) -> Result<VideoToolStatus, ServiceError>
    where
        F: Fn(VideoToolsProgress) + Send + Sync,
    {
        let _install_guard = self.video_tool_install.lock().await;
        let tools = video::resolve_video_tools(&self.get_settings(), &self.tools_dir);
        if tools.ytdlp.is_none() {
            video::download_ytdlp(&self.tools_dir, |downloaded, total| {
                on_progress(VideoToolsProgress {
                    downloaded,
                    total,
                    stage: "yt-dlp".into(),
                });
            })
            .await?;
        }
        if tools.ffmpeg.is_none() {
            on_progress(VideoToolsProgress {
                downloaded: 0,
                total: 0,
                stage: "ffmpeg".into(),
            });
            video::ensure_ffmpeg_with_progress(&self.tools_dir, |downloaded, total| {
                on_progress(VideoToolsProgress {
                    downloaded,
                    total,
                    stage: "ffmpeg".into(),
                });
            })
            .await?;
        }
        on_progress(VideoToolsProgress {
            downloaded: 0,
            total: 0,
            stage: "completed".into(),
        });
        Ok(self.get_video_tool_status())
    }

    pub async fn inspect_video_url(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
    ) -> Result<VideoInfo, ServiceError> {
        let tools = video::resolve_video_tools(&self.get_settings(), &self.tools_dir);
        let proxy = self.effective_proxy_url();
        Ok(video::inspect_video(&tools, url.trim(), headers, proxy.as_deref()).await?)
    }

    pub async fn inspect_playlist_url(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
        limit: usize,
    ) -> Result<PlaylistInfo, ServiceError> {
        let tools = video::resolve_video_tools(&self.get_settings(), &self.tools_dir);
        let proxy = self.effective_proxy_url();
        Ok(video::inspect_playlist(&tools, url.trim(), headers, proxy.as_deref(), limit).await?)
    }

    pub async fn add_playlist_downloads(
        self: &Arc<Self>,
        items: Vec<AddVideoDownloadInput>,
    ) -> Result<Vec<TaskRecord>, ServiceError> {
        let mut created = Vec::with_capacity(items.len());
        for item in items {
            created.push(self.add_video_download(item).await?);
        }
        Ok(created)
    }

    pub async fn add_video_download(
        self: &Arc<Self>,
        input: AddVideoDownloadInput,
    ) -> Result<TaskRecord, ServiceError> {
        let url = input.url.trim();
        video::validate_video_input(url, &input.headers)
            .map_err(|e| ServiceError::InvalidInput(e.to_string()))?;
        let expected_sha256 = normalize_expected_sha256(input.expected_sha256.as_deref())
            .map_err(ServiceError::InvalidInput)?;
        let settings = self.get_settings();
        let format_id = input
            .format_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&settings.video_format)
            .to_owned();
        let mut meta = input.source_meta.unwrap_or_else(|| VideoSourceMeta {
            // Keep enqueue fast: the browser extension posts this endpoint with a 1.5-3s
            // budget, so metadata extraction must not block the response. The worker
            // enriches title/thumbnail/formats before it starts yt-dlp.
            title: "Video".into(),
            thumbnail: None,
            duration_secs: None,
            format_id: format_id.clone(),
            webpage_url: url.into(),
            output_template: None,
            subtitles: input.subtitles,
            audio_only_mp3: input.audio_only_mp3,
        });
        meta.format_id = format_id;
        meta.subtitles = meta.subtitles || input.subtitles;
        meta.audio_only_mp3 = meta.audio_only_mp3 || input.audio_only_mp3;
        let id = uuid::Uuid::new_v4().to_string();
        let title: String = sanitize_filename(&meta.title).chars().take(120).collect();
        let ext = if meta.audio_only_mp3 { "mp3" } else { "mp4" };
        let cat = if meta.audio_only_mp3 {
            Category::Audio
        } else {
            Category::Video
        };
        let filename = format!("{title} [{}].{ext}", &id[..8]);
        let destination = input
            .dest_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.build_unique_dest(&filename, cat));
        let stem = destination
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("video");
        // Escape literal percent signs so yt-dlp interprets only our extension placeholder.
        let template = destination.with_file_name(format!("{}.%(ext)s", stem.replace('%', "%%")));
        meta.output_template = Some(template.to_string_lossy().into_owned());
        let now = Utc::now();
        let task = TaskRecord {
            id,
            kind: TaskKind::Video,
            source_meta: Some(meta),
            url: url.into(),
            final_url: url.into(),
            filename: destination
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            dest_path: destination.to_string_lossy().into_owned(),
            category: cat,
            protocol: vortex_core::ProtocolKind::MediaPage,
            state: if input.auto_start {
                DownloadState::Queued
            } else {
                DownloadState::Paused
            },
            total_bytes: 0,
            downloaded_bytes: 0,
            speed_bps: 0,
            active_connections: 0,
            target_connections: 1,
            resumable: true,
            etag: None,
            last_modified: None,
            headers: input.headers,
            mirrors: Vec::new(),
            connections: 1,
            verify_sha256: input.verify_sha256 || expected_sha256.is_some(),
            expected_sha256,
            hash_verified: false,
            scheduled_at: None,
            extracted_path: None,
            extract_error: None,
            sha256: None,
            error_message: None,
            segments: Vec::new(),
            created_at: now,
            updated_at: now,
        };
        self.store.upsert_task(&task)?;
        self.live_tasks
            .write()
            .expect("live_tasks lock")
            .insert(task.id.clone(), task.clone());
        self.emit_event(ManagerEvent::TaskAdded { task: task.clone() });
        if input.auto_start {
            self.start_or_resume(&task.id).await?;
        }
        Ok(task)
    }

    pub async fn add_batch(
        self: &Arc<Self>,
        pattern: &str,
        connections: Option<usize>,
        auto_start: bool,
    ) -> Result<Vec<TaskRecord>, ServiceError> {
        let urls = expand_batch_urls(pattern, 250).map_err(ServiceError::InvalidInput)?;
        let mut created = Vec::with_capacity(urls.len());
        for url in urls {
            let t = self
                .add_download(AddDownloadInput {
                    url,
                    filename: None,
                    dest_path: None,
                    headers: HashMap::new(),
                    mirrors: Vec::new(),
                    connections,
                    verify_sha256: false,
                    expected_sha256: None,
                    scheduled_at: None,
                    auto_start,
                    create_paused: !auto_start,
                })
                .await?;
            created.push(t);
        }
        Ok(created)
    }

    pub async fn start_or_resume(self: &Arc<Self>, id: &str) -> Result<(), ServiceError> {
        let task = self
            .get_task(id)
            .ok_or_else(|| ServiceError::NotFound(id.to_string()))?;

        if matches!(task.state, DownloadState::Completed) {
            return Ok(());
        }

        let cancel = {
            let mut cancels = self.active_cancels.lock().expect("cancels lock");
            if cancels.contains_key(id) {
                return Ok(());
            }
            let c = CancellationToken::new();
            cancels.insert(id.to_string(), c.clone());
            c
        };

        self.mutate_task(id, true, |t| {
            t.state = DownloadState::Queued;
            t.scheduled_at = None;
            t.hash_verified = false;
            t.sha256 = None;
            t.extract_error = None;
            t.error_message = None;
        });

        let mgr = self.clone();
        let task_id = id.to_string();
        tokio::spawn(async move {
            mgr.run_task_worker(task_id, cancel).await;
        });

        Ok(())
    }

    async fn run_task_worker(self: Arc<Self>, task_id: String, cancel: CancellationToken) {
        // Wait for an execution slot under max_concurrent_downloads.
        loop {
            if cancel.is_cancelled() {
                self.finish_cancelled_in_queue(&task_id);
                return;
            }
            let max_conc = self
                .settings
                .read()
                .expect("settings lock")
                .max_concurrent_downloads
                .max(1);
            let current = self.active_running.load(Ordering::Acquire);
            if current < max_conc {
                if self
                    .active_running
                    .compare_exchange(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    break;
                }
                continue;
            }
            tokio::select! {
                _ = cancel.cancelled() => {
                    self.finish_cancelled_in_queue(&task_id);
                    return;
                }
                _ = self.slot_notify.notified() => {}
            }
        }

        let _slot_guard = RunningSlotGuard {
            active: self.active_running.clone(),
            notify: self.slot_notify.clone(),
        };

        let mut task = match self.get_task(&task_id) {
            Some(t) => t,
            None => {
                self.cleanup_removed_video(&task_id);
                self.active_cancels
                    .lock()
                    .expect("cancels lock")
                    .remove(&task_id);
                return;
            }
        };

        if task.kind == TaskKind::Video {
            self.run_video_task_worker(task_id, task, cancel).await;
            return;
        }

        let Ok(engine) = HttpEngine::new(self.effective_client_config(), self.policy.clone()) else {
            self.active_cancels
                .lock()
                .expect("cancels lock")
                .remove(&task_id);
            self.mutate_task(&task_id, true, |t| {
                t.state = DownloadState::Failed {
                    reason: "Failed to construct HTTP engine".into(),
                };
                t.error_message = Some("Failed to construct HTTP engine".into());
            });
            return;
        };

        let hdrs = to_header_map(&task.headers).unwrap_or_default();
        let (tx, mut rx) = broadcast::channel(256);
        let mgr_obs = self.clone();
        let obs_id = task_id.clone();
        let obs_handle = tokio::spawn(async move {
            while let Ok(ev) = rx.recv().await {
                match ev {
                    DownloadEvent::StateChanged(new_state) => {
                        let is_terminal = matches!(
                            new_state,
                            DownloadState::Paused
                                | DownloadState::Completed
                                | DownloadState::NeedsRefresh { .. }
                                | DownloadState::Failed { .. }
                        );
                        if !is_terminal {
                            mgr_obs.mutate_task_live(&obs_id, |t| {
                                t.state = new_state;
                            });
                        }
                    }
                    DownloadEvent::Progress(snap) => {
                        mgr_obs.mutate_task(&obs_id, false, |t| {
                            t.total_bytes = snap.total_bytes;
                            t.downloaded_bytes = snap.downloaded_bytes;
                            t.speed_bps = snap.speed_bps;
                            t.active_connections = snap.active_connections;
                            t.target_connections = snap.target_connections;
                            t.resumable = snap.resumable;
                            t.segments = snap.segments.clone();
                        });
                        mgr_obs.emit_event(ManagerEvent::TaskProgress {
                            id: obs_id.clone(),
                            snapshot: snap,
                        });
                    }
                    _ => {}
                }
            }
        });

        // Best-effort quick metadata enrichment before starting download if size unknown.
        if task.total_bytes == 0 {
            if let Ok(remote) = engine
                .probe_with_wakeup(
                    &task.url,
                    &hdrs,
                    &cancel,
                    Some(&self.network_wakeup),
                    Some(&tx),
                )
                .await
            {
                let detected_cat = CategoryRules::classify(
                    remote.filename.as_deref().or(Some(&task.filename)),
                    &remote.final_url,
                    remote.content_type.as_deref(),
                );
                let detected_proto =
                    detect_protocol(&remote.final_url, remote.content_type.as_deref());
                let has_part =
                    vortex_core::storage::part_path(Path::new(&task.dest_path)).exists();
                let fallback_name = sanitize_filename(fallback_filename_from_url(&task.url));
                let renamed_dest = if task.downloaded_bytes == 0
                    && !has_part
                    && task.filename == fallback_name
                {
                    remote
                        .filename
                        .as_deref()
                        .map(sanitize_filename)
                        .filter(|n| !n.is_empty() && n != &task.filename)
                        .map(|n| self.build_unique_dest(&n, detected_cat))
                } else {
                    None
                };

                if let Some(updated) = self.mutate_task(&task_id, true, |t| {
                    t.final_url = remote.final_url;
                    t.total_bytes = remote.identity.size;
                    t.resumable = remote.resumable;
                    t.etag = remote.identity.etag;
                    t.last_modified = remote.identity.last_modified;
                    t.category = detected_cat;
                    t.protocol = detected_proto;
                    if let Some(ref dest) = renamed_dest {
                        t.dest_path = dest.to_string_lossy().into_owned();
                        if let Some(name) = dest.file_name().and_then(|s| s.to_str()) {
                            t.filename = name.to_string();
                        }
                    }
                }) {
                    task = updated;
                }
            }
        }

        let mut req = DownloadRequest::new(&task.url, PathBuf::from(&task.dest_path));
        req.connections = task.connections;
        req.headers = hdrs;
        req.mirrors = task.mirrors.clone();
        req.verify_sha256 = task.verify_sha256;
        req.network_wakeup = Some(self.network_wakeup.clone());

        let result = engine
            .download(&req, self.global_limiter.clone(), cancel, Some(tx))
            .await;

        let _ = obs_handle.await;
        self.active_cancels
            .lock()
            .expect("cancels lock")
            .remove(&task_id);

        match result {
            Ok(DownloadOutcome::Completed {
                total_bytes,
                sha256,
                ..
            }) => {
                self.complete_task(&task_id, total_bytes, sha256).await;
            }
            Ok(DownloadOutcome::Paused {
                downloaded_bytes,
                total_bytes,
            }) => {
                self.mutate_task(&task_id, true, |t| {
                    t.state = DownloadState::Paused;
                    t.downloaded_bytes = downloaded_bytes;
                    if total_bytes > 0 {
                        t.total_bytes = total_bytes;
                    }
                    t.speed_bps = 0;
                    t.active_connections = 0;
                });
            }
            Ok(DownloadOutcome::NeedsRefresh {
                status,
                downloaded_bytes,
                total_bytes,
                reason,
            }) => {
                self.mutate_task(&task_id, true, |t| {
                    t.state = DownloadState::NeedsRefresh {
                        status,
                        reason: reason.clone(),
                    };
                    t.downloaded_bytes = downloaded_bytes;
                    if total_bytes > 0 {
                        t.total_bytes = total_bytes;
                    }
                    t.speed_bps = 0;
                    t.active_connections = 0;
                    t.error_message = Some(reason);
                });
            }
            Err(err) => {
                let msg = err.to_string();
                self.mutate_task(&task_id, true, |t| {
                    t.state = DownloadState::Failed {
                        reason: msg.clone(),
                    };
                    t.speed_bps = 0;
                    t.active_connections = 0;
                    t.error_message = Some(msg);
                });
            }
        }
    }

    async fn run_video_task_worker(
        self: &Arc<Self>,
        task_id: String,
        task: TaskRecord,
        cancel: CancellationToken,
    ) {
        let tools = video::resolve_video_tools(&self.get_settings(), &self.tools_dir);
        let proxy_opt = self.effective_proxy_url();
        let meta_subtitles = task.source_meta.as_ref().is_some_and(|m| m.subtitles);
        let meta_mp3 = task.source_meta.as_ref().is_some_and(|m| m.audio_only_mp3);
        // Tasks enqueued from the browser extension only carry a placeholder title so the
        // bridge can answer immediately. Enrich them here (once, before any bytes are
        // written) so the file keeps a human-readable name and the UI shows real metadata.
        let needs_meta = task
            .source_meta
            .as_ref()
            .map(|m| m.title.trim().is_empty() || m.title == "Video")
            .unwrap_or(true);
        if needs_meta && tools.ytdlp.is_some() && task.downloaded_bytes == 0 {
            if let Ok(info) =
                video::inspect_video(&tools, &task.url, &task.headers, proxy_opt.as_deref()).await
            {
                let id8: String = task.id.chars().take(8).collect();
                let title: String = sanitize_filename(&info.title).chars().take(120).collect();
                let ext = if meta_mp3 { "mp3" } else { "mp4" };
                let cat = if meta_mp3 {
                    Category::Audio
                } else {
                    Category::Video
                };
                let filename = format!("{title} [{id8}].{ext}");
                let destination = self.build_unique_dest(&filename, cat);
                let stem = destination
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("video")
                    .replace('%', "%%");
                let template = destination
                    .with_file_name(format!("{stem}.%(ext)s"))
                    .to_string_lossy()
                    .into_owned();
                self.mutate_task(&task_id, true, |t| {
                    t.source_meta = Some(VideoSourceMeta {
                        title: info.title.clone(),
                        thumbnail: info.thumbnail.clone(),
                        duration_secs: info.duration_secs,
                        format_id: t
                            .source_meta
                            .as_ref()
                            .map(|m| m.format_id.clone())
                            .unwrap_or_else(|| video::BEST_VIDEO_FORMAT.into()),
                        webpage_url: info.webpage_url.clone(),
                        output_template: Some(template.clone()),
                        subtitles: meta_subtitles,
                        audio_only_mp3: meta_mp3,
                    });
                    t.dest_path = destination.to_string_lossy().into_owned();
                    t.filename = destination
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                });
            }
        }
        let enriched = self.get_task(&task_id).unwrap_or(task);
        let task = enriched;
        let meta = task.source_meta.as_ref();
        let format = meta
            .map(|m| m.format_id.as_str())
            .unwrap_or(video::BEST_VIDEO_FORMAT);
        let template = meta
            .and_then(|m| m.output_template.as_deref())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(&task.dest_path).with_extension("%(ext)s"));
        let run_opts = VideoRunOptions {
            proxy_url: proxy_opt.as_deref(),
            subtitles: meta.is_some_and(|m| m.subtitles),
            audio_only_mp3: meta.is_some_and(|m| m.audio_only_mp3),
        };

        let mut net_attempts: u32 = 0;
        let mut outage_start: Option<std::time::Instant> = None;
        let last_downloaded = std::sync::atomic::AtomicU64::new(task.downloaded_bytes);

        let outcome = loop {
            self.mutate_task_live(&task_id, |t| {
                t.state = DownloadState::Downloading;
                t.active_connections = 1;
                t.target_connections = 1;
                t.resumable = true;
                t.segments.clear();
            });
            let mut args = Vec::new();
            let limit = self.get_settings().global_speed_limit_kbps;
            if limit > 0 {
                args.extend(["--limit-rate".into(), format!("{}K", limit)]);
            }
            let prev_seen = last_downloaded.load(Ordering::Relaxed);
            let run_result = video::run_video_download(
                &tools,
                &task.url,
                &task.headers,
                format,
                &template,
                &args,
                &run_opts,
                cancel.clone(),
                |progress| {
                    if progress.downloaded > last_downloaded.load(Ordering::Relaxed) {
                        last_downloaded.store(progress.downloaded, Ordering::Relaxed);
                    }
                    let snapshot = vortex_core::ProgressSnapshot {
                        downloaded_bytes: progress.downloaded,
                        total_bytes: progress.total,
                        speed_bps: progress.speed,
                        active_connections: 1,
                        target_connections: 1,
                        resumable: true,
                        segments: Vec::new(),
                    };
                    self.mutate_task(&task_id, false, |t| {
                        t.downloaded_bytes = snapshot.downloaded_bytes;
                        t.total_bytes = snapshot.total_bytes;
                        t.speed_bps = snapshot.speed_bps;
                    });
                    self.emit_event(ManagerEvent::TaskProgress {
                        id: task_id.clone(),
                        snapshot,
                    });
                },
            )
            .await;

            match run_result {
                Ok(VideoOutcome::Failed { message })
                    if !cancel.is_cancelled()
                        && video::is_transient_video_network_error(&message) =>
                {
                    if last_downloaded.load(Ordering::Relaxed) > prev_seen {
                        net_attempts = 0;
                        outage_start = None;
                    }
                    let start = *outage_start.get_or_insert_with(std::time::Instant::now);
                    if let Some(max_wait) = self.policy.max_network_wait {
                        if start.elapsed() >= max_wait {
                            break VideoOutcome::Failed { message };
                        }
                    }
                    net_attempts = net_attempts.saturating_add(1);
                    let backoff = self.policy.backoff_for_attempt(net_attempts);
                    self.mutate_task_live(&task_id, |t| {
                        t.state = DownloadState::WaitingForNetwork {
                            reason: message.clone(),
                            retry_in_ms: backoff.as_millis() as u64,
                            attempt: net_attempts,
                        };
                        t.speed_bps = 0;
                        t.active_connections = 0;
                    });
                    let cancelled = tokio::select! {
                        _ = cancel.cancelled() => true,
                        _ = self.network_wakeup.notified() => false,
                        _ = tokio::time::sleep(backoff) => false,
                    };
                    if cancelled {
                        break VideoOutcome::Paused {
                            downloaded: last_downloaded.load(Ordering::Relaxed),
                        };
                    }
                    continue;
                }
                Ok(outcome) => break outcome,
                Err(error) => {
                    break VideoOutcome::Failed {
                        message: error.to_string(),
                    };
                }
            }
        };
        self.active_cancels
            .lock()
            .expect("cancels lock")
            .remove(&task_id);
        match outcome {
            VideoOutcome::Completed {
                final_path,
                total_bytes,
            } => {
                let mut sha256 = None;
                let mut verify_error = None;
                if (task.verify_sha256 || task.expected_sha256.is_some())
                    && self.get_task(&task_id).is_some()
                {
                    self.mutate_task(&task_id, true, |t| t.state = DownloadState::Verifying);
                    let path = final_path.clone();
                    match tokio::task::spawn_blocking(move || vortex_core::compute_sha256(&path))
                        .await
                    {
                        Ok(Ok(hash)) => sha256 = Some(hash),
                        Ok(Err(error)) => verify_error = Some(error.to_string()),
                        Err(error) => verify_error = Some(error.to_string()),
                    }
                }
                self.mutate_task(&task_id, true, |t| {
                    t.dest_path = final_path.to_string_lossy().into_owned();
                    t.filename = final_path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    t.total_bytes = total_bytes;
                    t.downloaded_bytes = total_bytes;
                    t.speed_bps = 0;
                    t.active_connections = 0;
                    t.sha256 = sha256.clone();
                    t.state = match &verify_error {
                        Some(reason) => DownloadState::Failed {
                            reason: reason.clone(),
                        },
                        None => DownloadState::Verifying,
                    };
                    t.error_message = verify_error.clone();
                });
                if verify_error.is_none() {
                    self.complete_task(&task_id, total_bytes, sha256).await;
                }
            }
            VideoOutcome::Paused { downloaded } => {
                self.mutate_task(&task_id, true, |t| {
                    t.state = DownloadState::Paused;
                    t.downloaded_bytes = t.downloaded_bytes.max(downloaded);
                    t.speed_bps = 0;
                    t.active_connections = 0;
                });
            }
            VideoOutcome::Failed { message } => {
                let status = [401u16, 403, 410]
                    .into_iter()
                    .find(|status| message.contains(&status.to_string()));
                self.mutate_task(&task_id, true, |t| {
                    t.state = match status {
                        Some(status) => DownloadState::NeedsRefresh {
                            status,
                            reason: message.clone(),
                        },
                        None => DownloadState::Failed {
                            reason: message.clone(),
                        },
                    };
                    t.error_message = Some(message);
                    t.speed_bps = 0;
                    t.active_connections = 0;
                });
            }
        }
        self.cleanup_removed_video(&task_id);
    }

    async fn complete_task(&self, id: &str, total_bytes: u64, sha256: Option<String>) {
        let completed = self.mutate_task(id, true, |task| {
            let mismatch = sha256_mismatch(task.expected_sha256.as_deref(), sha256.as_deref());
            task.hash_verified = task.expected_sha256.is_some() && mismatch.is_none();
            task.state = match &mismatch {
                Some(reason) => DownloadState::Failed {
                    reason: reason.clone(),
                },
                None => DownloadState::Completed,
            };
            task.error_message = mismatch;
            task.total_bytes = total_bytes;
            task.downloaded_bytes = total_bytes;
            task.speed_bps = 0;
            task.active_connections = 0;
            task.sha256 = sha256;
        });
        if let Some(task) = completed.filter(|t| matches!(t.state, DownloadState::Completed)) {
            self.post_action.completed();
            if self.get_settings().auto_extract
                && Path::new(&task.dest_path)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            {
                self.extract_zip(&task).await;
            }
        }
    }

    async fn extract_zip(&self, task: &TaskRecord) {
        let destination = Path::new(&task.dest_path).with_extension("");
        let script = format!("$ErrorActionPreference='Stop'; Expand-Archive -LiteralPath {} -DestinationPath {} -Force",
            powershell_quote(&task.dest_path), powershell_quote(&destination.to_string_lossy()));
        let mut command = tokio::process::Command::new("powershell.exe");
        command
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        let result =
            tokio::time::timeout(std::time::Duration::from_secs(120), command.output()).await;
        let error = match result {
            Ok(Ok(output)) if output.status.success() => None,
            Ok(Ok(output)) => Some(format!(
                "Không giải nén được ZIP: {}",
                String::from_utf8_lossy(&output.stderr)
                    .chars()
                    .take(2048)
                    .collect::<String>()
                    .trim()
            )),
            Ok(Err(error)) => Some(format!("Không chạy được Expand-Archive: {error}")),
            Err(_) => Some("Giải nén quá thời gian 120 giây.".into()),
        };
        self.mutate_task(&task.id, true, |task| {
            task.extracted_path = error
                .is_none()
                .then(|| destination.to_string_lossy().into_owned());
            task.extract_error = error;
        });
    }

    fn cleanup_removed_video(&self, id: &str) {
        if let Some(task) = self
            .pending_video_deletes
            .lock()
            .expect("video deletes lock")
            .remove(id)
        {
            cleanup_video_files(&task);
        }
    }

    fn finish_cancelled_in_queue(&self, task_id: &str) {
        self.cleanup_removed_video(task_id);
        self.active_cancels
            .lock()
            .expect("cancels lock")
            .remove(task_id);
        self.mutate_task(task_id, true, |t| {
            t.state = DownloadState::Paused;
            t.speed_bps = 0;
            t.active_connections = 0;
        });
    }

    pub fn pause(&self, id: &str) -> Result<(), ServiceError> {
        if self.get_task(id).is_none() {
            return Err(ServiceError::NotFound(id.to_string()));
        }
        let cancelled = {
            let cancels = self.active_cancels.lock().expect("cancels lock");
            if let Some(token) = cancels.get(id) {
                token.cancel();
                true
            } else {
                false
            }
        };
        if !cancelled {
            self.mutate_task(id, true, |t| {
                if matches!(t.state, DownloadState::Queued) {
                    t.state = DownloadState::Paused;
                }
            });
        }
        Ok(())
    }

    pub fn pause_all(&self) {
        let tokens: Vec<CancellationToken> = self
            .active_cancels
            .lock()
            .expect("cancels lock")
            .values()
            .cloned()
            .collect();
        for t in tokens {
            t.cancel();
        }
    }

    pub async fn resume_all(self: &Arc<Self>) {
        let ids: Vec<String> = self
            .list_tasks()
            .into_iter()
            .filter(|t| {
                matches!(
                    t.state,
                    DownloadState::Paused | DownloadState::Failed { .. }
                ) && t.scheduled_at.is_none()
            })
            .map(|t| t.id)
            .collect();
        for id in ids {
            let _ = self.start_or_resume(&id).await;
        }
    }

    /// Updates a task's URL (and optional headers) after link expiry (`NeedsRefresh`)
    /// while preserving existing `.part` and `.vortex.json`, then resumes seamlessly.
    pub async fn refresh_url(
        self: &Arc<Self>,
        id: &str,
        input: RefreshUrlInput,
    ) -> Result<TaskRecord, ServiceError> {
        let new_url = input.url.trim().to_string();
        if new_url.is_empty() {
            return Err(ServiceError::InvalidInput("New URL cannot be empty".into()));
        }

        // Cancel if somehow still running.
        if let Some(token) = self.active_cancels.lock().expect("cancels lock").get(id) {
            token.cancel();
        }

        let updated = self
            .mutate_task(id, true, |t| {
                t.url = new_url.clone();
                t.final_url = new_url.clone();
                if let Some(meta) = &mut t.source_meta {
                    meta.webpage_url = new_url.clone();
                }
                t.error_message = None;
                if let Some(new_hdrs) = &input.headers {
                    for (k, v) in new_hdrs {
                        t.headers.insert(k.clone(), v.clone());
                    }
                }
                if !matches!(t.state, DownloadState::Completed) {
                    t.state = DownloadState::Paused;
                }
            })
            .ok_or_else(|| ServiceError::NotFound(id.to_string()))?;

        if input.auto_resume && !matches!(updated.state, DownloadState::Completed) {
            // A cancelled process must finish before a replacement can acquire its task token.
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
            while self
                .active_cancels
                .lock()
                .expect("cancels lock")
                .contains_key(id)
            {
                if tokio::time::Instant::now() >= deadline {
                    return Err(ServiceError::InvalidInput(
                        "Tác vụ đang dừng. Hãy bấm Tiếp tục sau vài giây.".into(),
                    ));
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            self.start_or_resume(id).await?;
        }

        Ok(self.get_task(id).unwrap_or(updated))
    }

    pub fn remove_task(&self, id: &str, delete_files: bool) -> Result<(), ServiceError> {
        let running =
            if let Some(token) = self.active_cancels.lock().expect("cancels lock").remove(id) {
                token.cancel();
                true
            } else {
                false
            };
        let removed = self
            .live_tasks
            .write()
            .expect("live_tasks lock")
            .remove(id)
            .ok_or_else(|| ServiceError::NotFound(id.to_string()))?;
        self.store.delete_task(id)?;

        if delete_files && removed.kind == TaskKind::Video {
            // Repeat after process exit so Windows does not leave open .part files behind.
            if running {
                self.pending_video_deletes
                    .lock()
                    .expect("video deletes lock")
                    .insert(id.to_owned(), removed.clone());
            }
            cleanup_video_files(&removed);
        }
        if delete_files {
            let dest = PathBuf::from(&removed.dest_path);
            let _ = std::fs::remove_file(&dest);
            let _ = std::fs::remove_file(vortex_core::storage::part_path(&dest));
            let _ = std::fs::remove_file(vortex_core::storage::checkpoint_path(&dest));
        }

        self.emit_event(ManagerEvent::TaskRemoved { id: id.to_string() });
        Ok(())
    }

    pub fn clear_completed(&self) -> Result<usize, ServiceError> {
        let ids: Vec<String> = self
            .live_tasks
            .read()
            .expect("live_tasks lock")
            .values()
            .filter(|t| matches!(t.state, DownloadState::Completed))
            .map(|t| t.id.clone())
            .collect();
        let count = ids.len();
        for id in ids {
            let _ = self.remove_task(&id, false);
        }
        Ok(count)
    }

    fn mutate_task<F>(&self, id: &str, persist_and_emit: bool, f: F) -> Option<TaskRecord>
    where
        F: FnOnce(&mut TaskRecord),
    {
        let updated = {
            let mut guard = self.live_tasks.write().expect("live_tasks lock");
            let task = guard.get_mut(id)?;
            f(task);
            task.updated_at = Utc::now();
            task.clone()
        };
        if persist_and_emit {
            let _ = self.store.upsert_task(&updated);
            self.emit_event(ManagerEvent::TaskUpdated {
                task: updated.clone(),
            });
        }
        Some(updated)
    }

    fn mutate_task_live<F>(&self, id: &str, f: F) -> Option<TaskRecord>
    where
        F: FnOnce(&mut TaskRecord),
    {
        let updated = {
            let mut guard = self.live_tasks.write().expect("live_tasks lock");
            let task = guard.get_mut(id)?;
            f(task);
            task.updated_at = Utc::now();
            task.clone()
        };
        self.emit_event(ManagerEvent::TaskUpdated {
            task: updated.clone(),
        });
        Some(updated)
    }

    fn build_unique_dest(&self, filename: &str, category: Category) -> PathBuf {
        let settings = self.get_settings();
        let mut base_dir = PathBuf::from(&settings.download_dir);
        if settings.categorize_subfolders {
            base_dir = base_dir.join(category.folder_name());
        }
        let candidate = base_dir.join(filename);
        let ck = vortex_core::storage::checkpoint_path(&candidate);
        if !candidate.exists() && !ck.exists() {
            return candidate;
        }

        let path = Path::new(filename);
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("download");
        let ext = path.extension().and_then(|s| s.to_str());

        for idx in 1..=9999 {
            let alt_name = match ext {
                Some(e) => format!("{stem} ({idx}).{e}"),
                None => format!("{stem} ({idx})"),
            };
            let alt = base_dir.join(alt_name);
            let alt_ck = vortex_core::storage::checkpoint_path(&alt);
            if !alt.exists() && !alt_ck.exists() {
                return alt;
            }
        }
        base_dir.join(format!("{}-{}", uuid::Uuid::new_v4(), filename))
    }
}

fn cleanup_video_files(task: &TaskRecord) {
    let dest = PathBuf::from(&task.dest_path);
    let _ = std::fs::remove_file(&dest);
    let template = task
        .source_meta
        .as_ref()
        .and_then(|m| m.output_template.as_deref())
        .map(PathBuf::from)
        .unwrap_or_else(|| dest.with_extension("%(ext)s"));
    let Some(parent) = template.parent() else {
        return;
    };
    let Some(name) = template.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let prefix = name
        .split(".%(ext)s")
        .next()
        .unwrap_or(name)
        .replace("%%", "%");
    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(suffix) = name.strip_prefix(&format!("{prefix}.")) else {
                continue;
            };
            let intermediate = suffix.starts_with('f')
                && suffix.chars().nth(1).is_some_and(|c| c.is_ascii_digit());
            if intermediate
                || suffix.ends_with(".part")
                || suffix.ends_with(".ytdl")
                || suffix.contains(".part-Frag")
                || ["mp4", "webm", "mkv", "m4a", "mp3", "opus", "ogg", "ts"].contains(&suffix)
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

fn to_header_map(map: &HashMap<String, String>) -> Result<HeaderMap, ServiceError> {
    let mut out = HeaderMap::new();
    for (k, v) in map {
        let name = HeaderName::from_bytes(k.as_bytes())
            .map_err(|e| ServiceError::InvalidInput(format!("invalid header name '{k}': {e}")))?;
        let val = HeaderValue::from_str(v).map_err(|e| {
            ServiceError::InvalidInput(format!("invalid header value for '{k}': {e}"))
        })?;
        out.insert(name, val);
    }
    Ok(out)
}

fn fallback_filename_from_url(raw_url: &str) -> &str {
    let path = raw_url.split(['?', '#']).next().unwrap_or(raw_url);
    path.rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("download.bin")
}

fn sanitize_filename(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "download.bin".to_string()
    } else {
        trimmed.to_string()
    }
}
