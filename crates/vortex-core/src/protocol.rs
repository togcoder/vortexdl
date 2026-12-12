use serde::{Deserialize, Serialize};

/// Supported download protocols in VortexDL's modular handler architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolKind {
    /// Standard HTTP/HTTPS segmented file transfer (Phase 1 - Active).
    Http,
    /// HTTP Live Streaming `.m3u8` (Phase 4).
    Hls,
    /// MPEG-DASH `.mpd` (Phase 4).
    Dash,
    /// Video webpage requiring extractor such as `yt-dlp` (Phase 4).
    MediaPage,
    /// Magnet / `.torrent` handled via `librqbit` (Phase 5).
    BitTorrent,
    /// FTP / FTPS / SFTP (Phase 5).
    Ftp,
}

/// Detects the most likely protocol from URL scheme, path, and optional MIME type.
pub fn detect_protocol(raw_url: &str, content_type: Option<&str>) -> ProtocolKind {
    let lower = raw_url.trim().to_ascii_lowercase();
    if lower.starts_with("magnet:?") || lower.ends_with(".torrent") {
        return ProtocolKind::BitTorrent;
    }
    if lower.starts_with("ftp://") || lower.starts_with("ftps://") || lower.starts_with("sftp://") {
        return ProtocolKind::Ftp;
    }
    if let Some(ct) = content_type.map(|s| s.to_ascii_lowercase()) {
        if ct.contains("application/vnd.apple.mpegurl") || ct.contains("application/x-mpegurl") {
            return ProtocolKind::Hls;
        }
        if ct.contains("application/dash+xml") {
            return ProtocolKind::Dash;
        }
        if ct.contains("application/x-bittorrent") {
            return ProtocolKind::BitTorrent;
        }
    }
    let path_only = lower.split(['?', '#']).next().unwrap_or(&lower);
    if path_only.ends_with(".m3u8") {
        return ProtocolKind::Hls;
    }
    if path_only.ends_with(".mpd") {
        return ProtocolKind::Dash;
    }
    ProtocolKind::Http
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_protocols_from_url_and_mime() {
        assert_eq!(
            detect_protocol("magnet:?xt=urn:btih:123456", None),
            ProtocolKind::BitTorrent
        );
        assert_eq!(
            detect_protocol("https://cdn.example.com/stream?id=9", Some("application/vnd.apple.mpegurl")),
            ProtocolKind::Hls
        );
        assert_eq!(
            detect_protocol("https://cdn.example.com/manifest.mpd?token=1", None),
            ProtocolKind::Dash
        );
        assert_eq!(
            detect_protocol("https://cdn.example.com/archive.zip", Some("application/zip")),
            ProtocolKind::Http
        );
    }
}
