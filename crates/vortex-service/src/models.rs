use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use vortex_core::{Category, DownloadState, ProgressSnapshot, ProtocolKind, SegmentSnapshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    #[default]
    Http,
    Video,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoSourceMeta {
    pub title: String,
    pub thumbnail: Option<String>,
    pub duration_secs: Option<f64>,
    pub format_id: String,
    pub webpage_url: String,
    /// Stable template shared by retries, resume and partial-file cleanup.
    #[serde(default)]
    pub output_template: Option<String>,
    #[serde(default)]
    pub subtitles: bool,
    #[serde(default)]
    pub audio_only_mp3: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddVideoDownloadInput {
    pub url: String,
    pub format_id: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default = "default_true")]
    pub auto_start: bool,
    pub source_meta: Option<VideoSourceMeta>,
    pub dest_path: Option<String>,
    #[serde(default)]
    pub verify_sha256: bool,
    #[serde(default)]
    pub expected_sha256: Option<String>,
    #[serde(default)]
    pub subtitles: bool,
    #[serde(default)]
    pub audio_only_mp3: bool,
}

/// Persistent and live view of a managed download task.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecord {
    #[serde(default)]
    pub kind: TaskKind,
    #[serde(default)]
    pub source_meta: Option<VideoSourceMeta>,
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
    #[serde(default)]
    pub expected_sha256: Option<String>,
    pub sha256: Option<String>,
    #[serde(default)]
    pub hash_verified: bool,
    #[serde(default)]
    pub scheduled_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub extracted_path: Option<String>,
    #[serde(default)]
    pub extract_error: Option<String>,
    pub error_message: Option<String>,
    pub segments: Vec<SegmentSnapshot>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PostAction {
    #[default]
    None,
    Shutdown,
    Sleep,
    Hibernate,
}

impl PostAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Shutdown => "shutdown",
            Self::Sleep => "sleep",
            Self::Hibernate => "hibernate",
        }
    }
}

pub fn default_post_action_delay() -> u64 {
    60
}

/// Application settings persisted in SQLite.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    #[serde(default)]
    pub ytdlp_path: String,
    #[serde(default)]
    pub ffmpeg_path: String,
    #[serde(default = "default_video_format")]
    pub video_format: String,
    pub download_dir: String,
    pub default_connections: usize,
    pub max_concurrent_downloads: usize,
    pub global_speed_limit_kbps: u64,
    pub categorize_subfolders: bool,
    pub close_to_tray: bool,
    pub auto_resume_on_startup: bool,
    pub bridge_port: u16,
    #[serde(default)]
    pub post_action: PostAction,
    #[serde(default = "default_post_action_delay")]
    pub post_action_delay_secs: u64,
    #[serde(default)]
    pub clipboard_monitor: bool,
    #[serde(default)]
    pub auto_extract: bool,
    #[serde(default = "default_true")]
    pub notify_on_complete: bool,
    #[serde(default)]
    pub proxy_url: String,
}

pub fn default_video_format() -> String {
    crate::video::BEST_VIDEO_FORMAT.to_owned()
}

impl Default for AppSettings {
    fn default() -> Self {
        let default_dir = dirs::download_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("VortexDL");
        Self {
            ytdlp_path: String::new(),
            ffmpeg_path: String::new(),
            video_format: default_video_format(),
            download_dir: default_dir.to_string_lossy().to_string(),
            default_connections: 8,
            max_concurrent_downloads: 3,
            global_speed_limit_kbps: 0,
            categorize_subfolders: true,
            close_to_tray: true,
            auto_resume_on_startup: false,
            bridge_port: 17171,
            post_action: PostAction::None,
            post_action_delay_secs: default_post_action_delay(),
            clipboard_monitor: false,
            auto_extract: false,
            notify_on_complete: true,
            proxy_url: String::new(),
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
    #[serde(default)]
    pub expected_sha256: Option<String>,
    #[serde(default = "default_true")]
    pub auto_start: bool,
    #[serde(default)]
    pub create_paused: bool,
    #[serde(default)]
    pub scheduled_at: Option<DateTime<Utc>>,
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
    PostActionCountdown {
        action: String,
        seconds_remaining: u64,
    },
    PostActionCancelled {},
    PostActionFinished {
        action: String,
        dry_run: bool,
    },
    SettingsUpdated {
        settings: AppSettings,
    },
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;

    #[test]
    fn old_settings_preserve_user_values_and_fill_video_defaults() {
        let settings: AppSettings = serde_json::from_value(serde_json::json!({
            "download_dir":"D:\\My downloads", "default_connections":12,
            "max_concurrent_downloads":5, "global_speed_limit_kbps":123,
            "categorize_subfolders":false, "close_to_tray":false,
            "auto_resume_on_startup":true, "bridge_port":17171
        }))
        .unwrap();
        assert_eq!(settings.download_dir, "D:\\My downloads");
        assert_eq!(settings.default_connections, 12);
        assert_eq!(settings.global_speed_limit_kbps, 123);
        assert!(!settings.categorize_subfolders);
        assert!(settings.auto_resume_on_startup);
        assert!(settings.ytdlp_path.is_empty());
        assert!(settings.ffmpeg_path.is_empty());
        assert_eq!(settings.video_format, crate::video::BEST_VIDEO_FORMAT);
        let partial: AppSettings = serde_json::from_str(r#"{"download_dir":"custom"}"#).unwrap();
        assert_eq!(partial.download_dir, "custom");
        assert_eq!(partial.max_concurrent_downloads, 3);
        assert_eq!(settings.post_action, PostAction::None);
        assert_eq!(settings.post_action_delay_secs, 60);
        assert!(!settings.clipboard_monitor);
        assert!(!settings.auto_extract);
        assert!(settings.notify_on_complete);
    }

    #[test]
    fn old_task_json_defaults_to_http_without_metadata() {
        let old = serde_json::json!({
            "id":"legacy", "url":"https://example.com/a.zip", "final_url":"https://example.com/a.zip",
            "dest_path":"D:/a.zip", "filename":"a.zip", "category":"archive", "protocol":"http",
            "state":{"state":"paused"}, "total_bytes":100, "downloaded_bytes":42, "speed_bps":0,
            "active_connections":0, "target_connections":8, "resumable":true, "etag":null,
            "last_modified":null, "headers":{}, "mirrors":[], "connections":8, "verify_sha256":false,
            "sha256":null, "error_message":null, "segments":[],
            "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:00:00Z"
        });
        let task: TaskRecord = serde_json::from_value(old).unwrap();
        assert_eq!(task.kind, TaskKind::Http);
        assert!(task.source_meta.is_none());
        assert_eq!(task.downloaded_bytes, 42);
        assert!(task.scheduled_at.is_none());
        assert!(task.expected_sha256.is_none());
        assert!(!task.hash_verified);
        assert!(task.extracted_path.is_none());
        assert!(task.extract_error.is_none());
        let store = crate::db::TaskStore::open_in_memory().unwrap();
        store.upsert_task(&task).unwrap();
        assert_eq!(
            store.get_task("legacy").unwrap().unwrap().downloaded_bytes,
            42
        );
    }
}
