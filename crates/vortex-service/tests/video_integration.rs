use std::collections::HashMap;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use vortex_core::{DownloadState, HttpClientConfig, ResiliencePolicy};
use vortex_service::{start_bridge, DownloadManager, TaskKind, TaskRecord};

/// Network-free API contract test: metadata is supplied, so yt-dlp is never invoked.
#[tokio::test]
async fn bridge_queues_persists_refreshes_and_removes_video_without_tools() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("video-test.db");
    let manager = DownloadManager::open(
        &db_path,
        HttpClientConfig::default(),
        ResiliencePolicy::fast_for_tests(),
    )
    .unwrap();
    let mut settings = manager.get_settings();
    settings.download_dir = dir.path().join("downloads").to_string_lossy().into_owned();
    settings.categorize_subfolders = false;
    manager.update_settings(settings).unwrap();
    let shutdown = CancellationToken::new();
    let bridge = start_bridge(manager.clone(), 0, shutdown.clone())
        .await
        .unwrap();
    let base = format!("http://{}", bridge.local_addr);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let response = client
        .post(format!("{base}/api/v1/video/download"))
        .json(&serde_json::json!({
            "url":"https://example.com/watch/1", "format_id":"18", "auto_start":false,
            "headers":{"Referer":"https://example.com/"},
            "source_meta":{"title":"Video unit test", "thumbnail":null, "duration_secs":3.0,
                "format_id":"18", "webpage_url":"https://example.com/watch/1"}
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::CREATED);
    let task: TaskRecord = response.json().await.unwrap();
    assert_eq!(task.kind, TaskKind::Video);
    assert_eq!(task.state, DownloadState::Paused);
    assert_eq!(task.source_meta.as_ref().unwrap().format_id, "18");
    assert!(task.source_meta.as_ref().unwrap().output_template.is_some());
    assert_eq!(task.connections, 1);
    assert!(task.resumable);
    assert_eq!(task.headers.get("Referer").unwrap(), "https://example.com/");

    let status: serde_json::Value = client
        .get(format!("{base}/api/v1/video/tools"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(status.get("ytdlp_path").is_some());
    assert!(status.get("ffmpeg_path").is_some());
    assert!(status["ready"].is_boolean());

    let response = client.patch(format!("{base}/api/v1/downloads/{}/url", task.id))
        .json(&serde_json::json!({"url":"https://example.com/watch/2", "headers":{"Cookie":"session=fresh"}, "auto_resume":false}))
        .send().await.unwrap();
    assert!(response.status().is_success());
    let refreshed: TaskRecord = response.json().await.unwrap();
    assert_eq!(
        refreshed.source_meta.unwrap().webpage_url,
        "https://example.com/watch/2"
    );

    let reloaded = vortex_service::TaskStore::open(&db_path)
        .unwrap()
        .get_task(&task.id)
        .unwrap()
        .unwrap();
    assert_eq!(reloaded.kind, TaskKind::Video);
    let destination = std::path::PathBuf::from(&task.dest_path);
    std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
    std::fs::write(&destination, b"finished-video").unwrap();
    let partial = destination.with_extension("f18.mp4.part");
    std::fs::write(&partial, b"partial").unwrap();
    let unrelated = destination.parent().unwrap().join("unrelated.mp4.part");
    std::fs::write(&unrelated, b"keep").unwrap();
    manager.remove_task(&task.id, true).unwrap();
    assert!(!destination.exists());
    assert!(!partial.exists());
    assert!(unrelated.exists());
    assert!(manager.get_task(&task.id).is_none());
    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(3), bridge.join_handle)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn video_rejects_invalid_url_and_header_before_enqueue() {
    let manager = DownloadManager::open_in_memory(
        HttpClientConfig::default(),
        ResiliencePolicy::fast_for_tests(),
    )
    .unwrap();
    for url in ["", "--exec=bad", "file:///C:/secret"] {
        assert!(manager
            .add_video_download(vortex_service::AddVideoDownloadInput {
                url: url.into(),
                format_id: None,
                headers: HashMap::new(),
                auto_start: false,
                source_meta: None,
                dest_path: None,
                verify_sha256: false,
                expected_sha256: None,
                subtitles: false,
                audio_only_mp3: false,
            })
            .await
            .is_err());
    }
    let mut headers = HashMap::new();
    headers.insert("Cookie".into(), "abc\r\nInjected: yes".into());
    assert!(manager
        .add_video_download(vortex_service::AddVideoDownloadInput {
            url: "https://example.com/video".into(),
            format_id: None,
            headers,
            auto_start: false,
            source_meta: None,
            dest_path: None,
            verify_sha256: false,
            expected_sha256: None,
            subtitles: false,
            audio_only_mp3: false,
        })
        .await
        .is_err());
    assert!(manager.list_tasks().is_empty());
}
