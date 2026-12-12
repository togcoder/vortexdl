import type { Category, DownloadState, TaskRecord } from "../types";

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  const exp = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const val = bytes / Math.pow(1024, exp);
  return `${val >= 100 ? val.toFixed(0) : val >= 10 ? val.toFixed(1) : val.toFixed(2)} ${units[exp]}`;
}

export function formatSpeed(bps: number): string {
  if (!bps || bps <= 0) return "—";
  return `${formatBytes(bps)}/s`;
}

export function formatEta(remainingBytes: number, speedBps: number): string {
  if (!speedBps || speedBps <= 0 || remainingBytes <= 0) return "—";
  const secs = Math.ceil(remainingBytes / speedBps);
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  const remS = secs % 60;
  if (mins < 60) return `${mins}m ${remS}s`;
  const hrs = Math.floor(mins / 60);
  const remM = mins % 60;
  return `${hrs}h ${remM}m`;
}

export function progressPercent(task: TaskRecord): number {
  if (task.state.state === "completed") return 100;
  if (!task.total_bytes || task.total_bytes <= 0) return 0;
  return Math.min(100, Math.max(0, (task.downloaded_bytes / task.total_bytes) * 100));
}

export function stateLabel(state: DownloadState): string {
  switch (state.state) {
    case "queued":
      return "Trong hàng đợi";
    case "probing":
      return "Đang kiểm tra";
    case "downloading":
      return "Đang tải";
    case "waiting_for_network":
      return `Chờ mạng (#${state.attempt})`;
    case "needs_refresh":
      return `Hết hạn (${state.status})`;
    case "paused":
      return "Tạm dừng";
    case "verifying":
      return "Đang kiểm tra";
    case "completed":
      return "Hoàn tất";
    case "failed":
      return "Lỗi";
  }
}

export function categoryLabel(cat: Category): string {
  switch (cat) {
    case "video":
      return "Video";
    case "audio":
      return "Âm thanh";
    case "archive":
      return "Nén (.zip/7z)";
    case "document":
      return "Tài liệu";
    case "program":
      return "Phần mềm";
    case "image":
      return "Hình ảnh";
    case "torrent":
      return "Torrent";
    case "other":
      return "Khác";
  }
}
