use crate::batch::expand_batch_urls;
use crate::db::{DbError, TaskStore};
use crate::models::{
    AddDownloadInput, AppSettings, BridgeStatus, CapturedMediaBatch, CapturedMediaItem,
    InspectResult, ManagerEvent, RefreshUrlInput, TaskRecord,
};
use chrono::Utc;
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
}

impl DownloadManager {
    pub fn open(
        db_path: &Path,
        engine_cfg: HttpClientConfig,
        policy: ResiliencePolicy,
    ) -> Result<Arc<Self>, ServiceError> {
        let store = Arc::new(TaskStore::open(db_path)?);
        Self::from_store(store, engine_cfg, policy)
    }

    pub fn open_in_memory(
        engine_cfg: HttpClientConfig,
        policy: ResiliencePolicy,
    ) -> Result<Arc<Self>, ServiceError> {
        let store = Arc::new(TaskStore::open_in_memory()?);
        Self::from_store(store, engine_cfg, policy)
    }

    fn from_store(
        store: Arc<TaskStore>,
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
        let auto = self.settings.read().expect("settings lock").auto_resume_on_startup;
        if !auto {
            return;
        }
        let ids: Vec<String> = {
            let mut guard = self.interrupted_ids.lock().expect("interrupted lock");
            std::mem::take(&mut *guard)
        };
        for id in ids {
            let _ = self.start_or_resume(&id).await;
        }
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

    /// Probes a URL and returns metadata plus a collision-free suggested destination path.
    pub async fn inspect_url(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
    ) -> Result<InspectResult, ServiceError> {
        let engine = HttpEngine::new(self.engine_cfg.clone(), self.policy.clone())?;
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
            verify_sha256: input.verify_sha256,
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

        if input.auto_start && !input.create_paused {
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

        let Some(task) = self.get_task(&task_id) else {
            self.active_cancels.lock().expect("cancels lock").remove(&task_id);
            return;
        };

        let Ok(engine) = HttpEngine::new(self.engine_cfg.clone(), self.policy.clone()) else {
            self.active_cancels.lock().expect("cancels lock").remove(&task_id);
            self.mutate_task(&task_id, true, |t| {
                t.state = DownloadState::Failed {
                    reason: "Failed to construct HTTP engine".into(),
                };
                t.error_message = Some("Failed to construct HTTP engine".into());
            });
            return;
        };

        let hdrs = to_header_map(&task.headers).unwrap_or_default();
        // Best-effort quick metadata enrichment before starting download if size unknown.
        if task.total_bytes == 0 {
            if let Ok(remote) = engine.probe(&task.url, &hdrs, &cancel, None).await {
                let detected_cat = CategoryRules::classify(
                    remote.filename.as_deref().or(Some(&task.filename)),
                    &remote.final_url,
                    remote.content_type.as_deref(),
                );
                let detected_proto =
                    detect_protocol(&remote.final_url, remote.content_type.as_deref());
                self.mutate_task(&task_id, true, |t| {
                    t.final_url = remote.final_url;
                    t.total_bytes = remote.identity.size;
                    t.resumable = remote.resumable;
                    t.etag = remote.identity.etag;
                    t.last_modified = remote.identity.last_modified;
                    t.category = detected_cat;
                    t.protocol = detected_proto;
                });
            }
        }

        let mut req = DownloadRequest::new(&task.url, PathBuf::from(&task.dest_path));
        req.connections = task.connections;
        req.headers = hdrs;
        req.mirrors = task.mirrors.clone();
        req.verify_sha256 = task.verify_sha256;
        req.network_wakeup = Some(self.network_wakeup.clone());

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

        let result = engine
            .download(&req, self.global_limiter.clone(), cancel, Some(tx))
            .await;

        let _ = obs_handle.await;
        self.active_cancels.lock().expect("cancels lock").remove(&task_id);

        match result {
            Ok(DownloadOutcome::Completed {
                total_bytes,
                sha256,
                ..
            }) => {
                self.mutate_task(&task_id, true, |t| {
                    t.state = DownloadState::Completed;
                    t.total_bytes = total_bytes;
                    t.downloaded_bytes = total_bytes;
                    t.speed_bps = 0;
                    t.active_connections = 0;
                    t.sha256 = sha256;
                    t.error_message = None;
                });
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

    fn finish_cancelled_in_queue(&self, task_id: &str) {
        self.active_cancels.lock().expect("cancels lock").remove(task_id);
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
        if let Some(token) = self.active_cancels.lock().expect("cancels lock").get(id) {
            token.cancel();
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
            .filter(|t| matches!(t.state, DownloadState::Paused | DownloadState::Failed { .. }))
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
            self.start_or_resume(id).await?;
        }

        Ok(self.get_task(id).unwrap_or(updated))
    }

    pub fn remove_task(&self, id: &str, delete_files: bool) -> Result<(), ServiceError> {
        if let Some(token) = self.active_cancels.lock().expect("cancels lock").remove(id) {
            token.cancel();
        }
        let removed = self
            .live_tasks
            .write()
            .expect("live_tasks lock")
            .remove(id)
            .ok_or_else(|| ServiceError::NotFound(id.to_string()))?;
        self.store.delete_task(id)?;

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

fn to_header_map(map: &HashMap<String, String>) -> Result<HeaderMap, ServiceError> {
    let mut out = HeaderMap::new();
    for (k, v) in map {
        let name = HeaderName::from_bytes(k.as_bytes())
            .map_err(|e| ServiceError::InvalidInput(format!("invalid header name '{k}': {e}")))?;
        let val = HeaderValue::from_str(v)
            .map_err(|e| ServiceError::InvalidInput(format!("invalid header value for '{k}': {e}")))?;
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
