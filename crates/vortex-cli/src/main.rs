use anyhow::Result;
use clap::{Parser, Subcommand};
use reqwest::header::HeaderMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use vortex_core::{
    detect_protocol, CategoryRules, DownloadEvent, DownloadOutcome, DownloadRequest,
    DownloadState, HttpClientConfig, HttpEngine, ResiliencePolicy, SpeedLimiter,
};
use vortex_service::{spawn_network_monitor, start_bridge, DownloadManager};

#[derive(Parser)]
#[command(name = "vortex", version, about = "VortexDL — Resilient multi-connection download CLI")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Inspect remote URL metadata (size, filename, resumability, category, protocol).
    Inspect {
        /// Target HTTP/HTTPS URL to probe.
        url: String,
    },
    /// Download a file with automatic network-drop recovery and dynamic segmentation.
    Download {
        /// Target HTTP/HTTPS URL.
        url: String,
        /// Output file path.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Number of parallel connections (1-64).
        #[arg(short, long, default_value_t = 8)]
        connections: usize,
        /// Bandwidth limit in KiB/s (0 = unlimited).
        #[arg(long, default_value_t = 0)]
        limit_kbps: u64,
        /// Ignore any existing `.part` / `.vortex.json` checkpoint and restart from 0.
        #[arg(long)]
        restart: bool,
        /// Compute and display SHA-256 checksum on completion.
        #[arg(long)]
        sha256: bool,
    },
    /// Run headless DownloadManager + SQLite WAL + Local HTTP/WS Bridge for browser extensions.
    Daemon {
        /// Local loopback port for browser bridge.
        #[arg(short, long, default_value_t = 17171)]
        port: u16,
        /// Path to SQLite database file.
        #[arg(long, default_value = "./vortexdl.db")]
        db: PathBuf,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let engine = HttpEngine::new(HttpClientConfig::default(), ResiliencePolicy::default())?;
    let cancel = CancellationToken::new();

    match cli.command {
        Commands::Inspect { url } => {
            let remote = engine.probe(&url, &HeaderMap::new(), &cancel, None).await?;
            let category = CategoryRules::classify(
                remote.filename.as_deref(),
                &remote.final_url,
                remote.content_type.as_deref(),
            );
            let protocol = detect_protocol(&remote.final_url, remote.content_type.as_deref());
            println!("URL:          {}", remote.final_url);
            println!("Filename:     {}", remote.filename.as_deref().unwrap_or("(unknown)"));
            println!(
                "Size:         {}",
                if remote.size_known {
                    format!("{} bytes", remote.identity.size)
                } else {
                    "unknown".to_string()
                }
            );
            println!("Resumable:    {}", remote.resumable);
            println!("Content-Type: {}", remote.content_type.as_deref().unwrap_or("(none)"));
            println!("Category:     {category:?}");
            println!("Protocol:     {protocol:?}");
            if let Some(etag) = remote.identity.etag {
                println!("ETag:         {etag}");
            }
        }
        Commands::Download {
            url,
            output,
            connections,
            limit_kbps,
            restart,
            sha256,
        } => {
            let dest = match output {
                Some(p) => p,
                None => {
                    let remote = engine.probe(&url, &HeaderMap::new(), &cancel, None).await?;
                    PathBuf::from(remote.filename.unwrap_or_else(|| "download.bin".to_string()))
                }
            };

            let mut req = DownloadRequest::new(url, &dest);
            req.connections = connections;
            req.restart = restart;
            req.verify_sha256 = sha256;

            let limiter = Arc::new(SpeedLimiter::new(limit_kbps.saturating_mul(1024)));
            let (tx, mut rx) = broadcast::channel(256);

            let cancel_sig = cancel.clone();
            tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_ok() {
                    eprintln!("\nPausing cleanly and saving checkpoint...");
                    cancel_sig.cancel();
                }
            });

            let printer = tokio::spawn(async move {
                while let Ok(ev) = rx.recv().await {
                    match ev {
                        DownloadEvent::StateChanged(DownloadState::WaitingForNetwork {
                            reason,
                            retry_in_ms,
                            attempt,
                        }) => {
                            eprintln!(
                                "[WaitingForNetwork] attempt #{attempt}, retrying in {retry_in_ms}ms ({reason})"
                            );
                        }
                        DownloadEvent::StateChanged(DownloadState::NeedsRefresh { status, reason }) => {
                            eprintln!(
                                "[NeedsRefresh] HTTP {status}: {reason}. Provide a fresh URL and re-run without --restart to resume."
                            );
                        }
                        DownloadEvent::ResumedFromCheckpoint {
                            already_downloaded,
                            total_bytes,
                            url_changed,
                        } => {
                            eprintln!(
                                "[Resume] {already_downloaded}/{total_bytes} bytes restored (url_changed={url_changed})"
                            );
                        }
                        DownloadEvent::Progress(p) => {
                            let pct = if p.total_bytes > 0 {
                                (p.downloaded_bytes as f64 / p.total_bytes as f64) * 100.0
                            } else {
                                0.0
                            };
                            let kb_s = p.speed_bps as f64 / 1024.0;
                            eprint!(
                                "\r[{pct:5.1}%] {}/{} bytes | {kb_s:7.1} KiB/s | conns: {}/{}   ",
                                p.downloaded_bytes,
                                p.total_bytes,
                                p.active_connections,
                                p.target_connections
                            );
                        }
                        _ => {}
                    }
                }
            });

            let outcome = engine.download(&req, limiter, cancel, Some(tx)).await?;
            let _ = printer.await;
            eprintln!();

            match outcome {
                DownloadOutcome::Completed {
                    total_bytes,
                    sha256,
                    elapsed,
                } => {
                    println!(
                        "Completed: {} ({total_bytes} bytes in {:.2}s)",
                        dest.display(),
                        elapsed.as_secs_f64()
                    );
                    if let Some(hash) = sha256 {
                        println!("SHA-256:   {hash}");
                    }
                }
                DownloadOutcome::Paused {
                    downloaded_bytes,
                    total_bytes,
                } => {
                    println!(
                        "Paused safely: {downloaded_bytes}/{total_bytes} bytes saved to {}.part",
                        dest.display()
                    );
                }
                DownloadOutcome::NeedsRefresh {
                    status,
                    downloaded_bytes,
                    total_bytes,
                    reason,
                } => {
                    println!(
                        "NeedsRefresh (HTTP {status}): {reason}\nSaved {downloaded_bytes}/{total_bytes} bytes. Re-run with a refreshed URL to continue."
                    );
                }
            }
        }
        Commands::Daemon { port, db } => {
            let manager = DownloadManager::open(
                &db,
                HttpClientConfig::default(),
                ResiliencePolicy::default(),
            )?;
            manager.resume_interrupted_on_startup().await;
            let shutdown = CancellationToken::new();
            spawn_network_monitor(manager.clone(), shutdown.clone());
            let bridge = start_bridge(manager, port, shutdown.clone()).await?;
            println!(
                "VortexDL daemon listening on http://{} (DB: {})",
                bridge.local_addr,
                db.display()
            );
            println!("Press Ctrl+C to pause active transfers cleanly and exit.");
            let _ = tokio::signal::ctrl_c().await;
            shutdown.cancel();
            let _ = bridge.join_handle.await;
        }
    }

    Ok(())
}
