use chrono::Utc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use vortex_core::{DownloadState, HttpClientConfig, ResiliencePolicy};
use vortex_service::{start_bridge, AddDownloadInput, DownloadManager, ManagerEvent, TaskRecord};

async fn manager() -> (Arc<DownloadManager>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let manager = DownloadManager::open(
        &dir.path().join("test.db"),
        HttpClientConfig {
            no_proxy: true,
            ..Default::default()
        },
        ResiliencePolicy::fast_for_tests(),
    )
    .unwrap();
    let mut settings = manager.get_settings();
    settings.download_dir = dir.path().join("downloads").to_string_lossy().into_owned();
    settings.categorize_subfolders = false;
    manager.update_settings(settings).unwrap();
    (manager, dir)
}

async fn source_server() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let requests = Arc::new(AtomicUsize::new(0));
    let counter = requests.clone();
    let app = axum::Router::new()
        .route(
            "/asset.bin",
            axum::routing::get(move || {
                counter.fetch_add(1, Ordering::SeqCst);
                async { "VortexDL utility payload" }
            }),
        )
        .route(
            "/bad.zip",
            axum::routing::get(|| async { "This is not a ZIP archive" }),
        )
        .route(
            "/page",
            axum::routing::get(|| async {
                r#"<a href="asset.bin">file</a><a href="/doc.pdf">PDF</a><img src="/image.jpg">"#
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (url, requests, handle)
}

fn input(url: &str, filename: &str) -> AddDownloadInput {
    serde_json::from_value(serde_json::json!({"url": url, "filename": filename, "auto_start": false, "create_paused": true})).unwrap()
}

async fn wait_for(
    manager: &DownloadManager,
    id: &str,
    predicate: impl Fn(&TaskRecord) -> bool,
) -> TaskRecord {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let task = manager.get_task(id).unwrap();
            if predicate(&task) {
                return task;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("task did not reach expected state")
}

#[tokio::test]
async fn scheduler_waits_until_due_starts_once_clears_and_persists_schedule() {
    let (manager, _dir) = manager().await;
    let (base, requests, source) = source_server().await;
    let mut add = input(&format!("{base}/asset.bin"), "scheduled.bin");
    add.auto_start = true;
    add.create_paused = false;
    add.scheduled_at = Some(Utc::now() + chrono::Duration::hours(1));
    let task = manager.add_download(add).await.unwrap();
    assert_eq!(task.state, DownloadState::Queued);
    assert_eq!(manager.scheduler_tick().await, 0);
    assert_eq!(
        requests.load(Ordering::SeqCst),
        0,
        "no probe or download before due"
    );
    manager
        .schedule_task(&task.id, Some(Utc::now() - chrono::Duration::seconds(1)))
        .await
        .unwrap();
    assert_eq!(manager.scheduler_tick().await, 1);
    assert_eq!(manager.scheduler_tick().await, 0);
    let done = wait_for(&manager, &task.id, |t| {
        matches!(t.state, DownloadState::Completed)
    })
    .await;
    assert!(done.scheduled_at.is_none());
    assert_eq!(
        std::fs::read(&done.dest_path).unwrap(),
        b"VortexDL utility payload"
    );
    assert!(manager
        .schedule_task(&task.id, Some(Utc::now()))
        .await
        .is_err());
    source.abort();
}

#[tokio::test]
async fn paused_schedules_can_be_cancelled_and_clipboard_urls_dedupe_against_tasks() {
    let (manager, _dir) = manager().await;
    let mut add = input("https://example.com/archive.zip", "cancelled.zip");
    add.scheduled_at = Some(Utc::now() + chrono::Duration::seconds(1));
    let task = manager.add_download(add).await.unwrap();
    assert_eq!(task.state, DownloadState::Paused);
    manager.schedule_task(&task.id, None).await.unwrap();
    assert_eq!(manager.scheduler_tick().await, 0);
    assert_eq!(
        manager.get_task(&task.id).unwrap().state,
        DownloadState::Paused
    );
    let mut queued = input("https://example.com/later.zip", "later.zip");
    queued.auto_start = true;
    queued.create_paused = false;
    queued.scheduled_at = Some(Utc::now() + chrono::Duration::hours(1));
    let queued = manager.add_download(queued).await.unwrap();
    let cancelled = manager.schedule_task(&queued.id, None).await.unwrap();
    assert_eq!(cancelled.state, DownloadState::Paused);
    assert!(cancelled.scheduled_at.is_none());
    let mut previous = None;
    assert!(manager
        .accept_clipboard_url("https://example.com/archive.zip", &mut previous)
        .is_none());
    assert_eq!(
        manager.accept_clipboard_url("Link: https://example.org/new.zip", &mut previous),
        Some("https://example.org/new.zip".into())
    );
    assert!(manager
        .accept_clipboard_url("https://example.org/new.zip", &mut previous)
        .is_none());
}

#[tokio::test]
async fn expected_hash_enables_hashing_rejects_mismatch_and_preserves_both_files() {
    use sha2::{Digest, Sha256};
    let (manager, _dir) = manager().await;
    let (base, _, source) = source_server().await;
    let expected = hex::encode(Sha256::digest(b"VortexDL utility payload"));
    for (name, hash, ok) in [
        (
            "good.bin",
            format!(" SHA256:{} ", expected.to_ascii_uppercase()),
            true,
        ),
        ("wrong.bin", "0".repeat(64), false),
    ] {
        let mut add = input(&format!("{base}/asset.bin"), name);
        add.auto_start = true;
        add.create_paused = false;
        add.expected_sha256 = Some(hash);
        let task = manager.add_download(add).await.unwrap();
        assert!(task.verify_sha256);
        let done = wait_for(&manager, &task.id, |t| {
            matches!(
                t.state,
                DownloadState::Completed | DownloadState::Failed { .. }
            )
        })
        .await;
        assert_eq!(done.hash_verified, ok);
        assert_eq!(done.sha256.as_deref(), Some(expected.as_str()));
        assert_eq!(matches!(done.state, DownloadState::Completed), ok);
        if !ok {
            assert!(done
                .error_message
                .unwrap()
                .starts_with("SHA-256 không khớp (mong đợi"));
        }
        assert_eq!(
            std::fs::read(done.dest_path).unwrap(),
            b"VortexDL utility payload"
        );
    }
    let mut invalid = input(&format!("{base}/asset.bin"), "invalid.bin");
    invalid.expected_sha256 = Some("not a hash".into());
    assert!(manager.add_download(invalid).await.is_err());
    assert_eq!(manager.list_tasks().len(), 2);
    source.abort();
}

#[tokio::test]
async fn bridge_schedule_and_grabber_endpoints_work_without_external_network() {
    let (manager, _dir) = manager().await;
    let (base, _, source) = source_server().await;
    let shutdown = CancellationToken::new();
    let bridge = start_bridge(manager.clone(), 0, shutdown.clone())
        .await
        .unwrap();
    let bridge_url = format!("http://{}", bridge.local_addr);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let task = manager
        .add_download(input(&format!("{base}/asset.bin"), "api.bin"))
        .await
        .unwrap();
    let future = Utc::now() + chrono::Duration::hours(1);
    let scheduled: TaskRecord = client
        .patch(format!(
            "{bridge_url}/api/v1/downloads/{}/schedule",
            task.id
        ))
        .json(&serde_json::json!({"scheduled_at": future}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(scheduled.scheduled_at.is_some());
    let cancelled: TaskRecord = client
        .patch(format!(
            "{bridge_url}/api/v1/downloads/{}/schedule",
            task.id
        ))
        .json(&serde_json::json!({"scheduled_at": null}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(cancelled.scheduled_at.is_none());
    let bad = client
        .patch(format!(
            "{bridge_url}/api/v1/downloads/{}/schedule",
            task.id
        ))
        .json(&serde_json::json!({"scheduled_at": "invalid"}))
        .send()
        .await
        .unwrap();
    assert!(!bad.status().is_success());
    let links: Vec<String> = client.post(format!("{bridge_url}/api/v1/grab"))
        .json(&serde_json::json!({"url": format!("{base}/page"), "filters": ["pdf", "jpg"], "limit": 1}))
        .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    assert_eq!(links, vec![format!("{base}/doc.pdf")]);
    shutdown.cancel();
    bridge.join_handle.await.unwrap();
    source.abort();
}

#[cfg(windows)]
#[tokio::test]
async fn extraction_error_keeps_task_completed_and_is_emitted() {
    let (manager, _dir) = manager().await;
    let (base, _, source) = source_server().await;
    let mut settings = manager.get_settings();
    settings.auto_extract = true;
    manager.update_settings(settings).unwrap();
    let mut events = manager.subscribe();
    let mut add = input(&format!("{base}/bad.zip"), "bad.zip");
    add.auto_start = true;
    add.create_paused = false;
    let task = manager.add_download(add).await.unwrap();
    let done = wait_for(&manager, &task.id, |t| t.extract_error.is_some()).await;
    assert_eq!(done.state, DownloadState::Completed);
    assert!(std::path::Path::new(&done.dest_path).is_file());
    assert!(done.extracted_path.is_none());
    let mut found = false;
    while let Ok(event) = events.try_recv() {
        if let ManagerEvent::TaskUpdated { task } = event {
            if task.extract_error.is_some() {
                found = true;
            }
        }
    }
    assert!(found);
    source.abort();
}

#[test]
fn actual_legacy_sqlite_payloads_load_without_new_fields() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("legacy.db");
    drop(vortex_service::TaskStore::open(&db_path).unwrap());
    let legacy_task = serde_json::json!({
        "id":"legacy-db-task", "url":"https://example.com/a.zip", "final_url":"https://example.com/a.zip",
        "dest_path":"D:/a.zip", "filename":"a.zip", "category":"archive", "protocol":"http",
        "state":{"state":"paused"}, "total_bytes":100, "downloaded_bytes":42, "speed_bps":0,
        "active_connections":0, "target_connections":8, "resumable":true, "etag":null,
        "last_modified":null, "headers":{}, "mirrors":[], "connections":8, "verify_sha256":false,
        "sha256":null, "error_message":null, "segments":[],
        "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:00:00Z"
    });
    let connection = rusqlite::Connection::open(&db_path).unwrap();
    connection.execute("INSERT INTO tasks(id,created_at,updated_at,payload_json) VALUES (?1,?2,?2,?3)",
        rusqlite::params!["legacy-db-task", "2026-01-01T00:00:00Z", legacy_task.to_string()]).unwrap();
    connection.execute("INSERT INTO settings(id,payload_json) VALUES (1,?1)",
        [r#"{"download_dir":"D:/custom","default_connections":12}"#]).unwrap();
    drop(connection);
    let manager = DownloadManager::open(&db_path, HttpClientConfig::default(), ResiliencePolicy::default()).unwrap();
    let task = manager.get_task("legacy-db-task").unwrap();
    assert_eq!(task.downloaded_bytes, 42);
    assert!(task.scheduled_at.is_none() && task.expected_sha256.is_none() && task.extracted_path.is_none() && task.extract_error.is_none());
    assert!(!task.hash_verified);
    let settings = manager.get_settings();
    assert_eq!(settings.download_dir, "D:/custom");
    assert_eq!(settings.default_connections, 12);
    assert_eq!(settings.post_action, vortex_service::PostAction::None);
    assert_eq!(settings.post_action_delay_secs, 60);
    assert!(settings.notify_on_complete);
    assert!(!settings.auto_extract && !settings.clipboard_monitor);
}
