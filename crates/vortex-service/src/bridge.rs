use crate::manager::{DownloadManager, ServiceError};
use crate::models::{
    AddDownloadInput, AddVideoDownloadInput, BridgeStatus, CapturedMediaBatch, CapturedMediaItem,
    ManagerEvent, RefreshUrlInput, TaskRecord,
};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Request, State};
use axum::http::{header, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch};
use axum::{Json, Router};
use serde_json::json;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tower_http::cors::{AllowOrigin, CorsLayer};

pub struct BridgeHandle {
    pub local_addr: SocketAddr,
    pub join_handle: JoinHandle<()>,
}

/// Validates that an incoming `Origin` header belongs to a browser extension, Tauri WebView,
/// or local loopback development server—blocking arbitrary public websites from hitting the local bridge.
pub fn is_allowed_bridge_origin(origin: &str) -> bool {
    let trimmed = origin.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("chrome-extension://")
        || lower.starts_with("moz-extension://")
        || lower.starts_with("edge-extension://")
        || lower.starts_with("safari-web-extension://")
        || lower.starts_with("tauri://")
    {
        return true;
    }
    if let Ok(parsed) = reqwest::Url::parse(trimmed) {
        if matches!(parsed.scheme(), "http" | "https") {
            if let Some(host) = parsed.host_str() {
                return matches!(
                    host.to_ascii_lowercase().as_str(),
                    "localhost" | "127.0.0.1" | "[::1]" | "tauri.localhost"
                );
            }
        }
    }
    false
}

async fn origin_guard(req: Request, next: Next) -> Response {
    if let Some(origin_val) = req.headers().get(header::ORIGIN) {
        let allowed = origin_val
            .to_str()
            .is_ok_and(is_allowed_bridge_origin);
        if !allowed {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "origin not allowed on local VortexDL bridge" })),
            )
                .into_response();
        }
    }
    next.run(req).await
}

/// Starts the Local HTTP + WebSocket Bridge bound strictly to `127.0.0.1:<port>`.
pub async fn start_bridge(
    manager: Arc<DownloadManager>,
    port: u16,
    shutdown: CancellationToken,
) -> Result<BridgeHandle, ServiceError> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let local_addr = listener.local_addr()?;
    manager.set_bridge_status(true, local_addr.port());
    manager.spawn_scheduler(shutdown.clone());

    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin, _| {
            origin.to_str().is_ok_and(is_allowed_bridge_origin)
        }))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([header::CONTENT_TYPE, header::AUTHORIZATION]);

    let app = Router::new()
        .route("/api/v1/health", get(health_handler))
        .route(
            "/api/v1/downloads",
            get(list_downloads_handler).post(add_download_handler),
        )
        .route("/api/v1/downloads/{id}/url", patch(refresh_url_handler))
        .route("/api/v1/downloads/{id}/schedule", patch(schedule_handler))
        .route("/api/v1/grab", axum::routing::post(grab_handler))
        .route(
            "/api/v1/media/captured",
            get(list_media_handler).post(record_media_handler),
        )
        .route(
            "/api/v1/video/download",
            axum::routing::post(add_video_handler),
        )
        .route(
            "/api/v1/video/inspect",
            axum::routing::post(inspect_video_handler),
        )
        .route(
            "/api/v1/video/playlist",
            axum::routing::post(inspect_playlist_handler),
        )
        .route("/api/v1/video/tools", get(video_tools_handler))
        .route("/api/v1/events", get(ws_events_handler))
        .layer(middleware::from_fn(origin_guard))
        .layer(cors)
        .with_state(manager.clone());

    let mgr_exit = manager.clone();
    let handle = tokio::spawn(async move {
        let server = axum::serve(listener, app).with_graceful_shutdown(async move {
            shutdown.cancelled().await;
        });
        if let Err(err) = server.await {
            tracing::error!("local bridge stopped with error: {err}");
        }
        mgr_exit.set_bridge_status(false, local_addr.port());
    });

    Ok(BridgeHandle {
        local_addr,
        join_handle: handle,
    })
}

async fn health_handler(State(mgr): State<Arc<DownloadManager>>) -> Json<BridgeStatus> {
    Json(mgr.bridge_status())
}

async fn list_downloads_handler(State(mgr): State<Arc<DownloadManager>>) -> Json<Vec<TaskRecord>> {
    Json(mgr.list_tasks())
}

async fn add_download_handler(
    State(mgr): State<Arc<DownloadManager>>,
    Json(input): Json<AddDownloadInput>,
) -> impl IntoResponse {
    if !input.auto_start && !input.create_paused && input.scheduled_at.is_none() {
        mgr.emit_event(ManagerEvent::IncomingBridgePrompt { input });
        return (StatusCode::ACCEPTED, Json(json!({ "status": "prompted" }))).into_response();
    }

    match mgr.add_download(input).await {
        Ok(task) => (StatusCode::CREATED, Json(task)).into_response(),
        Err(err) => map_service_error(err).into_response(),
    }
}

#[derive(serde::Deserialize)]
struct VideoInspectInput {
    url: String,
    #[serde(default)]
    headers: std::collections::HashMap<String, String>,
}

async fn add_video_handler(
    State(mgr): State<Arc<DownloadManager>>,
    Json(input): Json<AddVideoDownloadInput>,
) -> impl IntoResponse {
    match mgr.add_video_download(input).await {
        Ok(task) => (StatusCode::CREATED, Json(task)).into_response(),
        Err(err) => map_service_error(err).into_response(),
    }
}

async fn inspect_video_handler(
    State(mgr): State<Arc<DownloadManager>>,
    Json(input): Json<VideoInspectInput>,
) -> impl IntoResponse {
    match mgr.inspect_video_url(&input.url, &input.headers).await {
        Ok(info) => Json(info).into_response(),
        Err(err) => map_service_error(err).into_response(),
    }
}

#[derive(serde::Deserialize)]
struct PlaylistInspectInput {
    url: String,
    #[serde(default)]
    headers: std::collections::HashMap<String, String>,
    #[serde(default = "default_playlist_limit")]
    limit: usize,
}

fn default_playlist_limit() -> usize {
    100
}

async fn inspect_playlist_handler(
    State(mgr): State<Arc<DownloadManager>>,
    Json(input): Json<PlaylistInspectInput>,
) -> impl IntoResponse {
    match mgr
        .inspect_playlist_url(&input.url, &input.headers, input.limit)
        .await
    {
        Ok(info) => Json(info).into_response(),
        Err(err) => map_service_error(err).into_response(),
    }
}

async fn video_tools_handler(
    State(mgr): State<Arc<DownloadManager>>,
) -> Json<crate::video::VideoToolStatus> {
    Json(mgr.get_video_tool_status())
}

async fn refresh_url_handler(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
    Json(input): Json<RefreshUrlInput>,
) -> impl IntoResponse {
    match mgr.refresh_url(&id, input).await {
        Ok(task) => (StatusCode::OK, Json(task)).into_response(),
        Err(err) => map_service_error(err).into_response(),
    }
}

#[derive(serde::Deserialize)]
struct ScheduleInput {
    scheduled_at: Option<chrono::DateTime<chrono::Utc>>,
}

async fn schedule_handler(
    State(mgr): State<Arc<DownloadManager>>,
    Path(id): Path<String>,
    Json(input): Json<ScheduleInput>,
) -> impl IntoResponse {
    match mgr.schedule_task(&id, input.scheduled_at).await {
        Ok(task) => Json(task).into_response(),
        Err(err) => map_service_error(err).into_response(),
    }
}

#[derive(serde::Deserialize)]
struct GrabInput {
    url: String,
    #[serde(default)]
    filters: Vec<String>,
    #[serde(default = "default_grab_limit")]
    limit: usize,
}
fn default_grab_limit() -> usize {
    100
}

async fn grab_handler(
    State(mgr): State<Arc<DownloadManager>>,
    Json(input): Json<GrabInput>,
) -> impl IntoResponse {
    match mgr
        .scan_site_links(&input.url, input.filters, input.limit)
        .await
    {
        Ok(links) => Json(links).into_response(),
        Err(err) => map_service_error(err).into_response(),
    }
}

async fn list_media_handler(
    State(mgr): State<Arc<DownloadManager>>,
) -> Json<Vec<CapturedMediaItem>> {
    Json(mgr.list_captured_media())
}

async fn record_media_handler(
    State(mgr): State<Arc<DownloadManager>>,
    Json(batch): Json<CapturedMediaBatch>,
) -> StatusCode {
    mgr.record_captured_media_batch(batch);
    StatusCode::NO_CONTENT
}

async fn ws_events_handler(
    ws: WebSocketUpgrade,
    State(mgr): State<Arc<DownloadManager>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, mgr))
}

async fn handle_ws(mut socket: WebSocket, mgr: Arc<DownloadManager>) {
    let mut rx = mgr.subscribe();
    while let Ok(ev) = rx.recv().await {
        if let Ok(text) = serde_json::to_string(&ev) {
            if socket.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    }
}

fn map_service_error(err: ServiceError) -> (StatusCode, Json<serde_json::Value>) {
    let status = match &err {
        ServiceError::NotFound(_) => StatusCode::NOT_FOUND,
        ServiceError::InvalidInput(_) => StatusCode::BAD_REQUEST,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(json!({ "error": err.to_string() })))
}
