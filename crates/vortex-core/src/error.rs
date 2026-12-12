use reqwest::StatusCode;
use std::io;
use std::time::{Duration, SystemTime};
use thiserror::Error;

/// Top-level errors returned by `vortex-core`.
#[derive(Debug, Error)]
pub enum VortexError {
    #[error("network unavailable or timed out: {0}")]
    Network(String),

    #[error("server returned temporary error HTTP {status}: {message}")]
    ServerTemporary { status: u16, message: String },

    #[error("server returned fatal HTTP {status}: {message}")]
    FatalHttp { status: u16, message: String },

    #[error("server no longer supports byte ranges for resume")]
    RangeNotSupported,

    #[error("remote file changed since checkpoint (size or ETag mismatch)")]
    RemoteFileChanged,

    #[error("server returned unexpected Content-Range header: {0}")]
    InvalidContentRange(String),

    #[error("disk full or storage unavailable: {0}")]
    DiskFull(String),

    #[error("checkpoint error: {0}")]
    Checkpoint(String),

    #[error("invalid URL or request configuration: {0}")]
    InvalidInput(String),

    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

/// Fine-grained classification used by the Tier-0 resilience state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorClass {
    /// DNS failure, TCP reset, timeout, unexpected EOF, or low-speed stall.
    TransientNetwork,
    /// Bytes arrived but the response body could not be decoded (Content-Length mismatch,
    /// broken/unsupported content-encoding, corrupt framing). Retried with a bounded budget:
    /// an unbounded "waiting for network" loop here would hide a permanently broken server.
    TransientBody,
    /// HTTP 429 rate limiting, optionally carrying server `Retry-After`.
    RateLimited(Option<Duration>),
    /// HTTP 408/500/502/503/504 temporary server fault.
    ServerTemporary(Option<Duration>),
    /// HTTP 401/403/410 indicating signed URL or session cookie expired.
    AuthOrLinkExpired(u16),
    /// Server failed to return 206 Partial Content or valid Content-Range.
    RangeNotSupported,
    /// Remote file size or validator changed.
    RemoteFileChanged,
    /// Storage out of space.
    DiskFull,
    /// Non-recoverable HTTP error such as 400, 404, 414, 451.
    FatalHttp(u16),
}

/// Classifies an HTTP status code and optional `Retry-After` header value.
pub fn classify_http_status(status: StatusCode, retry_after_raw: Option<&str>) -> ErrorClass {
    let retry_after = retry_after_raw.and_then(parse_retry_after);
    match status.as_u16() {
        401 | 403 | 410 => ErrorClass::AuthOrLinkExpired(status.as_u16()),
        429 => ErrorClass::RateLimited(retry_after),
        408 | 500 | 502 | 503 | 504 | 520..=524 => ErrorClass::ServerTemporary(retry_after),
        code => ErrorClass::FatalHttp(code),
    }
}

/// Classifies a `reqwest::Error` into transient network vs invalid request.
pub fn classify_reqwest_error(err: &reqwest::Error) -> ErrorClass {
    if err.is_builder() {
        return ErrorClass::FatalHttp(0);
    }
    // NOTE: `is_decode()` must stay in the patient `TransientNetwork` bucket. A dropped TCP
    // connection mid-body and a broken content-encoding both surface as reqwest decode errors,
    // and a real network outage must never consume the bounded retry budget — otherwise an
    // overnight Wi-Fi drop turns into a hard failure. Genuinely non-negotiable encoding
    // problems are detected explicitly from the response headers (see `foreign_content_encoding`
    // in engine.rs) and classified as `TransientBody` there.
    if err.is_timeout() || err.is_connect() || err.is_request() || err.is_body() || err.is_decode() {
        return ErrorClass::TransientNetwork;
    }
    if let Some(status) = err.status() {
        return classify_http_status(status, None);
    }
    ErrorClass::TransientNetwork
}

/// Classifies an `io::Error`, detecting disk-full conditions on Windows and Unix.
pub fn classify_io_error(err: &io::Error) -> ErrorClass {
    if err.kind() == io::ErrorKind::StorageFull {
        return ErrorClass::DiskFull;
    }
    // Windows ERROR_DISK_FULL (112) and ERROR_HANDLE_DISK_FULL (39), Unix ENOSPC (28).
    if matches!(err.raw_os_error(), Some(28) | Some(39) | Some(112)) {
        return ErrorClass::DiskFull;
    }
    ErrorClass::TransientNetwork
}

/// Parses an HTTP `Retry-After` header (integer seconds or HTTP-date).
pub fn parse_retry_after(value: &str) -> Option<Duration> {
    let trimmed = value.trim();
    if let Ok(secs) = trimmed.parse::<u64>() {
        return Some(Duration::from_secs(secs.min(3600)));
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(trimmed) {
        let target: SystemTime = dt.into();
        if let Ok(delta) = target.duration_since(SystemTime::now()) {
            return Some(delta.min(Duration::from_secs(3600)));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_http_statuses_accurately() {
        assert_eq!(
            classify_http_status(StatusCode::FORBIDDEN, None),
            ErrorClass::AuthOrLinkExpired(403)
        );
        assert_eq!(
            classify_http_status(StatusCode::UNAUTHORIZED, None),
            ErrorClass::AuthOrLinkExpired(401)
        );
        assert_eq!(
            classify_http_status(StatusCode::GONE, None),
            ErrorClass::AuthOrLinkExpired(410)
        );
        assert_eq!(
            classify_http_status(StatusCode::TOO_MANY_REQUESTS, Some("5")),
            ErrorClass::RateLimited(Some(Duration::from_secs(5)))
        );
        assert_eq!(
            classify_http_status(StatusCode::SERVICE_UNAVAILABLE, Some("2")),
            ErrorClass::ServerTemporary(Some(Duration::from_secs(2)))
        );
        assert_eq!(
            classify_http_status(StatusCode::NOT_FOUND, None),
            ErrorClass::FatalHttp(404)
        );
    }
}
