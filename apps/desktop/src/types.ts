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

export interface TaskRecord {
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
  error_message: string | null;
  segments: SegmentSnapshot[];
  created_at: string;
  updated_at: string;
}

export interface AppSettings {
  download_dir: string;
  default_connections: number;
  max_concurrent_downloads: number;
  global_speed_limit_kbps: number;
  categorize_subfolders: boolean;
  close_to_tray: boolean;
  auto_resume_on_startup: boolean;
  bridge_port: number;
}

export interface AddDownloadInput {
  url: string;
  filename?: string;
  dest_path?: string;
  headers?: Record<string, string>;
  mirrors?: string[];
  connections?: number;
  verify_sha256?: boolean;
  auto_start: boolean;
  create_paused?: boolean;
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
  | { type: "settings_updated"; settings: AppSettings };
