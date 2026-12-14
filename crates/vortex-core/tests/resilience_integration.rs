use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, Notify};
use tokio_util::sync::CancellationToken;
use vortex_core::{
    DownloadEvent, DownloadOutcome, DownloadRequest, DownloadState, HttpClientConfig, HttpEngine,
    ResiliencePolicy, SpeedLimiter,
};

fn make_payload(len: usize) -> (Vec<u8>, String) {
    let mut data = vec![0u8; len];
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    for byte in &mut data {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = (state & 0xFF) as u8;
    }
    let sha = hex::encode(Sha256::digest(&data));
    (data, sha)
}

fn test_engine() -> HttpEngine {
    let cfg = HttpClientConfig {
        no_proxy: true,
        connect_timeout: Duration::from_secs(3),
        read_timeout: Duration::from_secs(3),
        ..Default::default()
    };
    HttpEngine::new(cfg, ResiliencePolicy::fast_for_tests()).unwrap()
}

#[derive(Clone, Copy)]
enum ServerMode {
    OutageMidDownload,
    WorkStealingSlowFirst,
    ExpiringToken403,
    RateLimit429,
    ThrottledForPause,
    /// Simulates a CDN that would gzip a byte-range response when the client advertises
    /// `Accept-Encoding: gzip` (raw.githubusercontent.com does exactly this).
    GzipTrap,
}

struct MockState {
    payload: Vec<u8>,
    etag: &'static str,
    mode: ServerMode,
    outage_triggered: AtomicBool,
    outage_active: AtomicBool,
    failed_attempts_during_outage: AtomicUsize,
    old_token_expired: AtomicBool,
    bytes_sent_old: AtomicUsize,
    fresh_requested_byte_zero: AtomicBool,
    in_flight: AtomicUsize,
    rate_limit_hits: AtomicUsize,
    gzip_requests: AtomicUsize,
}

async fn spawn_mock_server(mode: ServerMode, payload: Vec<u8>) -> (String, Arc<MockState>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(MockState {
        payload,
        etag: "\"vortex-test-etag-v1\"",
        mode,
        outage_triggered: AtomicBool::new(false),
        outage_active: AtomicBool::new(false),
        failed_attempts_during_outage: AtomicUsize::new(0),
        old_token_expired: AtomicBool::new(false),
        bytes_sent_old: AtomicUsize::new(0),
        fresh_requested_byte_zero: AtomicBool::new(false),
        in_flight: AtomicUsize::new(0),
        rate_limit_hits: AtomicUsize::new(0),
        gzip_requests: AtomicUsize::new(0),
    });

    let srv_state = state.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let st = srv_state.clone();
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
                    if buf[..total_read].windows(4).any(|w| w == b"\r\n\r\n") || total_read == buf.len() {
                        break;
                    }
                }

                if matches!(st.mode, ServerMode::OutageMidDownload) && st.outage_active.load(Ordering::Acquire) {
                    st.failed_attempts_during_outage.fetch_add(1, Ordering::Relaxed);
                    // Simulate abrupt connection drop while network is offline.
                    drop(sock);
                    return;
                }

                let req_str = String::from_utf8_lossy(&buf[..total_read]);
                let mut lines = req_str.lines();
                let first_line = lines.next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let target = parts.next().unwrap_or("/");

                let mut range_hdr: Option<(u64, u64)> = None;
                let mut accept_encoding: Option<String> = None;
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
                        if k.trim().eq_ignore_ascii_case("accept-encoding") {
                            accept_encoding = Some(v.trim().to_ascii_lowercase());
                        }
                    }
                }

                // Trap: a CDN honoring `Accept-Encoding: gzip` would answer a byte-range
                // request with a gzipped payload whose length no longer matches Content-Range.
                if matches!(st.mode, ServerMode::GzipTrap) {
                    let advertises_compression = accept_encoding.as_deref().is_some_and(|v| {
                        v.contains("gzip") || v.contains("br") || v.contains("deflate")
                    });
                    if advertises_compression {
                        st.gzip_requests.fetch_add(1, Ordering::Relaxed);
                        let resp = "HTTP/1.1 206 Partial Content\r\nContent-Encoding: gzip\r\n\
                                    Content-Length: 12\r\nContent-Range: bytes 0-11/12\r\n\
                                    Connection: close\r\n\r\nnot-a-gzip!!";
                        let _ = sock.write_all(resp.as_bytes()).await;
                        return;
                    }
                }

                if matches!(st.mode, ServerMode::ExpiringToken403)
                    && target.contains("token=old")
                    && st.old_token_expired.load(Ordering::Acquire)
                {
                    let resp = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = sock.write_all(resp.as_bytes()).await;
                    return;
                }

                if matches!(st.mode, ServerMode::RateLimit429) && method == "GET" {
                    let cur = st.in_flight.fetch_add(1, Ordering::AcqRel) + 1;
                    if cur > 1 && st.rate_limit_hits.load(Ordering::Relaxed) < 4 {
                        st.rate_limit_hits.fetch_add(1, Ordering::Relaxed);
                        st.in_flight.fetch_sub(1, Ordering::AcqRel);
                        let resp = "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = sock.write_all(resp.as_bytes()).await;
                        return;
                    }
                }

                let total = st.payload.len() as u64;
                if method == "HEAD" {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\nETag: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
                        st.etag
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    return;
                }

                let (start, end_incl, status_line, content_range_hdr) = match range_hdr {
                    Some((s, e)) => {
                        let clamped_end = e.min(total.saturating_sub(1));
                        (
                            s,
                            clamped_end,
                            "HTTP/1.1 206 Partial Content",
                            format!("Content-Range: bytes {s}-{clamped_end}/{total}\r\n"),
                        )
                    }
                    None => (0, total.saturating_sub(1), "HTTP/1.1 200 OK", String::new()),
                };

                let slice_len = if start <= end_incl {
                    (end_incl - start + 1) as usize
                } else {
                    0
                };
                let resp_hdr = format!(
                    "{status_line}\r\nContent-Length: {slice_len}\r\nAccept-Ranges: bytes\r\nETag: {}\r\n{content_range_hdr}Connection: close\r\n\r\n",
                    st.etag
                );
                if sock.write_all(resp_hdr.as_bytes()).await.is_err() {
                    if matches!(st.mode, ServerMode::RateLimit429) {
                        st.in_flight.fetch_sub(1, Ordering::AcqRel);
                    }
                    return;
                }

                let slice = &st.payload[start as usize..(start as usize + slice_len)];
                if target.contains("token=fresh") && start == 0 {
                    st.fresh_requested_byte_zero.store(true, Ordering::Release);
                }
                let mut offset = 0;
                while offset < slice.len() {
                    let chunk_end = (offset + 16 * 1024).min(slice.len());

                    if matches!(st.mode, ServerMode::WorkStealingSlowFirst) && start == 0 {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                    if matches!(st.mode, ServerMode::ThrottledForPause) {
                        tokio::time::sleep(Duration::from_millis(8)).await;
                    }
                    if matches!(st.mode, ServerMode::RateLimit429) {
                        tokio::time::sleep(Duration::from_millis(8)).await;
                    }

                    if sock.write_all(&slice[offset..chunk_end]).await.is_err() {
                        break;
                    }
                    let sent = chunk_end - offset;
                    offset = chunk_end;

                    if target.contains("token=old") {
                        let prev = st.bytes_sent_old.fetch_add(sent, Ordering::AcqRel);
                        if matches!(st.mode, ServerMode::ExpiringToken403) && prev + sent >= 128 * 1024 {
                            st.old_token_expired.store(true, Ordering::Release);
                            break;
                        }
                    }

                    if matches!(st.mode, ServerMode::OutageMidDownload)
                        && !st.outage_triggered.swap(true, Ordering::AcqRel)
                    {
                        st.outage_active.store(true, Ordering::Release);
                        let st_clone = st.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(450)).await;
                            st_clone.outage_active.store(false, Ordering::Release);
                        });
                        // Cut the current connection mid-transfer.
                        break;
                    }
                }

                if matches!(st.mode, ServerMode::RateLimit429) {
                    st.in_flight.fetch_sub(1, Ordering::AcqRel);
                }
            });
        }
    });

    (format!("http://{addr}"), state)
}

#[tokio::test]
async fn auto_resumes_after_mid_download_network_outage() {
    let (payload, expected_sha) = make_payload(512 * 1024);
    let (base_url, srv) = spawn_mock_server(ServerMode::OutageMidDownload, payload).await;

    let dir = tempdir().unwrap();
    let dest = dir.path().join("outage-resumed.bin");
    let mut req = DownloadRequest::new(format!("{base_url}/file.bin"), &dest);
    req.connections = 4;
    req.verify_sha256 = true;

    let (tx, mut rx) = broadcast::channel(256);
    let saw_waiting = Arc::new(AtomicBool::new(false));
    let saw_waiting_clone = saw_waiting.clone();
    let observer = tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if matches!(ev, DownloadEvent::StateChanged(DownloadState::WaitingForNetwork { .. })) {
                saw_waiting_clone.store(true, Ordering::Release);
            }
        }
    });

    let engine = test_engine();
    let outcome = engine
        .download(
            &req,
            Arc::new(SpeedLimiter::new(0)),
            CancellationToken::new(),
            Some(tx),
        )
        .await
        .expect("download should auto-recover after network outage");
    let _ = observer.await;

    match outcome {
        DownloadOutcome::Completed { total_bytes, sha256, .. } => {
            assert_eq!(total_bytes, 512 * 1024);
            assert_eq!(sha256.as_deref(), Some(expected_sha.as_str()));
        }
        other => panic!("expected Completed, got {other:?}"),
    }
    assert!(saw_waiting.load(Ordering::Acquire), "WaitingForNetwork state should have been emitted");
    assert!(
        srv.failed_attempts_during_outage.load(Ordering::Relaxed) >= 4,
        "expected multiple failed reconnect attempts during outage"
    );
}

#[tokio::test]
async fn byte_range_downloads_never_advertise_or_decode_compression() {
    // Regression: GitHub raw / many CDNs answer a Range request with a gzipped body when the
    // client advertises `Accept-Encoding: gzip`. The decoded length then disagrees with
    // Content-Range, which used to surface as "error decoding response body" and an endless
    // WaitingForNetwork loop. The engine must request `Accept-Encoding: identity`.
    let (payload, expected_sha) = make_payload(128 * 1024);
    let (base_url, srv) = spawn_mock_server(ServerMode::GzipTrap, payload).await;

    let dir = tempdir().unwrap();
    let dest = dir.path().join("identity.bin");
    let mut req = DownloadRequest::new(format!("{base_url}/identity.bin"), &dest);
    req.connections = 4;
    req.verify_sha256 = true;

    let engine = test_engine();
    let outcome = engine
        .download(&req, Arc::new(SpeedLimiter::new(0)), CancellationToken::new(), None)
        .await
        .expect("byte-range download must survive a server that offers gzip");

    match outcome {
        DownloadOutcome::Completed { total_bytes, sha256, .. } => {
            assert_eq!(total_bytes, 128 * 1024);
            assert_eq!(sha256.as_deref(), Some(expected_sha.as_str()));
        }
        other => panic!("expected Completed, got {other:?}"),
    }
    assert_eq!(
        srv.gzip_requests.load(Ordering::Relaxed),
        0,
        "engine must force Accept-Encoding: identity for byte-range downloads"
    );
}

#[tokio::test]
async fn dynamic_work_stealing_multi_segment_integrity() {
    let (payload, expected_sha) = make_payload(256 * 1024);
    let (base_url, _) = spawn_mock_server(ServerMode::WorkStealingSlowFirst, payload).await;

    let dir = tempdir().unwrap();
    let dest = dir.path().join("steal.bin");
    let mut req = DownloadRequest::new(format!("{base_url}/steal.bin"), &dest);
    req.connections = 4;
    req.verify_sha256 = true;

    let engine = test_engine();
    let outcome = engine
        .download(&req, Arc::new(SpeedLimiter::new(0)), CancellationToken::new(), None)
        .await
        .unwrap();

    match outcome {
        DownloadOutcome::Completed { total_bytes, sha256, .. } => {
            assert_eq!(total_bytes, 256 * 1024);
            assert_eq!(sha256.as_deref(), Some(expected_sha.as_str()));
        }
        other => panic!("expected Completed, got {other:?}"),
    }
}

#[tokio::test]
async fn expired_link_403_triggers_needs_refresh_and_resumes_seamlessly() {
    let (payload, expected_sha) = make_payload(512 * 1024);
    let (base_url, srv) = spawn_mock_server(ServerMode::ExpiringToken403, payload).await;

    let dir = tempdir().unwrap();
    let dest = dir.path().join("signed-asset.bin");
    let engine = test_engine();

    // First attempt with expiring token -> should stop cleanly at NeedsRefresh.
    let mut req_old = DownloadRequest::new(format!("{base_url}/file.bin?token=old"), &dest);
    req_old.connections = 2;
    let outcome1 = engine
        .download(&req_old, Arc::new(SpeedLimiter::new(0)), CancellationToken::new(), None)
        .await
        .unwrap();

    match outcome1 {
        DownloadOutcome::NeedsRefresh { status, downloaded_bytes, total_bytes, .. } => {
            assert_eq!(status, 403);
            assert_eq!(total_bytes, 512 * 1024);
            assert!(
                downloaded_bytes > 0 && downloaded_bytes < total_bytes,
                "expected partial bytes preserved: {downloaded_bytes}"
            );
        }
        other => panic!("expected NeedsRefresh, got {other:?}"),
    }

    // Second attempt with refreshed token -> must reuse `.part` and NOT re-download full 512 KiB.
    let (tx, mut rx) = broadcast::channel(128);
    let resumed_with_new_url = Arc::new(AtomicBool::new(false));
    let flag_clone = resumed_with_new_url.clone();
    let obs = tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if let DownloadEvent::ResumedFromCheckpoint { url_changed: true, already_downloaded, .. } = ev {
                if already_downloaded > 0 {
                    flag_clone.store(true, Ordering::Release);
                }
            }
        }
    });

    let mut req_fresh = DownloadRequest::new(format!("{base_url}/file.bin?token=fresh"), &dest);
    req_fresh.connections = 2;
    req_fresh.verify_sha256 = true;
    let outcome2 = engine
        .download(&req_fresh, Arc::new(SpeedLimiter::new(0)), CancellationToken::new(), Some(tx))
        .await
        .unwrap();
    let _ = obs.await;

    match outcome2 {
        DownloadOutcome::Completed { total_bytes, sha256, .. } => {
            assert_eq!(total_bytes, 512 * 1024);
            assert_eq!(sha256.as_deref(), Some(expected_sha.as_str()));
        }
        other => panic!("expected Completed, got {other:?}"),
    }
    assert!(resumed_with_new_url.load(Ordering::Acquire));
    assert!(
        !srv.fresh_requested_byte_zero.load(Ordering::Acquire),
        "fresh URL should resume from checkpoint offset > 0, never re-requesting byte 0"
    );
}

#[tokio::test]
async fn rate_limit_429_scales_down_and_completes() {
    let (payload, expected_sha) = make_payload(256 * 1024);
    let (base_url, srv) = spawn_mock_server(ServerMode::RateLimit429, payload).await;

    let dir = tempdir().unwrap();
    let dest = dir.path().join("ratelimited.bin");
    let mut req = DownloadRequest::new(format!("{base_url}/ratelimit.bin"), &dest);
    req.connections = 4;
    req.verify_sha256 = true;

    let (tx, mut rx) = broadcast::channel(128);
    let scaled_down = Arc::new(AtomicBool::new(false));
    let flag_clone = scaled_down.clone();
    let obs = tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if matches!(ev, DownloadEvent::RateLimitScaledDown { .. }) {
                flag_clone.store(true, Ordering::Release);
            }
        }
    });

    let engine = test_engine();
    let outcome = engine
        .download(&req, Arc::new(SpeedLimiter::new(0)), CancellationToken::new(), Some(tx))
        .await
        .unwrap();
    let _ = obs.await;

    match outcome {
        DownloadOutcome::Completed { total_bytes, sha256, .. } => {
            assert_eq!(total_bytes, 256 * 1024);
            assert_eq!(sha256.as_deref(), Some(expected_sha.as_str()));
        }
        other => panic!("expected Completed, got {other:?}"),
    }
    assert!(srv.rate_limit_hits.load(Ordering::Relaxed) >= 1);
    assert!(scaled_down.load(Ordering::Acquire));
}

#[tokio::test]
async fn pause_and_cold_restart_from_checkpoint() {
    let (payload, expected_sha) = make_payload(512 * 1024);
    let (base_url, _) = spawn_mock_server(ServerMode::ThrottledForPause, payload).await;

    let dir = tempdir().unwrap();
    let dest = dir.path().join("cold-restart.bin");
    let cancel = CancellationToken::new();
    let (tx, mut rx) = broadcast::channel(128);

    let cancel_trigger = cancel.clone();
    let stopper = tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if let DownloadEvent::Progress(p) = ev {
                if p.downloaded_bytes >= 64 * 1024 {
                    cancel_trigger.cancel();
                    break;
                }
            }
        }
    });

    let engine1 = test_engine();
    let mut req1 = DownloadRequest::new(format!("{base_url}/cold.bin"), &dest);
    req1.connections = 4;
    let paused = engine1
        .download(&req1, Arc::new(SpeedLimiter::new(0)), cancel, Some(tx))
        .await
        .unwrap();
    let _ = stopper.await;

    match paused {
        DownloadOutcome::Paused { downloaded_bytes, total_bytes } => {
            assert_eq!(total_bytes, 512 * 1024);
            assert!(downloaded_bytes > 0 && downloaded_bytes < total_bytes);
        }
        other => panic!("expected Paused, got {other:?}"),
    }

    // Fresh engine instance (simulates full process restart).
    let engine2 = test_engine();
    let mut req2 = DownloadRequest::new(format!("{base_url}/cold.bin"), &dest);
    req2.connections = 4;
    req2.verify_sha256 = true;
    let completed = engine2
        .download(&req2, Arc::new(SpeedLimiter::new(0)), CancellationToken::new(), None)
        .await
        .unwrap();

    match completed {
        DownloadOutcome::Completed { total_bytes, sha256, .. } => {
            assert_eq!(total_bytes, 512 * 1024);
            assert_eq!(sha256.as_deref(), Some(expected_sha.as_str()));
        }
        other => panic!("expected Completed, got {other:?}"),
    }
}

#[tokio::test]
async fn network_wakeup_resumes_waiting_download_immediately() {
    let (payload, expected_sha) = make_payload(256 * 1024);
    let (base_url, srv) = spawn_mock_server(ServerMode::OutageMidDownload, payload).await;

    let mut policy = ResiliencePolicy::fast_for_tests();
    // Long backoff: without instant wakeup, this test would stall for ~30 seconds.
    policy.network_backoff_base = Duration::from_secs(30);
    policy.network_backoff_max = Duration::from_secs(30);
    policy.max_network_wait = Some(Duration::from_secs(40));

    let cfg = HttpClientConfig {
        no_proxy: true,
        connect_timeout: Duration::from_secs(2),
        read_timeout: Duration::from_secs(2),
        ..Default::default()
    };
    let engine = HttpEngine::new(cfg, policy).unwrap();

    let dir = tempdir().unwrap();
    let dest = dir.path().join("wakeup.bin");
    let wakeup = Arc::new(Notify::new());
    let mut req = DownloadRequest::new(format!("{base_url}/wakeup.bin"), &dest);
    req.connections = 2;
    req.verify_sha256 = true;
    req.network_wakeup = Some(wakeup.clone());

    let (tx, mut rx) = broadcast::channel(128);
    let srv_clone = srv.clone();
    let wakeup_clone = wakeup.clone();
    let waker = tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if matches!(ev, DownloadEvent::StateChanged(DownloadState::WaitingForNetwork { .. })) {
                srv_clone.outage_active.store(false, Ordering::Release);
                tokio::time::sleep(Duration::from_millis(50)).await;
                wakeup_clone.notify_waiters();
                break;
            }
        }
    });

    let started = std::time::Instant::now();
    let outcome = engine
        .download(&req, Arc::new(SpeedLimiter::new(0)), CancellationToken::new(), Some(tx))
        .await
        .unwrap();
    let _ = waker.await;

    assert!(
        started.elapsed() < Duration::from_secs(5),
        "wakeup should bypass 30s backoff, elapsed {:?}",
        started.elapsed()
    );
    match outcome {
        DownloadOutcome::Completed { total_bytes, sha256, .. } => {
            assert_eq!(total_bytes, 256 * 1024);
            assert_eq!(sha256.as_deref(), Some(expected_sha.as_str()));
        }
        other => panic!("expected Completed, got {other:?}"),
    }
}

#[tokio::test]
async fn multi_connection_uses_distinct_tcp_sockets() {
    use std::collections::HashSet;
    use std::sync::Mutex;

    let (payload, expected_sha) = make_payload(256 * 1024);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let distinct_ports = Arc::new(Mutex::new(HashSet::<u16>::new()));
    let ports_srv = distinct_ports.clone();
    let data = Arc::new(payload);

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, peer)) = listener.accept().await else {
                break;
            };
            let ports = ports_srv.clone();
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
                let method = first.split_whitespace().next().unwrap_or("GET");

                let total = data.len() as u64;
                if method == "HEAD" {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\nETag: \"multi-tcp\"\r\nConnection: close\r\n\r\n"
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    return;
                }

                ports.lock().unwrap().insert(peer.port());

                let mut range = (0u64, total.saturating_sub(1));
                for line in lines {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("range") {
                            if let Some((a, b)) = v.trim().trim_start_matches("bytes=").split_once('-') {
                                if let (Ok(s), Ok(e)) = (a.parse::<u64>(), b.parse::<u64>()) {
                                    range = (s, e.min(total.saturating_sub(1)));
                                }
                            }
                        }
                    }
                }

                let slice_len = (range.1 - range.0 + 1) as usize;
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {slice_len}\r\nAccept-Ranges: bytes\r\nETag: \"multi-tcp\"\r\nContent-Range: bytes {}-{}/{total}\r\nConnection: close\r\n\r\n",
                    range.0, range.1
                );
                if sock.write_all(hdr.as_bytes()).await.is_err() {
                    return;
                }
                let slice = &data[range.0 as usize..range.0 as usize + slice_len];
                for chunk in slice.chunks(16 * 1024) {
                    tokio::time::sleep(Duration::from_millis(12)).await;
                    if sock.write_all(chunk).await.is_err() {
                        break;
                    }
                }
            });
        }
    });

    let dir = tempdir().unwrap();
    let dest = dir.path().join("multi-tcp.bin");
    let mut req = DownloadRequest::new(format!("http://{addr}/multi.bin"), &dest);
    req.connections = 4;
    req.verify_sha256 = true;

    let engine = test_engine();
    let outcome = engine
        .download(&req, Arc::new(SpeedLimiter::new(0)), CancellationToken::new(), None)
        .await
        .unwrap();

    match outcome {
        DownloadOutcome::Completed { total_bytes, sha256, .. } => {
            assert_eq!(total_bytes, 256 * 1024);
            assert_eq!(sha256.as_deref(), Some(expected_sha.as_str()));
        }
        other => panic!("expected Completed, got {other:?}"),
    }
    let socket_count = distinct_ports.lock().unwrap().len();
    assert!(
        socket_count >= 2,
        "expected workers to open multiple TCP sockets, got {socket_count}"
    );
}
