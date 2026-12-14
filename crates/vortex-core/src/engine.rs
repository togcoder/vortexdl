use crate::error::{
    classify_http_status, classify_io_error, classify_reqwest_error, ErrorClass, VortexError,
};
use crate::limiter::SpeedLimiter;
use crate::resilience::{AdaptiveConcurrency, ResiliencePolicy};
use crate::segment::{initial_segments, Segment, SegmentTable};
use crate::storage::{
    checkpoint_path, compute_sha256, load_checkpoint, part_path, promote_part_file,
    save_checkpoint_atomic, Checkpoint, FileIdentity,
};
use crate::state::{DownloadEvent, DownloadOutcome, DownloadState, ProgressSnapshot};
use futures_util::StreamExt;
use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT_ENCODING, ACCEPT_RANGES, CONTENT_DISPOSITION,
    CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG, LAST_MODIFIED, RANGE,
    RETRY_AFTER,
};
use reqwest::{Client, StatusCode};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, Notify};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

pub const DEFAULT_BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";

/// HTTP client configuration supporting natural HTTP/2 + HTTP/1.1 negotiation,
/// proxy overrides, and realistic User-Agent defaults.
#[derive(Debug, Clone)]
pub struct HttpClientConfig {
    pub proxy: Option<String>,
    pub no_proxy: bool,
    pub user_agent: String,
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            proxy: None,
            no_proxy: false,
            user_agent: DEFAULT_BROWSER_USER_AGENT.to_string(),
            connect_timeout: Duration::from_secs(15),
            read_timeout: Duration::from_secs(30),
        }
    }
}

/// Metadata discovered by probing a remote URL.
#[derive(Debug, Clone)]
pub struct RemoteFile {
    pub final_url: String,
    pub identity: FileIdentity,
    pub size_known: bool,
    pub resumable: bool,
    pub filename: Option<String>,
    pub content_type: Option<String>,
}

/// Parameters for a download transfer.
#[derive(Debug, Clone)]
pub struct DownloadRequest {
    pub url: String,
    pub dest: PathBuf,
    pub connections: usize,
    pub headers: HeaderMap,
    pub mirrors: Vec<String>,
    pub restart: bool,
    pub overwrite: bool,
    pub verify_sha256: bool,
    /// Optional instant wakeup signal triggered when OS connectivity comes back online.
    pub network_wakeup: Option<Arc<Notify>>,
}

impl DownloadRequest {
    pub fn new(url: impl Into<String>, dest: impl Into<PathBuf>) -> Self {
        Self {
            url: url.into(),
            dest: dest.into(),
            connections: 8,
            headers: HeaderMap::new(),
            mirrors: Vec::new(),
            restart: false,
            overwrite: true,
            verify_sha256: false,
            network_wakeup: None,
        }
    }
}

/// Resilient multi-connection HTTP/HTTPS download engine.
pub struct HttpEngine {
    client: Client,
    client_cfg: HttpClientConfig,
    policy: ResiliencePolicy,
}

fn build_http_client(client_cfg: &HttpClientConfig) -> Result<Client, VortexError> {
    // Byte-range downloads require a byte-exact wire representation. Transparent
    // decompression (or advertising gzip/br/deflate) corrupts offsets: a CDN that answers
    // `Range: bytes=a-b` with `Content-Encoding: gzip` makes the decoded body length differ
    // from Content-Range/Content-Length, which used to surface as "error decoding response
    // body" and an endless WaitingForNetwork loop. Force `Accept-Encoding: identity` and
    // disable reqwest's automatic decoding so every byte written to `.part` is a byte of
    // the original file.
    let mut default_headers = HeaderMap::new();
    default_headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));

    let mut builder = Client::builder()
        .user_agent(&client_cfg.user_agent)
        .connect_timeout(client_cfg.connect_timeout)
        .read_timeout(client_cfg.read_timeout)
        .default_headers(default_headers)
        .no_gzip()
        .no_brotli()
        .no_deflate();

    if client_cfg.no_proxy {
        builder = builder.no_proxy();
    } else if let Some(proxy_url) = client_cfg
        .proxy
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let proxy = reqwest::Proxy::all(proxy_url)
            .map_err(|e| VortexError::InvalidInput(format!("invalid proxy '{proxy_url}': {e}")))?;
        builder = builder.proxy(proxy);
    }

    if let Some(ca_path) = std::env::var_os("SSL_CERT_FILE") {
        if let Ok(pem) = std::fs::read(&ca_path) {
            if let Ok(cert) = reqwest::Certificate::from_pem(&pem) {
                builder = builder.add_root_certificate(cert);
            }
        }
    }

    builder
        .build()
        .map_err(|e| VortexError::InvalidInput(format!("failed to build HTTP client: {e}")))
}

impl HttpEngine {
    pub fn new(client_cfg: HttpClientConfig, policy: ResiliencePolicy) -> Result<Self, VortexError> {
        let client = build_http_client(&client_cfg)?;
        Ok(Self {
            client,
            client_cfg,
            policy,
        })
    }

    pub fn policy(&self) -> &ResiliencePolicy {
        &self.policy
    }

    /// Probes the remote URL with automatic retry across transient network drops.
    pub async fn probe(
        &self,
        url: &str,
        headers: &HeaderMap,
        cancel: &CancellationToken,
        events: Option<&broadcast::Sender<DownloadEvent>>,
    ) -> Result<RemoteFile, VortexError> {
        self.probe_with_wakeup(url, headers, cancel, None, events).await
    }

    /// Probes the remote URL with automatic retry, optional instant network wakeup, and live events.
    pub async fn probe_with_wakeup(
        &self,
        url: &str,
        headers: &HeaderMap,
        cancel: &CancellationToken,
        wakeup: Option<&Arc<Notify>>,
        events: Option<&broadcast::Sender<DownloadEvent>>,
    ) -> Result<RemoteFile, VortexError> {
        match self
            .probe_internal(url, headers, cancel, wakeup, events)
            .await?
        {
            ProbeOutcome::Ready(remote) => Ok(remote),
            ProbeOutcome::NeedsRefresh { status, reason } => Err(VortexError::FatalHttp {
                status,
                message: reason,
            }),
        }
    }

    async fn probe_internal(
        &self,
        url: &str,
        headers: &HeaderMap,
        cancel: &CancellationToken,
        wakeup: Option<&Arc<Notify>>,
        events: Option<&broadcast::Sender<DownloadEvent>>,
    ) -> Result<ProbeOutcome, VortexError> {
        emit(events, DownloadEvent::StateChanged(DownloadState::Probing));
        let mut net_attempts: u32 = 0;
        let mut server_attempts: u32 = 0;
        let mut outage_start: Option<Instant> = None;

        loop {
            if cancel.is_cancelled() {
                return Err(VortexError::Network("cancelled during probe".into()));
            }
            match probe_once(&self.client, url, headers).await {
                Ok(remote) => return Ok(ProbeOutcome::Ready(remote)),
                Err(AttemptFault { class, message, .. }) => match class {
                    ErrorClass::AuthOrLinkExpired(status) => {
                        return Ok(ProbeOutcome::NeedsRefresh {
                            status,
                            reason: message,
                        });
                    }
                    ErrorClass::TransientNetwork => {
                        let start = *outage_start.get_or_insert_with(Instant::now);
                        if let Some(max_wait) = self.policy.max_network_wait {
                            if start.elapsed() >= max_wait {
                                return Err(VortexError::Network(message));
                            }
                        }
                        net_attempts = net_attempts.saturating_add(1);
                        let backoff = self.policy.backoff_for_attempt(net_attempts);
                        emit(
                            events,
                            DownloadEvent::StateChanged(DownloadState::WaitingForNetwork {
                                reason: message,
                                retry_in_ms: backoff.as_millis() as u64,
                                attempt: net_attempts,
                            }),
                        );
                        if sleep_or_cancel_or_wakeup(backoff, cancel, wakeup).await {
                            return Err(VortexError::Network("cancelled while waiting for network".into()));
                        }
                    }
                    ErrorClass::RateLimited(retry_after) | ErrorClass::ServerTemporary(retry_after) => {
                        server_attempts = server_attempts.saturating_add(1);
                        if server_attempts > self.policy.max_server_retries {
                            return Err(VortexError::ServerTemporary {
                                status: 503,
                                message,
                            });
                        }
                        let wait = retry_after.unwrap_or_else(|| self.policy.backoff_for_attempt(server_attempts));
                        if sleep_or_cancel(wait, cancel).await {
                            return Err(VortexError::Network("cancelled during server backoff".into()));
                        }
                    }
                    ErrorClass::TransientBody => {
                        server_attempts = server_attempts.saturating_add(1);
                        if server_attempts > self.policy.max_server_retries {
                            return Err(VortexError::Network(format!(
                                "response body could not be decoded after {server_attempts} attempts: {message}"
                            )));
                        }
                        let wait = self.policy.backoff_for_attempt(server_attempts);
                        if sleep_or_cancel(wait, cancel).await {
                            return Err(VortexError::Network(
                                "cancelled during body-retry backoff".into(),
                            ));
                        }
                    }
                    ErrorClass::FatalHttp(status) => {
                        return Err(VortexError::FatalHttp { status, message });
                    }
                    ErrorClass::RangeNotSupported => return Err(VortexError::RangeNotSupported),
                    ErrorClass::RemoteFileChanged => return Err(VortexError::RemoteFileChanged),
                    ErrorClass::DiskFull => return Err(VortexError::DiskFull(message)),
                },
            }
        }
    }

    /// Executes a resilient download, preserving `.part` + `.vortex.json` across pauses,
    /// network drops, and expired links (`NeedsRefresh`).
    pub async fn download(
        &self,
        req: &DownloadRequest,
        limiter: Arc<SpeedLimiter>,
        cancel: CancellationToken,
        events: Option<broadcast::Sender<DownloadEvent>>,
    ) -> Result<DownloadOutcome, VortexError> {
        let started = Instant::now();
        let events_ref = events.as_ref();

        let remote = match self
            .probe_internal(&req.url, &req.headers, &cancel, req.network_wakeup.as_ref(), events_ref)
            .await?
        {
            ProbeOutcome::Ready(r) => r,
            ProbeOutcome::NeedsRefresh { status, reason } => {
                emit(
                    events_ref,
                    DownloadEvent::StateChanged(DownloadState::NeedsRefresh {
                        status,
                        reason: reason.clone(),
                    }),
                );
                return Ok(DownloadOutcome::NeedsRefresh {
                    status,
                    downloaded_bytes: 0,
                    total_bytes: 0,
                    reason,
                });
            }
        };

        if let Some(parent) = req.dest.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }

        let part = part_path(&req.dest);
        let ck_path = checkpoint_path(&req.dest);

        if remote.resumable && remote.size_known {
            let outcome = self
                .download_segmented(
                    req,
                    &remote,
                    &part,
                    &ck_path,
                    limiter,
                    cancel,
                    events.clone(),
                    started,
                )
                .await?;
            return Ok(outcome);
        }

        // Non-resumable fallback: refuse to overwrite an existing resumable checkpoint.
        if !req.restart && part.exists() && ck_path.exists() {
            return Err(VortexError::RangeNotSupported);
        }
        let _ = std::fs::remove_file(&ck_path);
        self.download_single(req, &remote, &part, limiter, cancel, events, started)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_segmented(
        &self,
        req: &DownloadRequest,
        remote: &RemoteFile,
        part: &Path,
        ck_path: &Path,
        limiter: Arc<SpeedLimiter>,
        cancel: CancellationToken,
        events: Option<broadcast::Sender<DownloadEvent>>,
        started: Instant,
    ) -> Result<DownloadOutcome, VortexError> {
        let total_bytes = remote.identity.size;
        let events_ref = events.as_ref();

        let (file, initial_ranges) = if !req.restart && part.exists() && ck_path.exists() {
            let saved = load_checkpoint(ck_path)?;
            if !saved.identity.is_compatible(&remote.identity)
                || std::fs::metadata(part)?.len() != total_bytes
            {
                return Err(VortexError::RemoteFileChanged);
            }
            let remaining_sum: u64 = saved.segments.iter().map(|(p, e)| e.saturating_sub(*p)).sum();
            let already = total_bytes.saturating_sub(remaining_sum);
            emit(
                events_ref,
                DownloadEvent::ResumedFromCheckpoint {
                    already_downloaded: already,
                    total_bytes,
                    url_changed: saved.url != req.url,
                },
            );
            let f = OpenOptions::new().write(true).open(part)?;
            (f, saved.segments)
        } else {
            let f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(part)?;
            f.set_len(total_bytes).map_err(|e| {
                if classify_io_error(&e) == ErrorClass::DiskFull {
                    VortexError::DiskFull(e.to_string())
                } else {
                    VortexError::Io(e)
                }
            })?;
            let ranges = initial_segments(total_bytes, req.connections.clamp(1, 64));
            (f, ranges)
        };

        if initial_ranges.is_empty() || total_bytes == 0 {
            drop(file);
            promote_part_file(part, &req.dest, req.overwrite)?;
            let _ = std::fs::remove_file(ck_path);
            let sha = if req.verify_sha256 {
                Some(compute_sha256(&req.dest)?)
            } else {
                None
            };
            emit(events_ref, DownloadEvent::StateChanged(DownloadState::Completed));
            return Ok(DownloadOutcome::Completed {
                total_bytes,
                sha256: sha,
                elapsed: started.elapsed(),
            });
        }

        let mut urls = vec![remote.final_url.clone()];
        urls.extend(self.usable_mirrors(req, &remote.identity).await);

        let num_workers = req.connections.clamp(1, 64).min(initial_ranges.len().max(1));
        let abort_token = cancel.child_token();

        // Give each worker its own HTTP client pool so multi-connection downloads open
        // independent TCP sockets even when the server negotiates HTTP/2 ALPN.
        let mut worker_clients = Vec::with_capacity(num_workers);
        for _ in 0..num_workers {
            worker_clients.push(
                build_http_client(&self.client_cfg).unwrap_or_else(|_| self.client.clone()),
            );
        }

        let shared = Arc::new(SharedTransfer {
            worker_clients,
            urls,
            original_url: req.url.clone(),
            headers: req.headers.clone(),
            identity: remote.identity.clone(),
            file,
            table: SegmentTable::new(initial_ranges),
            concurrency: AdaptiveConcurrency::new(num_workers),
            limiter,
            policy: self.policy.clone(),
            total_bytes,
            active_transfers: AtomicUsize::new(0),
            events: events.clone(),
            abort_token: abort_token.clone(),
            terminal: Mutex::new(None),
            network_outage_since: Mutex::new(None),
            network_attempts: AtomicU32::new(0),
            server_attempts: AtomicU32::new(0),
            in_outage: AtomicBool::new(false),
            network_wakeup: req.network_wakeup.clone(),
        });

        emit(events_ref, DownloadEvent::StateChanged(DownloadState::Downloading));
        shared.save_checkpoint(ck_path)?;

        let bg_handle = {
            let shared = shared.clone();
            let ck_path = ck_path.to_path_buf();
            tokio::spawn(async move {
                let mut prev_downloaded = shared.downloaded_bytes();
                let mut prev_tick = Instant::now();
                let mut tick = tokio::time::interval(shared.policy.progress_interval);
                let save_every = ((shared.policy.checkpoint_interval.as_millis()
                    / shared.policy.progress_interval.as_millis().max(1))
                    as u64)
                    .max(1);

                for idx in 0u64.. {
                    tick.tick().await;
                    let downloaded = shared.downloaded_bytes();
                    let dt = prev_tick.elapsed().as_secs_f64().max(0.001);
                    let speed_bps = ((downloaded.saturating_sub(prev_downloaded)) as f64 / dt) as u64;
                    prev_downloaded = downloaded;
                    prev_tick = Instant::now();

                    emit(
                        shared.events.as_ref(),
                        DownloadEvent::Progress(ProgressSnapshot {
                            total_bytes: shared.total_bytes,
                            downloaded_bytes: downloaded,
                            speed_bps,
                            active_connections: shared.active_transfers.load(Ordering::Relaxed),
                            target_connections: shared.concurrency.target(),
                            resumable: true,
                            segments: shared.table.snapshots(),
                        }),
                    );

                    if idx % save_every == 0 {
                        let _ = shared.save_checkpoint(&ck_path);
                    }
                }
            })
        };

        let mut workers = JoinSet::new();
        for id in 0..num_workers {
            let s = shared.clone();
            workers.spawn(async move { worker_loop(s, id).await });
        }

        while let Some(res) = workers.join_next().await {
            if let Err(join_err) = res {
                shared.set_terminal(TerminalStop::Fatal(VortexError::Network(format!(
                    "worker task panicked: {join_err}"
                ))));
            }
        }

        bg_handle.abort();
        let _ = bg_handle.await;

        let remaining = shared.table.remaining_bytes();
        let downloaded = total_bytes.saturating_sub(remaining);
        let terminal = shared.terminal.lock().expect("terminal mutex poisoned").take();

        if let Some(stop) = terminal {
            let _ = shared.file.sync_all();
            shared.save_checkpoint(ck_path)?;
            drop(shared);
            match stop {
                TerminalStop::NeedsRefresh { status, reason } => {
                    emit(
                        events_ref,
                        DownloadEvent::StateChanged(DownloadState::NeedsRefresh {
                            status,
                            reason: reason.clone(),
                        }),
                    );
                    return Ok(DownloadOutcome::NeedsRefresh {
                        status,
                        downloaded_bytes: downloaded,
                        total_bytes,
                        reason,
                    });
                }
                TerminalStop::Fatal(err) => {
                    emit(
                        events_ref,
                        DownloadEvent::StateChanged(DownloadState::Failed {
                            reason: err.to_string(),
                        }),
                    );
                    return Err(err);
                }
            }
        }

        if cancel.is_cancelled() {
            let _ = shared.file.sync_all();
            shared.save_checkpoint(ck_path)?;
            drop(shared);
            emit(events_ref, DownloadEvent::StateChanged(DownloadState::Paused));
            return Ok(DownloadOutcome::Paused {
                downloaded_bytes: downloaded,
                total_bytes,
            });
        }

        if remaining > 0 {
            let _ = shared.file.sync_all();
            shared.save_checkpoint(ck_path)?;
            drop(shared);
            return Err(VortexError::Network(format!(
                "transfer stopped unexpectedly with {remaining} bytes remaining"
            )));
        }

        // Flush and explicitly drop `Arc<SharedTransfer>` so the Windows File handle is closed
        // before renaming `<dest>.part` -> `<dest>`.
        shared.file.sync_all()?;
        drop(shared);

        emit(events_ref, DownloadEvent::StateChanged(DownloadState::Verifying));
        promote_part_file(part, &req.dest, req.overwrite)?;
        let _ = std::fs::remove_file(ck_path);

        let sha256 = if req.verify_sha256 {
            Some(compute_sha256(&req.dest)?)
        } else {
            None
        };
        emit(events_ref, DownloadEvent::StateChanged(DownloadState::Completed));
        Ok(DownloadOutcome::Completed {
            total_bytes,
            sha256,
            elapsed: started.elapsed(),
        })
    }

    async fn usable_mirrors(&self, req: &DownloadRequest, identity: &FileIdentity) -> Vec<String> {
        let checks = req.mirrors.iter().map(|mirror| async move {
            let res = tokio::time::timeout(
                Duration::from_secs(10),
                probe_once(&self.client, mirror, &req.headers),
            )
            .await
            .ok()?
            .ok()?;
            (res.resumable && res.size_known && identity.is_compatible(&res.identity))
                .then_some(res.final_url)
        });
        futures_util::future::join_all(checks)
            .await
            .into_iter()
            .flatten()
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_single(
        &self,
        req: &DownloadRequest,
        remote: &RemoteFile,
        part: &Path,
        limiter: Arc<SpeedLimiter>,
        cancel: CancellationToken,
        events: Option<broadcast::Sender<DownloadEvent>>,
        started: Instant,
    ) -> Result<DownloadOutcome, VortexError> {
        let events_ref = events.as_ref();
        emit(events_ref, DownloadEvent::StateChanged(DownloadState::Downloading));

        let mut net_attempts: u32 = 0;
        let mut outage_start: Option<Instant> = None;

        loop {
            if cancel.is_cancelled() {
                emit(events_ref, DownloadEvent::StateChanged(DownloadState::Paused));
                return Ok(DownloadOutcome::Paused {
                    downloaded_bytes: 0,
                    total_bytes: remote.identity.size,
                });
            }

            let resp = match self
                .client
                .get(&remote.final_url)
                .headers(req.headers.clone())
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    let msg = e.to_string();
                    let start = *outage_start.get_or_insert_with(Instant::now);
                    if let Some(max_wait) = self.policy.max_network_wait {
                        if start.elapsed() >= max_wait {
                            return Err(VortexError::Network(msg));
                        }
                    }
                    net_attempts += 1;
                    let backoff = self.policy.backoff_for_attempt(net_attempts);
                    emit(
                        events_ref,
                        DownloadEvent::StateChanged(DownloadState::WaitingForNetwork {
                            reason: msg,
                            retry_in_ms: backoff.as_millis() as u64,
                            attempt: net_attempts,
                        }),
                    );
                    if sleep_or_cancel_or_wakeup(backoff, &cancel, req.network_wakeup.as_ref()).await {
                        emit(events_ref, DownloadEvent::StateChanged(DownloadState::Paused));
                        return Ok(DownloadOutcome::Paused {
                            downloaded_bytes: 0,
                            total_bytes: remote.identity.size,
                        });
                    }
                    continue;
                }
            };

            if !resp.status().is_success() {
                let status = resp.status();
                let retry_after = header_str(resp.headers(), RETRY_AFTER);
                match classify_http_status(status, retry_after.as_deref()) {
                    ErrorClass::AuthOrLinkExpired(code) => {
                        let reason = format!("server returned HTTP {code} on single-stream download");
                        emit(
                            events_ref,
                            DownloadEvent::StateChanged(DownloadState::NeedsRefresh {
                                status: code,
                                reason: reason.clone(),
                            }),
                        );
                        return Ok(DownloadOutcome::NeedsRefresh {
                            status: code,
                            downloaded_bytes: 0,
                            total_bytes: remote.identity.size,
                            reason,
                        });
                    }
                    ErrorClass::RateLimited(ra) | ErrorClass::ServerTemporary(ra) => {
                        net_attempts += 1;
                        if net_attempts > self.policy.max_server_retries {
                            return Err(VortexError::ServerTemporary {
                                status: status.as_u16(),
                                message: format!("HTTP {status}"),
                            });
                        }
                        let wait = ra.unwrap_or_else(|| self.policy.backoff_for_attempt(net_attempts));
                        if sleep_or_cancel(wait, &cancel).await {
                            return Ok(DownloadOutcome::Paused {
                                downloaded_bytes: 0,
                                total_bytes: remote.identity.size,
                            });
                        }
                        continue;
                    }
                    _ => {
                        return Err(VortexError::FatalHttp {
                            status: status.as_u16(),
                            message: format!("HTTP {status}"),
                        });
                    }
                }
            }

            if let Some(encoding) = foreign_content_encoding(resp.headers()) {
                return Err(VortexError::Network(format!(
                    "server sent Content-Encoding '{encoding}' for a single-stream download; \
                     byte-accurate progress is impossible"
                )));
            }

            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(part)?;
            let mut written: u64 = 0;
            let mut stream = resp.bytes_stream();
            let mut stream_err: Option<AttemptFault> = None;
            let mut body_attempts: u32 = 0;

            loop {
                tokio::select! {
                    _ = cancel.cancelled() => {
                        drop(file);
                        emit(events_ref, DownloadEvent::StateChanged(DownloadState::Paused));
                        return Ok(DownloadOutcome::Paused {
                            downloaded_bytes: written,
                            total_bytes: remote.identity.size,
                        });
                    }
                    chunk_res = tokio::time::timeout(self.policy.read_timeout, stream.next()) => {
                        match chunk_res {
                            Ok(Some(Ok(chunk))) => {
                                limiter.acquire(chunk.len()).await;
                                use std::io::Write;
                                file.write_all(&chunk)?;
                                written += chunk.len() as u64;
                                outage_start = None;
                                net_attempts = 0;
                                body_attempts = 0;
                            }
                            Ok(Some(Err(e))) => {
                                stream_err = Some(AttemptFault {
                                    class: classify_reqwest_error(&e),
                                    message: e.to_string(),
                                });
                                break;
                            }
                            Ok(None) => break,
                            Err(_) => {
                                stream_err = Some(AttemptFault {
                                    class: ErrorClass::TransientNetwork,
                                    message: "single-stream read timeout".into(),
                                });
                                break;
                            }
                        }
                    }
                }
            }

            if let Some(fault) = stream_err {
                let AttemptFault { class, message } = fault;
                if class == ErrorClass::TransientBody {
                    body_attempts += 1;
                    if body_attempts > self.policy.max_server_retries {
                        return Err(VortexError::Network(format!(
                            "response body could not be decoded after {body_attempts} attempts: {message}"
                        )));
                    }
                    let backoff = self.policy.backoff_for_attempt(body_attempts);
                    if sleep_or_cancel(backoff, &cancel).await {
                        return Ok(DownloadOutcome::Paused {
                            downloaded_bytes: written,
                            total_bytes: remote.identity.size,
                        });
                    }
                    continue;
                }
                // Non-resumable stream dropped mid-way: restart cleanly from byte 0 if within budget.
                let reason = message;
                let start = *outage_start.get_or_insert_with(Instant::now);
                if let Some(max_wait) = self.policy.max_network_wait {
                    if start.elapsed() >= max_wait {
                        return Err(VortexError::Network(reason));
                    }
                }
                net_attempts += 1;
                let backoff = self.policy.backoff_for_attempt(net_attempts);
                emit(
                    events_ref,
                    DownloadEvent::StateChanged(DownloadState::WaitingForNetwork {
                        reason,
                        retry_in_ms: backoff.as_millis() as u64,
                        attempt: net_attempts,
                    }),
                );
                if sleep_or_cancel_or_wakeup(backoff, &cancel, req.network_wakeup.as_ref()).await {
                    return Ok(DownloadOutcome::Paused {
                        downloaded_bytes: written,
                        total_bytes: remote.identity.size,
                    });
                }
                continue;
            }

            file.sync_all()?;
            drop(file);
            promote_part_file(part, &req.dest, req.overwrite)?;
            let sha256 = if req.verify_sha256 {
                Some(compute_sha256(&req.dest)?)
            } else {
                None
            };
            emit(events_ref, DownloadEvent::StateChanged(DownloadState::Completed));
            return Ok(DownloadOutcome::Completed {
                total_bytes: written,
                sha256,
                elapsed: started.elapsed(),
            });
        }
    }
}

enum ProbeOutcome {
    Ready(RemoteFile),
    NeedsRefresh { status: u16, reason: String },
}

enum TerminalStop {
    NeedsRefresh { status: u16, reason: String },
    Fatal(VortexError),
}

struct AttemptFault {
    class: ErrorClass,
    message: String,
}

struct SharedTransfer {
    worker_clients: Vec<Client>,
    urls: Vec<String>,
    original_url: String,
    headers: HeaderMap,
    identity: FileIdentity,
    file: File,
    table: SegmentTable,
    concurrency: AdaptiveConcurrency,
    limiter: Arc<SpeedLimiter>,
    policy: ResiliencePolicy,
    total_bytes: u64,
    active_transfers: AtomicUsize,
    events: Option<broadcast::Sender<DownloadEvent>>,
    abort_token: CancellationToken,
    terminal: Mutex<Option<TerminalStop>>,
    network_outage_since: Mutex<Option<Instant>>,
    network_attempts: AtomicU32,
    server_attempts: AtomicU32,
    in_outage: AtomicBool,
    network_wakeup: Option<Arc<Notify>>,
}

impl SharedTransfer {
    fn downloaded_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.table.remaining_bytes())
    }

    fn save_checkpoint(&self, ck_path: &Path) -> Result<(), VortexError> {
        let cp = Checkpoint::new(
            self.original_url.clone(),
            self.identity.clone(),
            self.table.remaining_ranges(),
        );
        save_checkpoint_atomic(ck_path, &cp)
    }

    fn set_terminal(&self, stop: TerminalStop) {
        let mut guard = self.terminal.lock().expect("terminal mutex poisoned");
        if guard.is_none() {
            *guard = Some(stop);
        }
        self.abort_token.cancel();
    }

    fn mark_progress(&self) {
        let was_in_outage = self.in_outage.swap(false, Ordering::AcqRel);
        if was_in_outage {
            *self.network_outage_since.lock().expect("outage mutex") = None;
            self.network_attempts.store(0, Ordering::Release);
            emit(
                self.events.as_ref(),
                DownloadEvent::StateChanged(DownloadState::Downloading),
            );
        }
        self.server_attempts.store(0, Ordering::Release);
        self.concurrency.on_progress_chunk();
    }
}

struct WorkerGuard {
    shared: Arc<SharedTransfer>,
    retired: bool,
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        if !self.retired {
            self.shared.concurrency.mark_worker_exited();
        }
    }
}

async fn worker_loop(shared: Arc<SharedTransfer>, worker_id: usize) {
    let mut guard = WorkerGuard {
        shared: shared.clone(),
        retired: false,
    };

    let mut url_idx = worker_id;

    loop {
        if shared.abort_token.is_cancelled() {
            break;
        }
        if shared.concurrency.try_retire() {
            guard.retired = true;
            break;
        }
        let Some(seg) = shared.table.claim(shared.policy.min_split_half_bytes) else {
            if shared.table.has_pending() && !shared.abort_token.is_cancelled() {
                tokio::task::yield_now().await;
                continue;
            }
            break;
        };

        let (pos_before, end) = seg.range();
        if pos_before >= end {
            continue;
        }

        let url = &shared.urls[url_idx % shared.urls.len()];
        let outcome = fetch_segment(&shared, worker_id, url, &seg, pos_before, end).await;
        let progressed = seg.range().0 > pos_before;

        if progressed {
            shared.mark_progress();
        }

        match outcome {
            Ok(()) => {
                // Either finished or tail-stolen; if somehow remaining > 0 (e.g., partial stream EOF),
                // return it to the pool cleanly and continue immediately.
                if seg.remaining() > 0 {
                    shared.table.requeue(seg);
                    if !progressed {
                        // Server closed cleanly with 0 bytes: treat as transient drop.
                        url_idx = url_idx.wrapping_add(1);
                        if !handle_transient_backoff(&shared, "server closed connection with 0 bytes").await {
                            break;
                        }
                    }
                }
            }
            Err(fault) => {
                shared.table.requeue(seg);
                url_idx = url_idx.wrapping_add(1);

                match fault.class {
                    ErrorClass::AuthOrLinkExpired(status) => {
                        shared.set_terminal(TerminalStop::NeedsRefresh {
                            status,
                            reason: fault.message,
                        });
                        break;
                    }
                    ErrorClass::DiskFull => {
                        shared.set_terminal(TerminalStop::Fatal(VortexError::DiskFull(fault.message)));
                        break;
                    }
                    ErrorClass::RangeNotSupported => {
                        shared.set_terminal(TerminalStop::Fatal(VortexError::RangeNotSupported));
                        break;
                    }
                    ErrorClass::RemoteFileChanged => {
                        shared.set_terminal(TerminalStop::Fatal(VortexError::RemoteFileChanged));
                        break;
                    }
                    ErrorClass::FatalHttp(status) => {
                        shared.set_terminal(TerminalStop::Fatal(VortexError::FatalHttp {
                            status,
                            message: fault.message,
                        }));
                        break;
                    }
                    ErrorClass::RateLimited(retry_after) => {
                        let new_conns = shared.concurrency.on_rate_limit();
                        let wait = retry_after.unwrap_or_else(|| {
                            let attempt = shared.server_attempts.fetch_add(1, Ordering::AcqRel) + 1;
                            shared.policy.backoff_for_attempt(attempt)
                        });
                        emit(
                            shared.events.as_ref(),
                            DownloadEvent::RateLimitScaledDown {
                                new_connections: new_conns,
                                retry_after_ms: wait.as_millis() as u64,
                            },
                        );
                        if sleep_or_cancel(wait, &shared.abort_token).await {
                            break;
                        }
                    }
                    ErrorClass::ServerTemporary(retry_after) => {
                        let attempt = shared.server_attempts.fetch_add(1, Ordering::AcqRel) + 1;
                        if attempt > shared.policy.max_server_retries {
                            shared.set_terminal(TerminalStop::Fatal(VortexError::ServerTemporary {
                                status: 503,
                                message: fault.message,
                            }));
                            break;
                        }
                        let wait = retry_after.unwrap_or_else(|| shared.policy.backoff_for_attempt(attempt));
                        if sleep_or_cancel(wait, &shared.abort_token).await {
                            break;
                        }
                    }
                    ErrorClass::TransientBody => {
                        let attempt = shared.server_attempts.fetch_add(1, Ordering::AcqRel) + 1;
                        if attempt > shared.policy.max_server_retries {
                            shared.set_terminal(TerminalStop::Fatal(VortexError::Network(format!(
                                "response body could not be decoded after {attempt} attempts: {}",
                                fault.message
                            ))));
                            break;
                        }
                        let wait = shared.policy.backoff_for_attempt(attempt);
                        if sleep_or_cancel(wait, &shared.abort_token).await {
                            break;
                        }
                    }
                    ErrorClass::TransientNetwork => {
                        if !handle_transient_backoff(&shared, &fault.message).await {
                            break;
                        }
                    }
                }
            }
        }
    }
}

async fn handle_transient_backoff(shared: &SharedTransfer, reason: &str) -> bool {
    {
        let mut outage = shared.network_outage_since.lock().expect("outage mutex");
        let start = *outage.get_or_insert_with(Instant::now);
        if let Some(max_wait) = shared.policy.max_network_wait {
            if start.elapsed() >= max_wait {
                shared.set_terminal(TerminalStop::Fatal(VortexError::Network(reason.to_string())));
                return false;
            }
        }
    }
    shared.in_outage.store(true, Ordering::Release);
    let attempt = shared.network_attempts.fetch_add(1, Ordering::AcqRel) + 1;
    let backoff = shared.policy.backoff_for_attempt(attempt);
    emit(
        shared.events.as_ref(),
        DownloadEvent::StateChanged(DownloadState::WaitingForNetwork {
            reason: reason.to_string(),
            retry_in_ms: backoff.as_millis() as u64,
            attempt,
        }),
    );
    !sleep_or_cancel_or_wakeup(backoff, &shared.abort_token, shared.network_wakeup.as_ref()).await
}

struct LiveTransferGuard<'a>(&'a AtomicUsize);

impl<'a> LiveTransferGuard<'a> {
    fn enter(counter: &'a AtomicUsize) -> Self {
        counter.fetch_add(1, Ordering::Relaxed);
        Self(counter)
    }
}

impl Drop for LiveTransferGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn fetch_segment(
    shared: &SharedTransfer,
    worker_id: usize,
    url: &str,
    seg: &Segment,
    pos: u64,
    end: u64,
) -> Result<(), AttemptFault> {
    let client = &shared.worker_clients[worker_id % shared.worker_clients.len()];
    let resp = client
        .get(url)
        .headers(shared.headers.clone())
        .header(RANGE, format!("bytes={pos}-{}", end - 1))
        .send()
        .await
        .map_err(|e| AttemptFault {
            class: classify_reqwest_error(&e),
            message: e.to_string(),
        })?;

    let status = resp.status();
    if status != StatusCode::PARTIAL_CONTENT {
        if status == StatusCode::OK {
            return Err(AttemptFault {
                class: ErrorClass::RangeNotSupported,
                message: "server ignored Range header and returned 200 OK".into(),
            });
        }
        let retry_after = header_str(resp.headers(), RETRY_AFTER);
        return Err(AttemptFault {
            class: classify_http_status(status, retry_after.as_deref()),
            message: format!("unexpected HTTP status {status} for byte range"),
        });
    }

    let content_range = header_str(resp.headers(), CONTENT_RANGE).unwrap_or_default();
    if !valid_content_range(&content_range, pos, end, shared.total_bytes) {
        return Err(AttemptFault {
            class: ErrorClass::RangeNotSupported,
            message: format!("invalid Content-Range '{content_range}' for bytes={pos}-{}", end - 1),
        });
    }

    if let Some(encoding) = foreign_content_encoding(resp.headers()) {
        return Err(AttemptFault {
            class: ErrorClass::TransientBody,
            message: format!(
                "server ignored Accept-Encoding: identity and returned Content-Encoding '{encoding}' \
                 for a byte-range request"
            ),
        });
    }

    let _live = LiveTransferGuard::enter(&shared.active_transfers);
    let mut body = resp.bytes_stream();
    let mut window_start = Instant::now();
    let mut window_bytes: u64 = 0;

    loop {
        let next_chunk = tokio::select! {
            _ = shared.abort_token.cancelled() => return Ok(()),
            res = tokio::time::timeout(shared.policy.read_timeout, body.next()) => res,
        };

        let chunk = match next_chunk {
            Ok(Some(Ok(bytes))) => bytes,
            Ok(Some(Err(e))) => {
                return Err(AttemptFault {
                    class: classify_reqwest_error(&e),
                    message: e.to_string(),
                });
            }
            Ok(None) => break,
            Err(_) => {
                return Err(AttemptFault {
                    class: ErrorClass::TransientNetwork,
                    message: "stream read timed out".into(),
                });
            }
        };

        shared.limiter.acquire(chunk.len()).await;

        match seg.write(&shared.file, &chunk) {
            Ok((written, keep_going)) => {
                if written > 0 {
                    shared.mark_progress();
                    window_bytes += written as u64;
                }
                if !keep_going {
                    break;
                }
            }
            Err(io_err) => {
                return Err(AttemptFault {
                    class: classify_io_error(&io_err),
                    message: io_err.to_string(),
                });
            }
        }

        // Low-speed stall watchdog (disabled if user speed limit is lower than threshold).
        let min_bps = shared.policy.min_speed_bps;
        let user_cap = shared.limiter.limit_bps();
        let watchdog_active = min_bps > 0 && (user_cap == 0 || user_cap > min_bps);
        if watchdog_active && window_start.elapsed() >= shared.policy.stall_window {
            let elapsed_secs = window_start.elapsed().as_secs_f64().max(0.001);
            let current_bps = window_bytes as f64 / elapsed_secs;
            if current_bps < min_bps as f64 {
                return Err(AttemptFault {
                    class: ErrorClass::TransientNetwork,
                    message: format!("connection stalled ({current_bps:.0} B/s < {min_bps} B/s)"),
                });
            }
            window_start = Instant::now();
            window_bytes = 0;
        }
    }

    Ok(())
}

async fn probe_once(
    client: &Client,
    url: &str,
    headers: &HeaderMap,
) -> Result<RemoteFile, AttemptFault> {
    let head_resp = client
        .head(url)
        .headers(headers.clone())
        .send()
        .await
        .map_err(|e| AttemptFault {
            class: classify_reqwest_error(&e),
            message: e.to_string(),
        })?;

    let head_status = head_resp.status();
    if head_status.is_success() {
        if let Some(encoding) = foreign_content_encoding(head_resp.headers()) {
            return Err(AttemptFault {
                class: ErrorClass::TransientBody,
                message: format!(
                    "server ignored Accept-Encoding: identity and returned Content-Encoding '{encoding}'; \
                     reported size would not match the file on disk"
                ),
            });
        }
        let final_url = head_resp.url().to_string();
        let size_opt = parse_content_length(head_resp.headers());
        let accept_ranges = header_str(head_resp.headers(), ACCEPT_RANGES);
        let etag = header_str(head_resp.headers(), ETAG);
        let last_modified = header_str(head_resp.headers(), LAST_MODIFIED);
        let content_type = header_str(head_resp.headers(), CONTENT_TYPE);
        let filename = parse_content_disposition_filename(head_resp.headers())
            .or_else(|| filename_from_url(&final_url));

        let explicitly_bytes = accept_ranges
            .as_deref()
            .is_some_and(|v| v.eq_ignore_ascii_case("bytes"));
        let explicitly_none = accept_ranges
            .as_deref()
            .is_some_and(|v| v.eq_ignore_ascii_case("none"));

        if let Some(size) = size_opt {
            if explicitly_bytes || explicitly_none {
                return Ok(RemoteFile {
                    final_url,
                    identity: FileIdentity {
                        size,
                        etag,
                        last_modified,
                    },
                    size_known: true,
                    resumable: explicitly_bytes,
                    filename,
                    content_type,
                });
            }
        }
    } else if !matches!(
        head_status,
        StatusCode::METHOD_NOT_ALLOWED
            | StatusCode::NOT_IMPLEMENTED
            | StatusCode::FORBIDDEN
            | StatusCode::BAD_REQUEST
    ) {
        let retry_after = header_str(head_resp.headers(), RETRY_AFTER);
        return Err(AttemptFault {
            class: classify_http_status(head_status, retry_after.as_deref()),
            message: format!("HEAD returned HTTP {head_status}"),
        });
    }

    // Fallback probe with `GET Range: bytes=0-0` (handles servers blocking HEAD or omitting Accept-Ranges).
    let get_resp = client
        .get(url)
        .headers(headers.clone())
        .header(RANGE, "bytes=0-0")
        .send()
        .await
        .map_err(|e| AttemptFault {
            class: classify_reqwest_error(&e),
            message: e.to_string(),
        })?;

    let status = get_resp.status();
    if status == StatusCode::PARTIAL_CONTENT {
        if let Some(encoding) = foreign_content_encoding(get_resp.headers()) {
            return Err(AttemptFault {
                class: ErrorClass::TransientBody,
                message: format!(
                    "server ignored Accept-Encoding: identity and returned Content-Encoding '{encoding}' \
                     for a probe request"
                ),
            });
        }
        let final_url = get_resp.url().to_string();
        let total = header_str(get_resp.headers(), CONTENT_RANGE)
            .and_then(|cr| parse_content_range_total(&cr))
            .or_else(|| parse_content_length(get_resp.headers()));
        return Ok(RemoteFile {
            final_url: final_url.clone(),
            identity: FileIdentity {
                size: total.unwrap_or(0),
                etag: header_str(get_resp.headers(), ETAG),
                last_modified: header_str(get_resp.headers(), LAST_MODIFIED),
            },
            size_known: total.is_some(),
            resumable: true,
            filename: parse_content_disposition_filename(get_resp.headers())
                .or_else(|| filename_from_url(&final_url)),
            content_type: header_str(get_resp.headers(), CONTENT_TYPE),
        });
    }

    if status.is_success() {
        if let Some(encoding) = foreign_content_encoding(get_resp.headers()) {
            return Err(AttemptFault {
                class: ErrorClass::TransientBody,
                message: format!(
                    "server ignored Accept-Encoding: identity and returned Content-Encoding '{encoding}' \
                     for a probe request"
                ),
            });
        }
        let final_url = get_resp.url().to_string();
        let len = parse_content_length(get_resp.headers());
        return Ok(RemoteFile {
            final_url: final_url.clone(),
            identity: FileIdentity {
                size: len.unwrap_or(0),
                etag: header_str(get_resp.headers(), ETAG),
                last_modified: header_str(get_resp.headers(), LAST_MODIFIED),
            },
            size_known: len.is_some(),
            resumable: false,
            filename: parse_content_disposition_filename(get_resp.headers())
                .or_else(|| filename_from_url(&final_url)),
            content_type: header_str(get_resp.headers(), CONTENT_TYPE),
        });
    }

    let retry_after = header_str(get_resp.headers(), RETRY_AFTER);
    Err(AttemptFault {
        class: classify_http_status(status, retry_after.as_deref()),
        message: format!("GET probe returned HTTP {status}"),
    })
}

async fn sleep_or_cancel(dur: Duration, cancel: &CancellationToken) -> bool {
    tokio::select! {
        _ = cancel.cancelled() => true,
        _ = tokio::time::sleep(dur) => false,
    }
}

async fn sleep_or_cancel_or_wakeup(
    dur: Duration,
    cancel: &CancellationToken,
    wakeup: Option<&Arc<Notify>>,
) -> bool {
    match wakeup {
        Some(notify) => {
            tokio::select! {
                _ = cancel.cancelled() => true,
                _ = notify.notified() => false,
                _ = tokio::time::sleep(dur) => false,
            }
        }
        None => sleep_or_cancel(dur, cancel).await,
    }
}

fn emit(sender: Option<&broadcast::Sender<DownloadEvent>>, ev: DownloadEvent) {
    if let Some(tx) = sender {
        let _ = tx.send(ev);
    }
}

fn header_str(headers: &HeaderMap, name: reqwest::header::HeaderName) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Returns the response `Content-Encoding` when it is something other than `identity`.
/// Such a response cannot be written at byte offsets safely, so the transfer must abort.
fn foreign_content_encoding(headers: &HeaderMap) -> Option<String> {
    header_str(headers, CONTENT_ENCODING).and_then(|enc| {
        let lowered = enc.trim().to_ascii_lowercase();
        if lowered.is_empty() || lowered == "identity" {
            None
        } else {
            Some(enc)
        }
    })
}

fn parse_content_length(headers: &HeaderMap) -> Option<u64> {
    header_str(headers, CONTENT_LENGTH).and_then(|v| v.parse::<u64>().ok())
}

fn parse_content_range_total(value: &str) -> Option<u64> {
    let (_, total_str) = value.split_once('/')?;
    let trimmed = total_str.trim();
    if trimmed == "*" {
        None
    } else {
        trimmed.parse::<u64>().ok()
    }
}

fn valid_content_range(value: &str, start: u64, end: u64, expected_total: u64) -> bool {
    let Some(expected_last) = end.checked_sub(1) else {
        return false;
    };
    let Some((unit, rest)) = value.trim().split_once(' ') else {
        return false;
    };
    if !unit.eq_ignore_ascii_case("bytes") {
        return false;
    }
    let Some((range_part, total_part)) = rest.trim().split_once('/') else {
        return false;
    };
    let Some((s_str, e_str)) = range_part.split_once('-') else {
        return false;
    };
    let (Ok(resp_start), Ok(resp_last)) = (s_str.trim().parse::<u64>(), e_str.trim().parse::<u64>())
    else {
        return false;
    };
    if resp_start != start || resp_last < start || resp_last > expected_last {
        return false;
    }
    if let Ok(total_hdr) = total_part.trim().parse::<u64>() {
        if expected_total > 0 && total_hdr != expected_total {
            return false;
        }
    }
    true
}

fn sanitize_header_basename(raw: &str) -> Option<String> {
    let basename = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw)
        .trim_matches(['"', '\'', ' ']);
    if basename.is_empty() {
        None
    } else {
        Some(basename.to_string())
    }
}

fn parse_content_disposition_filename(headers: &HeaderMap) -> Option<String> {
    let raw = header_str(headers, CONTENT_DISPOSITION)?;
    let mut fallback: Option<String> = None;

    for part in raw.split(';').map(str::trim) {
        let Some((key, val)) = part.split_once('=') else {
            continue;
        };
        let key_lower = key.trim().to_ascii_lowercase();
        let val = val.trim();

        if key_lower == "filename*" {
            let unquoted = val.trim_matches(['"', '\'']);
            // RFC 5987 format: charset'lang'percent-encoded-value
            if let Some((_, rest)) = unquoted.split_once('\'') {
                let encoded = rest
                    .split_once('\'')
                    .map(|(_, v)| v)
                    .unwrap_or(rest);
                let decoded = percent_encoding::percent_decode_str(encoded)
                    .decode_utf8_lossy()
                    .into_owned();
                if let Some(clean) = sanitize_header_basename(&decoded) {
                    return Some(clean);
                }
            } else {
                let decoded = percent_encoding::percent_decode_str(unquoted)
                    .decode_utf8_lossy()
                    .into_owned();
                if let Some(clean) = sanitize_header_basename(&decoded) {
                    return Some(clean);
                }
            }
        } else if key_lower == "filename" && fallback.is_none() {
            let unquoted = val
                .trim_matches(['"', '\''])
                .replace("\\\"", "\"");
            let decoded = percent_encoding::percent_decode_str(&unquoted)
                .decode_utf8_lossy()
                .into_owned();
            fallback = sanitize_header_basename(&decoded);
        }
    }
    fallback
}

fn filename_from_url(raw_url: &str) -> Option<String> {
    let parsed = url::Url::parse(raw_url).ok()?;
    let seg = parsed.path_segments()?.next_back()?.trim();
    if seg.is_empty() {
        None
    } else {
        let decoded = percent_encoding::percent_decode_str(seg)
            .decode_utf8_lossy()
            .into_owned();
        sanitize_header_basename(&decoded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_content_range_headers() {
        assert!(valid_content_range("bytes 0-99/1000", 0, 100, 1000));
        assert!(valid_content_range("bytes 50-99/1000", 50, 100, 1000));
        assert!(!valid_content_range("bytes 0-99/999", 0, 100, 1000));
        assert!(!valid_content_range("bytes 10-99/1000", 0, 100, 1000));
    }

    #[test]
    fn parses_rfc5987_utf8_and_case_insensitive_content_disposition() {
        let mut h1 = HeaderMap::new();
        h1.insert(
            CONTENT_DISPOSITION,
            HeaderValue::from_static(
                "attachment; FILENAME=\"fallback.bin\"; filename*=UTF-8''B%C3%A0i%20t%E1%BA%ADp.pdf",
            ),
        );
        assert_eq!(
            parse_content_disposition_filename(&h1).as_deref(),
            Some("Bài tập.pdf")
        );

        let mut h2 = HeaderMap::new();
        h2.insert(
            CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment; FILENAME=\"../../evil/Report 2026.zip\""),
        );
        assert_eq!(
            parse_content_disposition_filename(&h2).as_deref(),
            Some("Report 2026.zip")
        );
    }

    #[test]
    fn decodes_percent_encoded_url_filename() {
        assert_eq!(
            filename_from_url("https://example.com/files/B%C3%A0i%20t%E1%BA%ADp%201.pdf?dl=1")
                .as_deref(),
            Some("Bài tập 1.pdf")
        );
    }
}
