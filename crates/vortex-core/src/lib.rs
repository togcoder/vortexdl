pub mod category;
pub mod engine;
pub mod error;
pub mod limiter;
pub mod protocol;
pub mod resilience;
pub mod segment;
pub mod state;
pub mod storage;

pub use category::{Category, CategoryRules};
pub use engine::{DownloadRequest, HttpClientConfig, HttpEngine, RemoteFile};
pub use error::{ErrorClass, VortexError};
pub use limiter::SpeedLimiter;
pub use protocol::{detect_protocol, ProtocolKind};
pub use resilience::{AdaptiveConcurrency, ResiliencePolicy};
pub use state::{DownloadEvent, DownloadOutcome, DownloadState, ProgressSnapshot, SegmentSnapshot};
pub use storage::{compute_sha256, Checkpoint, FileIdentity};
