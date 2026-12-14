//! Manual real-network verification; never executed by cargo test.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use vortex_core::{DownloadState, HttpClientConfig, ResiliencePolicy};
use vortex_service::{AddVideoDownloadInput, DownloadManager, ManagerEvent, VideoSourceMeta};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let url = args
        .next()
        .unwrap_or_else(|| "https://www.w3schools.com/html/mov_bbb.mp4".into());
    let format = args.next().unwrap_or_else(|| "best".into());
    let directory = PathBuf::from("target")
        .join("video-smoke")
        .join(uuid::Uuid::new_v4().to_string());
    let manager = DownloadManager::open(
        &directory.join("smoke.db"),
        HttpClientConfig::default(),
        ResiliencePolicy::default(),
    )?;
    let mut settings = manager.get_settings();
    settings.download_dir = directory.join("downloads").to_string_lossy().into_owned();
    settings.categorize_subfolders = false;
    settings.global_speed_limit_kbps = 128;
    manager.update_settings(settings)?;
    let logged = AtomicU64::new(0);
    let status = manager
        .download_video_tools(|p| {
            let previous = logged.load(Ordering::Relaxed);
            if p.downloaded.saturating_sub(previous) >= 5 * 1024 * 1024
                || (p.total > 0 && p.downloaded == p.total)
                || p.stage == "completed"
            {
                println!("TOOLS {} {}/{}", p.stage, p.downloaded, p.total);
                logged.store(p.downloaded, Ordering::Relaxed);
            }
        })
        .await?;
    println!("TOOLS_STATUS {}", serde_json::to_string(&status)?);
    let info = manager.inspect_video_url(&url, &HashMap::new()).await?;
    println!(
        "INSPECT title={:?}, formats={}, duration={:?}",
        info.title,
        info.formats.len(),
        info.duration_secs
    );
    let mut events = manager.subscribe();
    let task = manager
        .add_video_download(AddVideoDownloadInput {
            url,
            format_id: Some(format.clone()),
            headers: HashMap::new(),
            auto_start: true,
            source_meta: Some(VideoSourceMeta {
                title: info.title,
                thumbnail: info.thumbnail,
                duration_secs: info.duration_secs,
                format_id: format,
                webpage_url: info.webpage_url,
                output_template: None,
                subtitles: false,
                audio_only_mp3: false,
            }),
            dest_path: None,
            verify_sha256: true,
            expected_sha256: None,
            subtitles: false,
            audio_only_mp3: false,
        })
        .await?;
    println!("ADDED id={} kind={:?}", task.id, task.kind);
    let mut paused_once = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(300);
    loop {
        let event = tokio::time::timeout_at(deadline, events.recv()).await??;
        match event {
            ManagerEvent::TaskProgress { id, snapshot } if id == task.id => {
                println!(
                    "PROGRESS {}/{} speed={}",
                    snapshot.downloaded_bytes, snapshot.total_bytes, snapshot.speed_bps
                );
                if !paused_once
                    && snapshot.downloaded_bytes >= 65536
                    && snapshot.downloaded_bytes < snapshot.total_bytes
                {
                    manager.pause(&task.id)?;
                    paused_once = true;
                    println!("PAUSE requested");
                }
            }
            ManagerEvent::TaskUpdated { task: current } if current.id == task.id => {
                println!("STATE {:?}", current.state);
                match current.state {
                    DownloadState::Paused if paused_once => {
                        let path = PathBuf::from(&current.dest_path);
                        let partials: Vec<_> = std::fs::read_dir(path.parent().unwrap())?
                            .flatten()
                            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".part"))
                            .map(|entry| {
                                (entry.path(), entry.metadata().map(|m| m.len()).unwrap_or(0))
                            })
                            .collect();
                        println!("PAUSED_PART_FILES {:?}", partials);
                        assert!(!partials.is_empty(), "pause must preserve a .part file");
                        manager.start_or_resume(&task.id).await?;
                        println!("RESUME requested");
                    }
                    DownloadState::Completed => {
                        let path = PathBuf::from(&current.dest_path);
                        let bytes = std::fs::metadata(&path)?.len();
                        assert!(bytes > 0);
                        assert_eq!(bytes, current.total_bytes);
                        assert!(current.sha256.is_some());
                        println!(
                            "COMPLETE path={} bytes={} sha256={} pause_resume={}",
                            path.display(),
                            bytes,
                            current.sha256.unwrap(),
                            paused_once
                        );
                        println!("YTDLP_PATH={}", status.ytdlp_path.unwrap_or_default());
                        break;
                    }
                    DownloadState::Failed { reason }
                    | DownloadState::NeedsRefresh { reason, .. } => return Err(reason.into()),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(())
}
