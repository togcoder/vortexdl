use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use vortex_core::{Category, DownloadState, ProgressSnapshot, ProtocolKind, SegmentSnapshot};

/// Persistent and live view of a managed download task.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: String,
    pub url: String,
    pub final_url: String,
    pub dest_path: String,
    pub filename: String,
    pub category: Category,
    pub protocol: ProtocolKind,
    pub state: DownloadState,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub speed_bps: u64,
    pub active_connections: usize,
    pub target_connections: usize,
    pub resumable: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub headers: HashMap<String, String>,
    pub mirrors: Vec<String>,
    pub connections: usize,
    pub verify_sha256: bool,
    pub sha256: Option<String>,
    pub error_message: Option<String>,
    pub segments: Vec<SegmentSnapshot>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Application settings persisted in SQLite.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub download_dir: String,
    pub default_connections: usize,
    pub max_concurrent_downloads: usize,
    pub global_speed_limit_kbps: u64,
    pub categorize_subfolders: bool,
    pub close_to_tray: bool,
    pub auto_resume_on_startup: bool,
    pub bridge_port: u16,
}

impl Default for AppSettings {
    fn default() -> Self {
        let default_dir = dirs::download_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("VortexDL");
        Self {
            download_dir: default_dir.to_string_lossy().to_string(),
            default_connections: 8,
            max_concurrent_downloads: 3,
            global_speed_limit_kbps: 0,
            categorize_subfolders: true,
            close_to_tray: true,
            auto_resume_on_startup: false,
            bridge_port: 17171,
        }
    }
}

/// Input payload to enqueue or prompt a new download.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddDownloadInput {
    pub url: String,
    pub filename: Option<String>,
    pub dest_path: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub mirrors: Vec<String>,
    pub connections: Option<usize>,
    #[serde(default)]
    pub verify_sha256: bool,
    #[serde(default = "default_true")]
    pub auto_start: bool,
    #[serde(default)]
    pub create_paused: bool,
}

fn default_true() -> bool {
    true
}

/// Payload for updating an expired signed URL (`NeedsRefresh`) while keeping `.part` intact.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefreshUrlInput {
    pub url: String,
    #[serde(default)]
    pub headers: Option<HashMap<String, String>>,
    #[serde(default = "default_true")]
    pub auto_resume: bool,
}

/// Metadata returned when probing a URL before adding it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectResult {
    pub final_url: String,
    pub filename: String,
    pub size_bytes: u64,
    pub size_known: bool,
    pub resumable: bool,
    pub content_type: Option<String>,
    pub category: Category,
    pub protocol: ProtocolKind,
    pub etag: Option<String>,
    pub suggested_dest: String,
}

/// Media stream detected by the MV3 browser extension.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturedMediaItem {
    #[serde(default = "new_id")]
    pub id: String,
    pub tab_id: Option<i64>,
    pub page_url: Option<String>,
    pub page_title: Option<String>,
    pub url: String,
    pub mime: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    pub detected_at: Option<u64>,
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturedMediaBatch {
    pub tab_id: Option<i64>,
    pub page_url: Option<String>,
    pub page_title: Option<String>,
    pub streams: Vec<CapturedMediaItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeStatus {
    pub version: String,
    pub status: String,
    pub port: u16,
    pub active_tasks: usize,
    pub needs_refresh_count: usize,
}

/// Real-time events pushed to Tauri UI and WebSocket bridge clients.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ManagerEvent {
    TaskAdded {
        task: TaskRecord,
    },
    TaskUpdated {
        task: TaskRecord,
    },
    TaskProgress {
        id: String,
        snapshot: ProgressSnapshot,
    },
    TaskRemoved {
        id: String,
    },
    IncomingBridgePrompt {
        input: AddDownloadInput,
    },
    MediaCaptured {
        item: CapturedMediaItem,
    },
    NetworkStatusChanged {
        online: bool,
    },
    SettingsUpdated {
        settings: AppSettings,
    },
}
