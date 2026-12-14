import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AddDownloadInput,
  AppSettings,
  BridgeStatus,
  CapturedMediaItem,
  InspectResult,
  ManagerEvent,
  TaskRecord,
  AddVideoDownloadInput,
  PlaylistInfo,
  VideoInfo,
  VideoToolStatus,
  VideoToolsProgress,
} from "./types";

export const api = {
  listTasks: () => invoke<TaskRecord[]>("list_tasks"),
  getSettings: () => invoke<AppSettings>("get_settings"),
  updateSettings: (settings: AppSettings) =>
    invoke<AppSettings>("update_settings", { settings }),
  setSpeedLimitKbps: (kbps: number) =>
    invoke<AppSettings>("set_global_speed_limit_kbps", { kbps }),
  getBridgeStatus: () => invoke<BridgeStatus>("get_bridge_status"),
  inspectUrl: (url: string, headers: Record<string, string> = {}) =>
    invoke<InspectResult>("inspect_url", { url, headers }),
  addDownload: (input: AddDownloadInput) =>
    invoke<TaskRecord>("add_download", { input }),
  inspectVideo: (url: string, headers: Record<string, string> = {}) =>
    invoke<VideoInfo>("inspect_video", { url, headers }),
  inspectPlaylist: (url: string, headers: Record<string, string> = {}, limit = 100) =>
    invoke<PlaylistInfo>("inspect_playlist", { url, headers, limit }),
  addPlaylistDownloads: (items: AddVideoDownloadInput[]) =>
    invoke<TaskRecord[]>("add_playlist_downloads", { items }),
  addVideoDownload: (input: AddVideoDownloadInput) =>
    invoke<TaskRecord>("add_video_download", { input }),
  getVideoToolStatus: () => invoke<VideoToolStatus>("get_video_tool_status"),
  downloadVideoTools: () => invoke<VideoToolStatus>("download_video_tools"),
  subscribeVideoToolsProgress: (handler: (progress: VideoToolsProgress) => void): Promise<UnlistenFn> =>
    listen<VideoToolsProgress>("vortex://video-tools-progress", (event) => handler(event.payload)),
  expandBatchPreview: (pattern: string) =>
    invoke<string[]>("expand_batch_preview", { pattern }),
  addBatchDownloads: (pattern: string, connections: number | null, autoStart: boolean) =>
    invoke<TaskRecord[]>("add_batch_downloads", { pattern, connections, autoStart }),
  scheduleTask: (id: string, scheduledAt: string | null) =>
    invoke<TaskRecord>("schedule_task", { id, scheduledAt }),
  cancelPostAction: () => invoke<void>("cancel_post_action"),
  triggerPostActionNow: () => invoke<void>("trigger_post_action_now"),
  scanSiteLinks: (url: string, filters: string[], limit = 100) =>
    invoke<string[]>("scan_site_links", { url, filters, limit }),
  subscribeClipboardUrl: (handler: (url: string) => void): Promise<UnlistenFn> =>
    listen<{ url: string }>("vortex://clipboard-url", (event) => handler(event.payload.url)),
  pauseTask: (id: string) => invoke<void>("pause_task", { id }),
  resumeTask: (id: string) => invoke<void>("resume_task", { id }),
  pauseAll: () => invoke<void>("pause_all"),
  resumeAll: () => invoke<void>("resume_all"),
  clearCompleted: () => invoke<number>("clear_completed"),
  removeTask: (id: string, deleteFiles: boolean) =>
    invoke<void>("remove_task", { id, deleteFiles }),
  refreshTaskUrl: (id: string, url: string, headers: Record<string, string> | null = null) =>
    invoke<TaskRecord>("refresh_task_url", { id, url, headers }),
  listCapturedMedia: () => invoke<CapturedMediaItem[]>("list_captured_media"),
  openDownloadedFile: (path: string) => invoke<void>("open_downloaded_file", { path }),
  showInFolder: (path: string) => invoke<void>("show_in_folder", { path }),
  subscribeEvents: (handler: (ev: ManagerEvent) => void): Promise<UnlistenFn> =>
    listen<ManagerEvent>("vortex://event", (event) => handler(event.payload)),
};
