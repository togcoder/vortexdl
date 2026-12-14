use crate::models::AppSettings;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

pub const BEST_VIDEO_FORMAT: &str = "bestvideo*+bestaudio/best";
const YTDLP_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe";
const FFMPEG_URL: &str = "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip";

#[derive(Debug, Error)]
pub enum VideoError {
    #[error("{0}")]
    Message(String),
    #[error("Lỗi đọc/ghi công cụ video: {0}")]
    Io(#[from] std::io::Error),
    #[error("Không tải được công cụ video: {0}")]
    Network(#[from] reqwest::Error),
    #[error("Metadata yt-dlp không hợp lệ: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct VideoTools {
    pub ytdlp: Option<PathBuf>,
    pub ffmpeg: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoToolStatus {
    pub ytdlp_path: Option<String>,
    pub ffmpeg_path: Option<String>,
    pub ready: bool,
}

impl From<VideoTools> for VideoToolStatus {
    fn from(tools: VideoTools) -> Self {
        Self {
            ready: tools.ytdlp.is_some() && tools.ffmpeg.is_some(),
            ytdlp_path: tools.ytdlp.map(|p| p.to_string_lossy().into_owned()),
            ffmpeg_path: tools.ffmpeg.map(|p| p.to_string_lossy().into_owned()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoToolsProgress {
    pub downloaded: u64,
    pub total: u64,
    pub stage: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoInfo {
    pub title: String,
    pub thumbnail: Option<String>,
    pub duration_secs: Option<f64>,
    pub webpage_url: String,
    pub extractor: Option<String>,
    pub formats: Vec<VideoFormat>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoFormat {
    pub format_id: String,
    pub ext: String,
    pub resolution: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub filesize: Option<u64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub format_note: Option<String>,
    pub tbr: Option<f64>,
    pub is_best: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistEntry {
    pub id: String,
    pub title: String,
    pub url: String,
    pub duration_secs: Option<f64>,
    pub thumbnail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistInfo {
    pub title: String,
    pub webpage_url: String,
    pub extractor: Option<String>,
    pub entries: Vec<PlaylistEntry>,
}

#[derive(Debug, Clone, Default)]
pub struct VideoRunOptions<'a> {
    pub proxy_url: Option<&'a str>,
    pub subtitles: bool,
    pub audio_only_mp3: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct VideoProgress {
    pub downloaded: u64,
    pub total: u64,
    pub speed: u64,
}

#[derive(Debug)]
pub enum VideoOutcome {
    Completed {
        final_path: PathBuf,
        total_bytes: u64,
    },
    Paused {
        downloaded: u64,
    },
    Failed {
        message: String,
    },
}

fn executable_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

fn configured_tool(raw: &str, name: &str) -> Option<PathBuf> {
    if raw.trim().is_empty() {
        return None;
    }
    let path = PathBuf::from(raw.trim().trim_matches('"'));
    let path = if path.is_dir() {
        path.join(executable_name(name))
    } else {
        path
    };
    path.is_file().then_some(path)
}

fn on_path(name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Ok(output) = std::process::Command::new("where.exe")
            .arg(name)
            .creation_flags(0x08000000)
            .output()
        {
            if output.status.success() {
                if let Some(path) = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .map(str::trim)
                    .map(PathBuf::from)
                    .find(|p| p.is_file())
                {
                    return Some(path);
                }
            }
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|p| p.join(executable_name(name)))
            .find(|p| p.is_file())
    })
}

/// Explicit setting, application tools directories, then the system PATH.
pub fn resolve_video_tools(settings: &AppSettings, tools_dir: &Path) -> VideoTools {
    let mut directories = vec![tools_dir.to_path_buf()];
    for base in [dirs::data_local_dir(), dirs::data_dir()]
        .into_iter()
        .flatten()
    {
        directories.push(base.join("dev.togcoder.vortexdl").join("tools"));
        directories.push(base.join("VortexDL").join("tools"));
    }
    let resolve = |raw: &str, name: &str| {
        configured_tool(raw, name)
            .or_else(|| {
                directories
                    .iter()
                    .map(|d| d.join(executable_name(name)))
                    .find(|p| p.is_file())
            })
            .or_else(|| on_path(name))
    };
    VideoTools {
        ytdlp: resolve(&settings.ytdlp_path, "yt-dlp"),
        ffmpeg: resolve(&settings.ffmpeg_path, "ffmpeg"),
    }
}

fn tool_command(path: &Path) -> Command {
    let mut command = Command::new(path);
    command.stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    command
}

pub fn validate_pe_header(bytes: &[u8]) -> Result<(), VideoError> {
    if bytes.starts_with(b"MZ") {
        Ok(())
    } else {
        Err(VideoError::Message(
            "File tải về không phải Windows executable hợp lệ (thiếu MZ).".into(),
        ))
    }
}

async fn download_to<F>(url: &str, path: &Path, progress: F) -> Result<(), VideoError>
where
    F: Fn(u64, u64) + Send + Sync,
{
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .build()?;
    let mut response = client.get(url).send().await?.error_for_status()?;
    let total = response.content_length().unwrap_or(0);
    let mut downloaded = 0;
    let mut file = tokio::fs::File::create(path).await?;
    progress(0, total);
    while let Some(chunk) = response.chunk().await? {
        file.write_all(&chunk).await?;
        downloaded += chunk.len() as u64;
        progress(downloaded, total);
    }
    file.flush().await?;
    file.sync_all().await?;
    if downloaded == 0 || (total > 0 && downloaded != total) {
        return Err(VideoError::Message(
            "Công cụ tải về chưa đầy đủ, vui lòng thử lại.".into(),
        ));
    }
    Ok(())
}

pub async fn download_ytdlp<F>(tools_dir: &Path, progress_cb: F) -> Result<PathBuf, VideoError>
where
    F: Fn(u64, u64) + Send + Sync,
{
    tokio::fs::create_dir_all(tools_dir).await?;
    let temp = tools_dir.join(format!("yt-dlp-{}.tmp", uuid::Uuid::new_v4()));
    let destination = tools_dir.join("yt-dlp.exe");
    let result = async {
        download_to(YTDLP_URL, &temp, progress_cb).await?;
        let mut file = tokio::fs::File::open(&temp).await?;
        let mut signature = [0u8; 2];
        file.read_exact(&mut signature).await?;
        validate_pe_header(&signature)?;
        drop(file);
        tokio::fs::rename(&temp, &destination).await?;
        Ok(destination)
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&temp).await;
    }
    result
}

pub async fn ensure_ffmpeg(tools_dir: &Path) -> Result<Option<PathBuf>, VideoError> {
    ensure_ffmpeg_with_progress(tools_dir, |_, _| {}).await
}

pub async fn ensure_ffmpeg_with_progress<F>(
    tools_dir: &Path,
    progress: F,
) -> Result<Option<PathBuf>, VideoError>
where
    F: Fn(u64, u64) + Send + Sync,
{
    let existing = tools_dir.join(executable_name("ffmpeg"));
    if existing.is_file() {
        return Ok(Some(existing));
    }
    if let Some(path) = on_path("ffmpeg") {
        return Ok(Some(path));
    }
    if !cfg!(windows) {
        return Err(VideoError::Message(
            "Cài ffmpeg trên PATH hoặc nhập đường dẫn trong Cài đặt.".into(),
        ));
    }
    tokio::fs::create_dir_all(tools_dir).await?;
    let id = uuid::Uuid::new_v4();
    let archive = tools_dir.join(format!("ffmpeg-{id}.zip"));
    let unpack = tools_dir.join(format!("ffmpeg-{id}"));
    let result = async {
        download_to(FFMPEG_URL, &archive, progress).await?;
        let quote = |p: &Path| p.to_string_lossy().replace('\'', "''");
        let script = format!("$ErrorActionPreference='Stop'; Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force", quote(&archive), quote(&unpack));
        let output = tool_command(Path::new("powershell.exe"))
            .args(["-NoProfile", "-NonInteractive", "-Command", &script]).output().await?;
        if !output.status.success() {
            return Err(VideoError::Message(format!("Không thể giải nén ffmpeg bằng PowerShell Expand-Archive: {}", String::from_utf8_lossy(&output.stderr).trim())));
        }
        let source = find_executable(&unpack, "ffmpeg.exe")?.ok_or_else(||
            VideoError::Message("Gói ffmpeg không chứa ffmpeg.exe. Hãy cài thủ công và nhập đường dẫn trong Cài đặt.".into()))?;
        let destination = tools_dir.join("ffmpeg.exe");
        tokio::fs::copy(source, &destination).await?;
        Ok(Some(destination))
    }.await;
    let _ = tokio::fs::remove_file(archive).await;
    let _ = tokio::fs::remove_dir_all(unpack).await;
    result
}

fn find_executable(root: &Path, name: &str) -> Result<Option<PathBuf>, std::io::Error> {
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            if let Some(path) = find_executable(&entry.path(), name)? {
                return Ok(Some(path));
            }
        } else if entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(name)
        {
            return Ok(Some(entry.path()));
        }
    }
    Ok(None)
}

pub fn validate_video_input(
    url: &str,
    headers: &HashMap<String, String>,
) -> Result<(), VideoError> {
    let parsed = reqwest::Url::parse(url)
        .map_err(|_| VideoError::Message("URL video không hợp lệ.".into()))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(VideoError::Message(
            "URL video phải bắt đầu bằng http:// hoặc https://.".into(),
        ));
    }
    for (name, value) in headers {
        if name.is_empty() || name.contains(['\r', '\n', ':']) || value.contains(['\r', '\n']) {
            return Err(VideoError::Message(
                "HTTP header video không hợp lệ.".into(),
            ));
        }
    }
    Ok(())
}

fn add_headers(command: &mut Command, headers: &HashMap<String, String>) {
    for (name, value) in headers {
        command.arg("--add-header").arg(format!("{name}: {value}"));
    }
}

pub fn parse_video_info(value: &Value, fallback_url: &str) -> Result<VideoInfo, VideoError> {
    let string = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let title = string("title")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| VideoError::Message("yt-dlp không trả về tiêu đề video.".into()))?;
    let mut formats: Vec<VideoFormat> = value
        .get("formats")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|format| {
            let s = |key: &str| format.get(key).and_then(Value::as_str).map(str::to_owned);
            let vcodec = s("vcodec");
            let acodec = s("acodec");
            let playable = |codec: &Option<String>| codec.as_deref().is_some_and(|c| c != "none");
            if !playable(&vcodec) && !playable(&acodec) {
                return None;
            }
            Some(VideoFormat {
                format_id: s("format_id")?,
                ext: s("ext").unwrap_or_default(),
                resolution: s("resolution"),
                width: format
                    .get("width")
                    .and_then(Value::as_u64)
                    .and_then(|n| n.try_into().ok()),
                height: format
                    .get("height")
                    .and_then(Value::as_u64)
                    .and_then(|n| n.try_into().ok()),
                fps: format.get("fps").and_then(Value::as_f64),
                filesize: format
                    .get("filesize")
                    .and_then(Value::as_u64)
                    .or_else(|| format.get("filesize_approx").and_then(Value::as_u64)),
                vcodec,
                acodec,
                format_note: s("format_note"),
                tbr: format.get("tbr").and_then(Value::as_f64),
                is_best: false,
            })
        })
        .collect();
    formats.sort_by(|a, b| {
        b.height
            .unwrap_or(0)
            .cmp(&a.height.unwrap_or(0))
            .then_with(|| b.fps.unwrap_or(0.0).total_cmp(&a.fps.unwrap_or(0.0)))
            .then_with(|| b.tbr.unwrap_or(0.0).total_cmp(&a.tbr.unwrap_or(0.0)))
    });
    formats.insert(
        0,
        VideoFormat {
            format_id: BEST_VIDEO_FORMAT.into(),
            ext: "mp4".into(),
            resolution: None,
            width: None,
            height: None,
            fps: None,
            filesize: None,
            vcodec: None,
            acodec: None,
            format_note: Some("Tốt nhất (ghép audio+video)".into()),
            tbr: None,
            is_best: true,
        },
    );
    Ok(VideoInfo {
        title,
        thumbnail: string("thumbnail"),
        duration_secs: value.get("duration").and_then(Value::as_f64),
        webpage_url: string("webpage_url").unwrap_or_else(|| fallback_url.to_owned()),
        extractor: string("extractor"),
        formats,
    })
}

pub fn is_transient_video_network_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    [
        "getaddrinfo",
        "timed out",
        "connectionreset",
        "connection reset",
        "connectionrefused",
        "connection refused",
        "remotedisconnected",
        "nameresolutionerror",
        "temporary failure in name resolution",
        "network is unreachable",
        "incompleteread",
        "eof occurred in violation of protocol",
        "unable to download webpage",
        "unable to download video data",
        "transport error",
        "broken pipe",
        "ssl: unexpected_eof",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub async fn inspect_video(
    tools: &VideoTools,
    url: &str,
    headers: &HashMap<String, String>,
    proxy_url: Option<&str>,
) -> Result<VideoInfo, VideoError> {
    validate_video_input(url, headers)?;
    let ytdlp = tools.ytdlp.as_ref().ok_or_else(|| {
        VideoError::Message(
            "Chưa có yt-dlp. Bấm ‘Tải công cụ’ trong Cài đặt hoặc cửa sổ Tải video.".into(),
        )
    })?;
    let mut command = tool_command(ytdlp);
    command.args([
        "--ignore-config",
        "--encoding",
        "utf-8",
        "-J",
        "--no-warnings",
        "--no-playlist",
        "--socket-timeout",
        "30",
    ]);
    if let Some(proxy) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        command.arg("--proxy").arg(proxy);
    }
    add_headers(&mut command, headers);
    command.arg("--").arg(url);
    let output = tokio::time::timeout(Duration::from_secs(120), command.output())
        .await
        .map_err(|_| {
            VideoError::Message(
                "Kiểm tra video quá 120 giây. Hãy thử lại hoặc kiểm tra Cookie/quyền truy cập."
                    .into(),
            )
        })??;
    if !output.status.success() {
        return Err(VideoError::Message(tail_text(&output.stderr, 4096)));
    }
    parse_video_info(&serde_json::from_slice(&output.stdout)?, url)
}

pub fn parse_playlist_info(
    value: &Value,
    fallback_url: &str,
    limit: usize,
) -> Result<PlaylistInfo, VideoError> {
    let string = |obj: &Value, key: &str| {
        obj.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let title = string(value, "title").unwrap_or_else(|| "Playlist".to_owned());
    let webpage_url = string(value, "webpage_url").unwrap_or_else(|| fallback_url.to_owned());
    let extractor = string(value, "extractor");
    let raw_entries = value
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            VideoError::Message("Liên kết này không phải danh sách phát (playlist).".into())
        })?;

    let mut entries = Vec::new();
    for (idx, item) in raw_entries.iter().take(limit.clamp(1, 200)).enumerate() {
        let id = string(item, "id").unwrap_or_else(|| format!("{}", idx + 1));
        let item_title = string(item, "title").unwrap_or_else(|| format!("Video #{}", idx + 1));
        let raw_url = string(item, "webpage_url").or_else(|| string(item, "url"));
        let resolved_url = match raw_url {
            Some(u) if u.starts_with("http://") || u.starts_with("https://") => u,
            Some(u) if string(item, "ie_key").as_deref() == Some("Youtube") => {
                format!("https://www.youtube.com/watch?v={u}")
            }
            _ if string(item, "ie_key").as_deref() == Some("Youtube") => {
                format!("https://www.youtube.com/watch?v={id}")
            }
            Some(u) => u,
            None => continue,
        };
        let thumb = string(item, "thumbnail").or_else(|| {
            item.get("thumbnails")
                .and_then(Value::as_array)
                .and_then(|arr| arr.last())
                .and_then(|t| string(t, "url"))
        });
        entries.push(PlaylistEntry {
            id,
            title: item_title,
            url: resolved_url,
            duration_secs: item.get("duration").and_then(Value::as_f64),
            thumbnail: thumb,
        });
    }
    if entries.is_empty() {
        return Err(VideoError::Message(
            "Không tìm thấy video hợp lệ nào trong playlist.".into(),
        ));
    }
    Ok(PlaylistInfo {
        title,
        webpage_url,
        extractor,
        entries,
    })
}

pub async fn inspect_playlist(
    tools: &VideoTools,
    url: &str,
    headers: &HashMap<String, String>,
    proxy_url: Option<&str>,
    limit: usize,
) -> Result<PlaylistInfo, VideoError> {
    validate_video_input(url, headers)?;
    let ytdlp = tools.ytdlp.as_ref().ok_or_else(|| {
        VideoError::Message(
            "Chưa có yt-dlp. Bấm ‘Tải công cụ’ trong Cài đặt hoặc cửa sổ Tải video.".into(),
        )
    })?;
    let mut command = tool_command(ytdlp);
    command.args([
        "--ignore-config",
        "--encoding",
        "utf-8",
        "--flat-playlist",
        "-J",
        "--no-warnings",
        "--socket-timeout",
        "30",
        "--playlist-end",
    ]);
    command.arg(limit.clamp(1, 200).to_string());
    if let Some(proxy) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        command.arg("--proxy").arg(proxy);
    }
    add_headers(&mut command, headers);
    command.arg("--").arg(url);
    let output = tokio::time::timeout(Duration::from_secs(120), command.output())
        .await
        .map_err(|_| VideoError::Message("Quét playlist quá 120 giây.".into()))??;
    if !output.status.success() {
        return Err(VideoError::Message(tail_text(&output.stderr, 4096)));
    }
    parse_playlist_info(&serde_json::from_slice(&output.stdout)?, url, limit)
}

pub fn parse_progress_line(line: &str) -> Option<VideoProgress> {
    let fields: Vec<_> = line.strip_prefix("VORTEX ")?.split_whitespace().collect();
    if fields.len() < 3 {
        return None;
    }
    let number = |raw: &str| {
        raw.parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.0)
            .unwrap_or(0.0) as u64
    };
    Some(VideoProgress {
        downloaded: number(fields[0]),
        total: number(fields[1]),
        speed: number(fields[2]),
    })
}

fn tail_text(bytes: &[u8], max: usize) -> String {
    String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(max)..])
        .trim()
        .to_owned()
}

/// Runs one media item. Killing yt-dlp preserves its .part/.ytdl for --continue.
#[allow(clippy::too_many_arguments)]
pub async fn run_video_download<F>(
    tools: &VideoTools,
    url: &str,
    headers: &HashMap<String, String>,
    format_id: &str,
    dest_template: &Path,
    extra_args: &[String],
    options: &VideoRunOptions<'_>,
    cancel: CancellationToken,
    on_progress: F,
) -> Result<VideoOutcome, VideoError>
where
    F: Fn(VideoProgress) + Send + Sync,
{
    validate_video_input(url, headers)?;
    let ytdlp = tools.ytdlp.as_ref().ok_or_else(|| {
        VideoError::Message("Chưa có yt-dlp. Bấm ‘Tải công cụ’ trong Cài đặt.".into())
    })?;
    if let Some(parent) = dest_template.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let mut command = tool_command(ytdlp);
    command.args([
        "--ignore-config",
        "--encoding",
        "utf-8",
        "--newline",
        "--no-playlist",
        "--continue",
        "--no-simulate",
        "--retries",
        "10",
        "--fragment-retries",
        "10",
        "--retry-sleep",
        "2",
        "--progress",
        "--progress-delta",
        "0.25",
        "--progress-template",
        "download:VORTEX %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.speed)s",
        "-f",
        if options.audio_only_mp3 {
            "bestaudio/best"
        } else {
            format_id
        },
        "-o",
    ]);
    command.arg(dest_template);
    if options.audio_only_mp3 {
        command.args(["-x", "--audio-format", "mp3", "--audio-quality", "0"]);
    } else {
        command.args(["--merge-output-format", "mp4"]);
        if options.subtitles {
            command.args([
                "--write-subs",
                "--write-auto-subs",
                "--sub-langs",
                "vi.*,en.*",
                "--embed-subs",
            ]);
        }
    }
    command.args([
        "--print",
        "after_move:VORTEXFILE %(filepath)s",
        "--no-warnings",
        "--socket-timeout",
        "30",
    ]);
    if let Some(proxy) = options.proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        command.arg("--proxy").arg(proxy);
    }
    if let Some(ffmpeg) = &tools.ffmpeg {
        command.arg("--ffmpeg-location").arg(ffmpeg);
    }
    add_headers(&mut command, headers);
    command
        .args(extra_args)
        .arg("--")
        .arg(url)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| VideoError::Message("Không đọc được stdout yt-dlp.".into()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| VideoError::Message("Không đọc được stderr yt-dlp.".into()))?;
    let stderr_reader = tokio::spawn(async move {
        let mut reader = BufReader::new(stderr);
        let mut tail = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            match reader.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    tail.extend_from_slice(&chunk[..n]);
                    if tail.len() > 4096 {
                        tail.drain(..tail.len() - 4096);
                    }
                }
            }
        }
        tail
    });
    let mut lines = BufReader::new(stdout).lines();
    let mut final_path = None;
    let mut last_progress = VideoProgress::default();
    // Poll process exit and cancellation while continuously draining stdout.
    let status = loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                // ffmpeg may be a child process during muxing. Stop the process tree on Windows.
                #[cfg(windows)]
                if let Some(pid) = child.id() {
                    let _ = tool_command(Path::new("taskkill.exe")).args(["/PID", &pid.to_string(), "/T", "/F"]).output().await;
                }
                let _ = child.kill().await;
                break None;
            }
            line = lines.next_line() => match line {
                Ok(Some(line)) => {
                    if let Some(progress) = parse_progress_line(&line) {
                        last_progress = progress;
                        on_progress(progress);
                    } else if let Some(path) = line.strip_prefix("VORTEXFILE ") {
                        final_path = Some(PathBuf::from(path.trim()));
                    }
                }
                Ok(None) => break Some(child.wait().await?),
                Err(error) => {
                    let _ = child.kill().await;
                    let _ = stderr_reader.await;
                    return Err(error.into());
                }
            },
            result = child.wait() => {
                let status = result?;
                // The process can exit before the buffered final-path line is consumed.
                while let Some(line) = lines.next_line().await? {
                    if let Some(progress) = parse_progress_line(&line) { last_progress = progress; on_progress(progress); }
                    else if let Some(path) = line.strip_prefix("VORTEXFILE ") { final_path = Some(PathBuf::from(path.trim())); }
                }
                break Some(status);
            }
        }
    };
    let stderr = stderr_reader.await.unwrap_or_default();
    let Some(status) = status else {
        return Ok(VideoOutcome::Paused {
            downloaded: last_progress.downloaded,
        });
    };
    if !status.success() {
        let message = tail_text(&stderr, 4096);
        return Ok(VideoOutcome::Failed {
            message: if message.is_empty() {
                format!("yt-dlp kết thúc với {status}")
            } else {
                message
            },
        });
    }
    let final_path = final_path.ok_or_else(|| {
        VideoError::Message("yt-dlp hoàn tất nhưng không trả về đường dẫn file cuối.".into())
    })?;
    let total_bytes = tokio::fs::metadata(&final_path).await?.len();
    if total_bytes == 0 {
        return Err(VideoError::Message("File video tải về rỗng.".into()));
    }
    Ok(VideoOutcome::Completed {
        final_path,
        total_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_metadata_filters_storyboards_and_sorts_quality() {
        let sample = serde_json::json!({"title":"Video thử", "duration":9.5, "webpage_url":"https://example.com/watch/1", "extractor":"test", "formats":[
            {"format_id":"sb0","ext":"mhtml","vcodec":"none","acodec":"none"},
            {"format_id":"18","ext":"mp4","height":360,"width":640,"fps":30,"vcodec":"h264","acodec":"aac","filesize":1234},
            {"format_id":"140","ext":"m4a","vcodec":"none","acodec":"aac","tbr":128},
            {"format_id":"137","ext":"mp4","height":1080,"width":1920,"vcodec":"h264","acodec":"none","tbr":2000,"filesize":null,"filesize_approx":5678}
        ]});
        let info = parse_video_info(&sample, "https://example.com").unwrap();
        assert_eq!(info.title, "Video thử");
        assert_eq!(info.duration_secs, Some(9.5));
        assert_eq!(info.formats.len(), 4);
        assert!(info.formats[0].is_best);
        assert_eq!(info.formats[1].format_id, "137");
        assert_eq!(info.formats[1].filesize, Some(5678));
        assert_eq!(info.formats[2].filesize, Some(1234));
        assert_eq!(info.formats[3].format_id, "140");
    }

    #[test]
    fn parses_progress_numbers_and_unknowns() {
        let p = parse_progress_line("VORTEX 1234 5678 99.75").unwrap();
        assert_eq!((p.downloaded, p.total, p.speed), (1234, 5678, 99));
        let p = parse_progress_line("VORTEX 1024 NA None").unwrap();
        assert_eq!((p.downloaded, p.total, p.speed), (1024, 0, 0));
        assert_eq!(
            parse_progress_line("VORTEX None None NA")
                .unwrap()
                .downloaded,
            0
        );
        assert!(parse_progress_line("[download] hello").is_none());
        assert!(parse_progress_line("VORTEX 1").is_none());
    }

    #[test]
    fn rejects_non_windows_executable_downloads() {
        assert!(validate_pe_header(b"MZ\x90\x00").is_ok());
        assert!(validate_pe_header(b"<html>error</html>").is_err());
        assert!(validate_pe_header(b"").is_err());
    }

    #[test]
    fn detects_transient_ytdlp_network_errors() {
        assert!(is_transient_video_network_error(
            "ERROR: [youtube] xyz: Unable to download webpage: <urlopen error [Errno 11001] getaddrinfo failed>"
        ));
        assert!(is_transient_video_network_error(
            "ERROR: ConnectionResetError: [WinError 10054] An existing connection was forcibly closed"
        ));
        assert!(!is_transient_video_network_error(
            "ERROR: [youtube] xyz: Video unavailable. This video is private."
        ));
    }

    #[test]
    fn parses_flat_playlist_entries_and_resolves_youtube_ids() {
        let sample = serde_json::json!({
            "title": "Khoa hoc Rust",
            "webpage_url": "https://www.youtube.com/playlist?list=PL123",
            "extractor": "youtube:tab",
            "entries": [
                {"id": "abc111", "title": "Bai 1", "url": "abc111", "ie_key": "Youtube", "duration": 120.0},
                {"id": "def222", "title": "Bai 2", "webpage_url": "https://www.youtube.com/watch?v=def222", "duration": 240.0}
            ]
        });
        let pl = parse_playlist_info(&sample, "https://www.youtube.com/playlist?list=PL123", 50).unwrap();
        assert_eq!(pl.title, "Khoa hoc Rust");
        assert_eq!(pl.entries.len(), 2);
        assert_eq!(pl.entries[0].url, "https://www.youtube.com/watch?v=abc111");
        assert_eq!(pl.entries[1].url, "https://www.youtube.com/watch?v=def222");
    }
}
