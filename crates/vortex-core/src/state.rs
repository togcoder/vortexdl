use serde::{Deserialize, Serialize};
use std::time::Duration;

/// High-level lifecycle state of a download task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DownloadState {
    Queued,
    Probing,
    Downloading,
    /// Network dropped or stalled; partial file & checkpoint are preserved while waiting to reconnect.
    WaitingForNetwork {
        reason: String,
        retry_in_ms: u64,
        attempt: u32,
    },
    /// Signed URL or session expired (401/403/410); partial file preserved until user refreshes URL.
    NeedsRefresh {
        status: u16,
        reason: String,
    },
    Paused,
    Verifying,
    Completed,
    Failed {
        reason: String,
    },
}

/// Snapshot of a single byte segment `[start, pos, end)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentSnapshot {
    pub start: u64,
    pub pos: u64,
    pub end: u64,
}

/// Real-time progress snapshot safe for UI polling or event broadcasting.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressSnapshot {
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub speed_bps: u64,
    pub active_connections: usize,
    pub target_connections: usize,
    pub resumable: bool,
    pub segments: Vec<SegmentSnapshot>,
}

/// Asynchronous events emitted by the engine for UI, CLI, and WebSocket bridge.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DownloadEvent {
    StateChanged(DownloadState),
    Progress(ProgressSnapshot),
    RateLimitScaledDown {
        new_connections: usize,
        retry_after_ms: u64,
    },
    ResumedFromCheckpoint {
        already_downloaded: u64,
        total_bytes: u64,
        url_changed: bool,
    },
}

/// Final outcome returned by `HttpEngine::download`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadOutcome {
    Completed {
        total_bytes: u64,
        sha256: Option<String>,
        elapsed: Duration,
    },
    Paused {
        downloaded_bytes: u64,
        total_bytes: u64,
    },
    /// Download stopped cleanly because the remote link expired (401/403/410).
    /// Existing `.part` and `.vortex.json` are intact so providing a fresh URL resumes seamlessly.
    NeedsRefresh {
        status: u16,
        downloaded_bytes: u64,
        total_bytes: u64,
        reason: String,
    },
}
