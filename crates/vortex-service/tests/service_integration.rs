use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use vortex_core::{DownloadState, HttpClientConfig, ResiliencePolicy};
use vortex_service::{
    start_bridge, AddDownloadInput, AppSettings, DownloadManager, ManagerEvent, RefreshUrlInput,
    TaskRecord, TaskStore,
};

fn make_payload(len: usize) -> (Vec<u8>, String) {
    let mut data = vec![0u8; len];
    let mut state: u64 = 0x517C_C1B7_2722_0A95;
    for b in &mut data {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *b = (state & 0xFF) as u8;
    }
    let sha = hex::encode(Sha256::digest(&data));
    (data, sha)
}

async fn spawn_expiring_file_server(payload: Vec<u8>) -> (String, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let expired = Arc::new(AtomicBool::new(false));
    let bytes_old = Arc::new(AtomicUsize::new(0));
    let fresh_requested_zero = Arc::new(AtomicBool::new(false));

    let exp_srv = expired.clone();
    let old_srv = bytes_old.clone();
    let fresh_srv = fresh_requested_zero.clone();
    let data = Arc::new(payload);

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let exp = exp_srv.clone();
            let old = old_srv.clone();
            let fresh = fresh_srv.clone();
            let data = data.clone();

            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let mut total_read = 0;
                loop {
                    let Ok(n) = sock.read(&mut buf[total_read..]).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    total_read += n;
                    if buf[..total_read].windows(4).any(|w| w == b"\r\n\r\n")
                        || total_read == buf.len()
                    {
                        break;
                    }
                }

                let req_str = String::from_utf8_lossy(&buf[..total_read]);
                let mut lines = req_str.lines();
                let first = lines.next().unwrap_or("");
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let target = parts.next().unwrap_or("/");

                let mut range_hdr: Option<(u64, u64)> = None;
                for line in lines {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("range") {
                            if let Some(r) = v.trim().strip_prefix("bytes=") {
                                if let Some((a, b)) = r.split_once('-') {
                                    if let (Ok(s), Ok(e)) = (a.parse::<u64>(), b.parse::<u64>()) {
                                        range_hdr = Some((s, e));
                                    }
                                }
                            }
                        }
                    }
                }

                if target.contains("token=old") && exp.load(Ordering::Acquire) {
                    let resp =
                        "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = sock.write_all(resp.as_bytes()).await;
                    return;
                }

                let total = data.len() as u64;
                if method == "HEAD" {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\nETag: \"bridge-test\"\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n"
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    return;
                }

                let (start, end_incl, status, cr) = match range_hdr {
                    Some((s, e)) => {
                        let ce = e.min(total.saturating_sub(1));
                        (
                            s,
                            ce,
                            "HTTP/1.1 206 Partial Content",
                            format!("Content-Range: bytes {s}-{ce}/{total}\r\n"),
                        )
                    }
                    None => (0, total.saturating_sub(1), "HTTP/1.1 200 OK", String::new()),
                };

                let slice_len = (end_incl - start + 1) as usize;
                let hdr = format!(
                    "{status}\r\nContent-Length: {slice_len}\r\nAccept-Ranges: bytes\r\nETag: \"bridge-test\"\r\n{cr}Connection: close\r\n\r\n"
                );
                if sock.write_all(hdr.as_bytes()).await.is_err() {
                    return;
                }

                let slice = &data[start as usize..start as usize + slice_len];
                if target.contains("token=fresh") && start == 0 {
                    fresh.store(true, Ordering::Release);
                }
                let mut offset = 0;
                while offset < slice.len() {
                    let next = (offset + 16 * 1024).min(slice.len());
                    if sock.write_all(&slice[offset..next]).await.is_err() {
                        break;
                    }
                    let sent = next - offset;
                    offset = next;
                    if target.contains("token=old") {
                        let prev = old.fetch_add(sent, Ordering::AcqRel);
                        if prev + sent >= 96 * 1024 {
                            exp.store(true, Ordering::Release);
                            break;
                        }
                    }
                }
            });
        }
    });

    (format!("http://{addr}"), fresh_requested_zero)
}

#[test]
fn sqlite_wal_persists_tasks_and_recovers_interrupted_on_restart() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("vortex.db");

    {
        let store = TaskStore::open(&db_path).unwrap();
        let mut settings = AppSettings::default();
        settings.default_connections = 12;
        settings.global_speed_limit_kbps = 2048;
        store.save_settings(&settings).unwrap();

        let now = chrono::Utc::now();
        let task = TaskRecord {
            kind: Default::default(),
            source_meta: None,
            id: "task-crash-1".into(),
            url: "https://example.com/archive.zip".into(),
            final_url: "https://example.com/archive.zip".into(),
            dest_path: dir.path().join("archive.zip").to_string_lossy().to_string(),
            filename: "archive.zip".into(),
            category: vortex_core::Category::Archive,
            protocol: vortex_core::ProtocolKind::Http,
            state: DownloadState::Downloading,
            total_bytes: 1_000_000,
            downloaded_bytes: 250_000,
            speed_bps: 120_000,
            active_connections: 8,
            target_connections: 8,
            resumable: true,
            etag: Some("\"e1\"".into()),
            last_modified: None,
            headers: HashMap::new(),
            mirrors: Vec::new(),
            connections: 12,
            verify_sha256: false,
            expected_sha256: None,
            sha256: None,
            hash_verified: false,
            scheduled_at: None,
            extracted_path: None,
            extract_error: None,
            error_message: None,
            segments: Vec::new(),
            created_at: now,
            updated_at: now,
        };
        store.upsert_task(&task).unwrap();
    }

    // Reopen DB on simulated restart -> active Downloading task must safely become Paused.
    let store2 = TaskStore::open(&db_path).unwrap();
    let interrupted = store2.mark_interrupted_tasks_paused().unwrap();
    assert_eq!(interrupted, vec!["task-crash-1"]);

    let loaded_task = store2.get_task("task-crash-1").unwrap().unwrap();
    assert_eq!(loaded_task.state, DownloadState::Paused);
    assert_eq!(loaded_task.speed_bps, 0);
    assert_eq!(loaded_task.downloaded_bytes, 250_000);

    let loaded_settings = store2.load_settings().unwrap();
    assert_eq!(loaded_settings.default_connections, 12);
    assert_eq!(loaded_settings.global_speed_limit_kbps, 2048);
}

#[tokio::test]
async fn local_bridge_downloads_and_refreshes_expired_403_url_end_to_end() {
    let (payload, expected_sha) = make_payload(384 * 1024);
    let (file_srv_url, fresh_requested_zero) = spawn_expiring_file_server(payload).await;

    let dir = tempdir().unwrap();
    let db_path = dir.path().join("service.db");
    let client_cfg = HttpClientConfig {
        no_proxy: true,
        connect_timeout: Duration::from_secs(3),
        read_timeout: Duration::from_secs(3),
        ..Default::default()
    };
    let manager =
        DownloadManager::open(&db_path, client_cfg, ResiliencePolicy::fast_for_tests()).unwrap();
    let mut settings = manager.get_settings();
    settings.download_dir = dir.path().join("downloads").to_string_lossy().to_string();
    settings.categorize_subfolders = false;
    manager.update_settings(settings).unwrap();

    let shutdown = CancellationToken::new();
    let bridge = start_bridge(manager.clone(), 0, shutdown.clone())
        .await
        .unwrap();
    let bridge_url = format!("http://{}", bridge.local_addr);

    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut rx = manager.subscribe();

    let add_resp = http
        .post(format!("{bridge_url}/api/v1/downloads"))
        .json(&AddDownloadInput {
            url: format!("{file_srv_url}/asset.bin?token=old"),
            filename: Some("asset.bin".into()),
            dest_path: None,
            headers: HashMap::new(),
            mirrors: Vec::new(),
            connections: Some(2),
            verify_sha256: true,
            expected_sha256: None,
            auto_start: true,
            create_paused: false,
            scheduled_at: None,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(add_resp.status(), reqwest::StatusCode::CREATED);
    let created: TaskRecord = add_resp.json().await.unwrap();

    // Wait for 403 -> NeedsRefresh state event.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    loop {
        let ev = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("timed out waiting for NeedsRefresh")
            .unwrap();
        if let ManagerEvent::TaskUpdated { task } = ev {
            if task.id == created.id
                && matches!(task.state, DownloadState::NeedsRefresh { status: 403, .. })
            {
                break;
            }
        }
    }

    // Refresh expired link via Bridge PATCH endpoint.
    let patch_resp = http
        .patch(format!("{bridge_url}/api/v1/downloads/{}/url", created.id))
        .json(&RefreshUrlInput {
            url: format!("{file_srv_url}/asset.bin?token=fresh"),
            headers: None,
            auto_resume: true,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(patch_resp.status(), reqwest::StatusCode::OK);

    // Wait for completion.
    let done_task = loop {
        let ev = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("timed out waiting for Completed")
            .unwrap();
        if let ManagerEvent::TaskUpdated { task } = ev {
            if task.id == created.id && matches!(task.state, DownloadState::Completed) {
                break task;
            }
        }
    };

    assert_eq!(done_task.total_bytes, 384 * 1024);
    assert_eq!(done_task.sha256.as_deref(), Some(expected_sha.as_str()));
    assert!(
        !fresh_requested_zero.load(Ordering::Acquire),
        "resumed download should not re-request byte 0"
    );

    shutdown.cancel();
    let _ = bridge.join_handle.await;
}

#[tokio::test]
async fn bridge_blocks_untrusted_web_origin_and_allows_extension_origin() {
    let manager = DownloadManager::open_in_memory(
        HttpClientConfig {
            no_proxy: true,
            ..Default::default()
        },
        ResiliencePolicy::fast_for_tests(),
    )
    .unwrap();
    let shutdown = CancellationToken::new();
    let bridge = start_bridge(manager, 0, shutdown.clone()).await.unwrap();
    let base = format!("http://{}", bridge.local_addr);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    let evil = client
        .get(format!("{base}/api/v1/health"))
        .header("Origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(evil.status(), reqwest::StatusCode::FORBIDDEN);

    let spoofed_local = client
        .get(format!("{base}/api/v1/health"))
        .header("Origin", "http://localhost.evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(spoofed_local.status(), reqwest::StatusCode::FORBIDDEN);

    let ext = client
        .get(format!("{base}/api/v1/health"))
        .header("Origin", "chrome-extension://abcdefghijklmnop")
        .send()
        .await
        .unwrap();
    assert_eq!(ext.status(), reqwest::StatusCode::OK);

    let no_origin = client
        .get(format!("{base}/api/v1/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(no_origin.status(), reqwest::StatusCode::OK);

    shutdown.cancel();
    let _ = bridge.join_handle.await;
}

#[tokio::test]
async fn http_download_renames_fallback_filename_from_rfc5987_content_disposition() {
    let (payload, expected_sha) = make_payload(128 * 1024);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let data = Arc::new(payload);

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let data = data.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let mut nread = 0;
                loop {
                    let Ok(n) = sock.read(&mut buf[nread..]).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    nread += n;
                    if buf[..nread].windows(4).any(|w| w == b"\r\n\r\n") || nread == buf.len() {
                        break;
                    }
                }
                let req = String::from_utf8_lossy(&buf[..nread]);
                let first = req.lines().next().unwrap_or("");
                let method = first.split_whitespace().next().unwrap_or("GET");
                let total = data.len() as u64;
                let cd = "Content-Disposition: attachment; filename*=UTF-8''B%C3%A1o%20c%C3%A1o.bin\r\n";

                if method == "HEAD" {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\nETag: \"cd-test\"\r\n{cd}Connection: close\r\n\r\n"
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    return;
                }

                let mut range = (0u64, total - 1);
                for line in req.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("range") {
                            if let Some((a, b)) = v.trim().trim_start_matches("bytes=").split_once('-') {
                                if let (Ok(s), Ok(e)) = (a.parse::<u64>(), b.parse::<u64>()) {
                                    range = (s, e.min(total - 1));
                                }
                            }
                        }
                    }
                }
                let len = (range.1 - range.0 + 1) as usize;
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {len}\r\nAccept-Ranges: bytes\r\nETag: \"cd-test\"\r\n{cd}Content-Range: bytes {}-{}/{total}\r\nConnection: close\r\n\r\n",
                    range.0, range.1
                );
                if sock.write_all(hdr.as_bytes()).await.is_ok() {
                    let _ = sock
                        .write_all(&data[range.0 as usize..range.0 as usize + len])
                        .await;
                }
            });
        }
    });

    let dir = tempdir().unwrap();
    let db_path = dir.path().join("rename.db");
    let manager = DownloadManager::open(
        &db_path,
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

    let mut rx = manager.subscribe();
    let task = manager
        .add_download(AddDownloadInput {
            url: format!("http://{addr}/download?id=99"),
            filename: None,
            dest_path: None,
            headers: HashMap::new(),
            mirrors: Vec::new(),
            connections: Some(2),
            verify_sha256: true,
            expected_sha256: None,
            scheduled_at: None,
            auto_start: true,
            create_paused: false,
        })
        .await
        .unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    let done = loop {
        let ev = tokio::time::timeout_at(deadline, rx.recv())
            .await
            .expect("timed out waiting for renamed task")
            .unwrap();
        if let ManagerEvent::TaskUpdated { task: updated } = ev {
            if updated.id == task.id && matches!(updated.state, DownloadState::Completed) {
                break updated;
            }
        }
    };

    assert_eq!(done.filename, "Báo cáo.bin");
    assert_eq!(done.sha256.as_deref(), Some(expected_sha.as_str()));
    assert!(std::path::Path::new(&done.dest_path).exists());
}
