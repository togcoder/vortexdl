use serde::{Deserialize, Serialize};
use std::path::Path;

/// Logical download categories for automatic folder sorting (IDM-style).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Video,
    Audio,
    Archive,
    Document,
    Program,
    Image,
    Torrent,
    Other,
}

impl Category {
    pub fn folder_name(self) -> &'static str {
        match self {
            Category::Video => "Videos",
            Category::Audio => "Music",
            Category::Archive => "Compressed",
            Category::Document => "Documents",
            Category::Program => "Programs",
            Category::Image => "Images",
            Category::Torrent => "Torrents",
            Category::Other => "Other",
        }
    }
}

/// MIME-first file classifier fixing SwiftDL issue #36 where extensionless media links
/// (e.g. `/download?id=123` serving `video/mp4`) were misclassified as `Other`.
pub struct CategoryRules;

impl CategoryRules {
    pub fn classify(filename: Option<&str>, url: &str, content_type: Option<&str>) -> Category {
        // 1. Prioritize authoritative MIME type from HTTP response headers.
        if let Some(ct) = content_type {
            let mime = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
            if mime.starts_with("video/")
                || mime == "application/vnd.apple.mpegurl"
                || mime == "application/x-mpegurl"
                || mime == "application/dash+xml"
            {
                return Category::Video;
            }
            if mime.starts_with("audio/") {
                return Category::Audio;
            }
            if mime.starts_with("image/") {
                return Category::Image;
            }
            if mime == "application/x-bittorrent" {
                return Category::Torrent;
            }
            if matches!(
                mime.as_str(),
                "application/zip"
                    | "application/x-zip-compressed"
                    | "application/x-rar-compressed"
                    | "application/vnd.rar"
                    | "application/x-7z-compressed"
                    | "application/x-tar"
                    | "application/gzip"
                    | "application/x-bzip2"
                    | "application/x-xz"
            ) {
                return Category::Archive;
            }
            if matches!(
                mime.as_str(),
                "application/pdf"
                    | "application/msword"
                    | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                    | "application/vnd.ms-excel"
                    | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                    | "application/vnd.ms-powerpoint"
                    | "application/vnd.openxmlformats-officedocument.presentationml.presentation"
                    | "application/epub+zip"
            ) {
                return Category::Document;
            }
            if matches!(
                mime.as_str(),
                "application/x-msdownload"
                    | "application/x-msi"
                    | "application/vnd.microsoft.portable-executable"
                    | "application/x-apple-diskimage"
                    | "application/vnd.android.package-archive"
                    | "application/x-iso9660-image"
            ) {
                return Category::Program;
            }
        }

        if url.trim_start().to_ascii_lowercase().starts_with("magnet:?") {
            return Category::Torrent;
        }

        // 2. Fallback to filename extension (Content-Disposition or URL path).
        let ext = filename
            .and_then(|f| Path::new(f).extension().and_then(|e| e.to_str()))
            .or_else(|| {
                let path = url.split(['?', '#']).next().unwrap_or(url);
                Path::new(path).extension().and_then(|e| e.to_str())
            })
            .map(|e| e.to_ascii_lowercase());

        match ext.as_deref() {
            Some("mp4" | "mkv" | "webm" | "avi" | "mov" | "flv" | "m4v" | "ts" | "m3u8" | "mpd") => {
                Category::Video
            }
            Some("mp3" | "flac" | "wav" | "aac" | "ogg" | "m4a" | "opus" | "wma") => {
                Category::Audio
            }
            Some("zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "zst") => Category::Archive,
            Some("pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "epub" | "txt" | "md") => {
                Category::Document
            }
            Some("exe" | "msi" | "msix" | "dmg" | "pkg" | "deb" | "rpm" | "appimage" | "apk" | "iso") => {
                Category::Program
            }
            Some("jpg" | "jpeg" | "png" | "webp" | "gif" | "svg" | "avif" | "bmp") => {
                Category::Image
            }
            Some("torrent") => Category::Torrent,
            _ => Category::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_extensionless_media_url_by_mime() {
        let cat = CategoryRules::classify(
            None,
            "https://cdn.example.com/stream?id=99421",
            Some("video/mp4; codecs=\"avc1\""),
        );
        assert_eq!(cat, Category::Video);
    }

    #[test]
    fn classifies_by_extension_when_mime_is_generic() {
        let cat = CategoryRules::classify(
            Some("installer.exe"),
            "https://example.com/dl",
            Some("application/octet-stream"),
        );
        assert_eq!(cat, Category::Program);
    }
}
