export type Category =
  | "video"
  | "audio"
  | "archive"
  | "document"
  | "program"
  | "image"
  | "torrent"
  | "other";

export type ProtocolKind =
  | "http"
  | "hls"
  | "dash"
  | "media_page"
  | "bit_torrent"
  | "ftp";

export type DownloadState =
  | { state: "queued" }
  | { state: "probing" }
  | { state: "downloading" }
  | { state: "waiting_for_network"; reason: string; retry_in_ms: number; attempt: number }
  | { state: "needs_refresh"; status: number; reason: string }
  | { state: "paused" }
  | { state: "verifying" }
  | { state: "completed" }
  | { state: "failed"; reason: string };

export interface SegmentSnapshot {
  start: number;
  pos: number;
  end: number;
}

export interface ProgressSnapshot {
  total_bytes: number;
  downloaded_bytes: number;
  speed_bps: number;
  active_connections: number;
  target_connections: number;
  resumable: boolean;
  segments: SegmentSnapshot[];
}

export type TaskKind = "http" | "video";

export interface VideoSourceMeta {
  title: string;
  thumbnail: string | null;
  duration_secs: number | null;
  format_id: string;
  webpage_url: string;
  output_template?: string | null;
  subtitles?: boolean;
  audio_only_mp3?: boolean;
}

export interface PlaylistEntry {
  id: string;
  title: string;
  url: string;
  duration_secs: number | null;
  thumbnail: string | null;
}

export interface PlaylistInfo {
  title: string;
  webpage_url: string;
  extractor: string | null;
  entries: PlaylistEntry[];
}

export interface VideoFormat {
  format_id: string;
  ext: string;
  resolution: string | null;
  width: number | null;
  height: number | null;
  fps: number | null;
  filesize: number | null;
  vcodec: string | null;
  acodec: string | null;
  format_note: string | null;
  tbr: number | null;
  is_best: boolean;
}

export interface VideoInfo {
  title: string;
  thumbnail: string | null;
  duration_secs: number | null;
  webpage_url: string;
  extractor: string | null;
  formats: VideoFormat[];
}

export interface VideoToolStatus {
  ytdlp_path: string | null;
  ffmpeg_path: string | null;
  ready: boolean;
}

export interface VideoToolsProgress {
  downloaded: number;
  total: number;
  stage: string;
}

export interface AddVideoDownloadInput {
  url: string;
  format_id?: string;
  headers?: Record<string, string>;
  auto_start?: boolean;
  source_meta?: VideoSourceMeta;
  dest_path?: string;
  verify_sha256?: boolean;
  expected_sha256?: string;
  subtitles?: boolean;
  audio_only_mp3?: boolean;
}

export interface TaskRecord {
  kind: TaskKind;
  source_meta: VideoSourceMeta | null;
  id: string;
  url: string;
  final_url: string;
  dest_path: string;
  filename: string;
  category: Category;
  protocol: ProtocolKind;
  state: DownloadState;
  total_bytes: number;
  downloaded_bytes: number;
  speed_bps: number;
  active_connections: number;
  target_connections: number;
  resumable: boolean;
  etag: string | null;
  last_modified: string | null;
  headers: Record<string, string>;
  mirrors: string[];
  connections: number;
  verify_sha256: boolean;
  sha256: string | null;
  expected_sha256: string | null;
  hash_verified: boolean;
  scheduled_at: string | null;
  extracted_path: string | null;
  extract_error: string | null;
  error_message: string | null;
  segments: SegmentSnapshot[];
  created_at: string;
  updated_at: string;
}

export type PostAction = "none" | "shutdown" | "sleep" | "hibernate";

export interface AppSettings {
  ytdlp_path: string;
  ffmpeg_path: string;
  video_format: string;
  download_dir: string;
  default_connections: number;
  max_concurrent_downloads: number;
  global_speed_limit_kbps: number;
  categorize_subfolders: boolean;
  close_to_tray: boolean;
  auto_resume_on_startup: boolean;
  bridge_port: number;
  post_action: PostAction;
  post_action_delay_secs: number;
  clipboard_monitor: boolean;
  auto_extract: boolean;
  notify_on_complete: boolean;
  proxy_url: string;
}

export interface AddDownloadInput {
  url: string;
  filename?: string;
  dest_path?: string;
  headers?: Record<string, string>;
  mirrors?: string[];
  connections?: number;
  verify_sha256?: boolean;
  expected_sha256?: string;
  auto_start: boolean;
  create_paused?: boolean;
  scheduled_at?: string | null;
}

export interface InspectResult {
  final_url: string;
  filename: string;
  size_bytes: number;
  size_known: boolean;
  resumable: boolean;
  content_type: string | null;
  category: Category;
  protocol: ProtocolKind;
  etag: string | null;
  suggested_dest: string;
}

export interface BridgeStatus {
  version: string;
  status: string;
  port: number;
  active_tasks: number;
  needs_refresh_count: number;
}

export interface CapturedMediaItem {
  id: string;
  tab_id: number | null;
  page_url: string | null;
  page_title: string | null;
  url: string;
  mime: string;
  headers: Record<string, string>;
  detected_at: number | null;
}

export type ManagerEvent =
  | { type: "task_added"; task: TaskRecord }
  | { type: "task_updated"; task: TaskRecord }
  | { type: "task_progress"; id: string; snapshot: ProgressSnapshot }
  | { type: "task_removed"; id: string }
  | { type: "incoming_bridge_prompt"; input: AddDownloadInput }
  | { type: "media_captured"; item: CapturedMediaItem }
  | { type: "network_status_changed"; online: boolean }
  | { type: "post_action_countdown"; action: PostAction; seconds_remaining: number }
  | { type: "post_action_cancelled" }
  | { type: "post_action_finished"; action: PostAction; dry_run: boolean }
  | { type: "settings_updated"; settings: AppSettings };
