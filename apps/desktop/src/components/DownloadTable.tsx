import React from "react";
import {
  ExternalLink,
  FolderOpen,
  Pause,
  Play,
  RefreshCw,
  Trash2,
} from "lucide-react";
import { HashBadge } from "./HashBadge";
import { formatSchedule } from "../utils/utilities";
import type { TaskRecord } from "../types";
import {
  formatBytes,
  formatEta,
  formatSpeed,
  progressPercent,
  stateLabel,
} from "../utils/format";

interface DownloadTableProps {
  tasks: TaskRecord[];
  selectedId: string | null;
  onSelect: (id: string) => void;
  onPause: (id: string) => void;
  onResume: (id: string) => void;
  onRefresh: (task: TaskRecord) => void;
  onOpenFile: (path: string) => void;
  onShowInFolder: (path: string) => void;
  onDelete: (id: string) => void;
  onCancelSchedule: (id: string) => void;
  onOpenAdd: () => void;
}

export const DownloadTable: React.FC<DownloadTableProps> = ({
  tasks,
  selectedId,
  onSelect,
  onPause,
  onResume,
  onRefresh,
  onOpenFile,
  onShowInFolder,
  onDelete,
  onCancelSchedule,
  onOpenAdd,
}) => {
  if (tasks.length === 0) {
    return (
      <div className="table-wrap">
        <div className="empty-state">
          <div style={{ fontSize: 15, fontWeight: 700, color: "var(--text)" }}>
            Chưa có tác vụ tải xuống nào
          </div>
          <div>
            Nhấn <strong>+ Thêm URL</strong> (hoặc Ctrl+V để dán link trực tiếp), hoặc cài đặt Extension MV3 để bắt link từ trình duyệt.
          </div>
          <button className="btn btn-primary" onClick={onOpenAdd}>
            + Thêm link tải đầu tiên
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="table-wrap">
      <table className="dl-table">
        <thead>
          <tr>
            <th style={{ width: "33%" }}>Tên file</th>
            <th style={{ width: "11%" }}>Dung lượng</th>
            <th style={{ width: "22%" }}>Tiến trình</th>
            <th style={{ width: "11%" }}>Tốc độ / ETA</th>
            <th style={{ width: "11%" }}>Trạng thái</th>
            <th style={{ width: "12%", textAlign: "right" }}>Thao tác</th>
          </tr>
        </thead>
        <tbody>
          {tasks.map((t) => {
            const pct = progressPercent(t);
            const remaining = Math.max(0, t.total_bytes - t.downloaded_bytes);
            const st = t.state.state;
            const isRunning = ["queued", "probing", "downloading", "waiting_for_network", "verifying"].includes(st);
            const fillClass =
              st === "completed"
                ? "completed"
                : st === "waiting_for_network"
                  ? "waiting"
                  : st === "needs_refresh"
                    ? "refresh"
                    : "";

            return (
              <tr
                key={t.id}
                className={`dl-row ${selectedId === t.id ? "selected" : ""}`}
                onClick={() => onSelect(t.id)}
              >
                <td>
                  <div className="file-cell">
                    <div className="file-name" title={t.source_meta?.title ?? t.filename}>
                      {t.kind === "video" && <span className="video-source-badge">YT-DLP</span>}
                      {t.filename}
                    </div>
                    <div className="file-sub" title={t.url}>
                      {t.url}
                    </div>
                    <div className="task-extras">
                      {t.scheduled_at && <button className="pill schedule-chip" title="Bấm để huỷ hẹn giờ"
                        onClick={(e) => { e.stopPropagation(); onCancelSchedule(t.id); }}>⏰ {formatSchedule(t.scheduled_at)}</button>}
                      <HashBadge task={t} />
                      {t.extracted_path && <button className="pill completed extract-link" title={t.extracted_path}
                        onClick={(e) => { e.stopPropagation(); onOpenFile(t.extracted_path!); }}>Mở thư mục đã giải nén</button>}
                    </div>
                    {t.extract_error && <div className="extract-error" title={t.extract_error}>{t.extract_error}</div>}
                  </div>
                </td>
                <td>
                  {t.total_bytes > 0 ? formatBytes(t.total_bytes) : "Chưa rõ"}
                </td>
                <td>
                  <div className="progress-cell">
                    <div className="progress-track">
                      <div className={`progress-fill ${fillClass}`} style={{ width: `${pct}%` }} />
                    </div>
                    <div className="progress-meta">
                      <span>{pct.toFixed(1)}%</span>
                      <span>
                        {formatBytes(t.downloaded_bytes)} · {t.active_connections}/{t.target_connections} luồng
                      </span>
                    </div>
                  </div>
                </td>
                <td>
                  <div>{formatSpeed(t.speed_bps)}</div>
                  <div style={{ fontSize: 11, color: "var(--text-muted)" }}>
                    {formatEta(remaining, t.speed_bps)}
                  </div>
                </td>
                <td>
                  <span className={`pill ${st}`} title={t.error_message ?? undefined}>
                    {stateLabel(t.state)}
                  </span>
                </td>
                <td onClick={(e) => e.stopPropagation()}>
                  <div className="row-actions">
                    {st === "needs_refresh" ? (
                      <button
                        className="btn btn-warning btn-icon"
                        title="Gia hạn URL mới để tải tiếp từ file .part"
                        onClick={() => onRefresh(t)}
                      >
                        <RefreshCw size={13} />
                      </button>
                    ) : st === "completed" ? (
                      <>
                        <button
                          className="btn btn-icon"
                          title="Mở file"
                          onClick={() => onOpenFile(t.dest_path)}
                        >
                          <ExternalLink size={13} />
                        </button>
                        <button
                          className="btn btn-icon"
                          title="Mở thư mục chứa"
                          onClick={() => onShowInFolder(t.dest_path)}
                        >
                          <FolderOpen size={13} />
                        </button>
                      </>
                    ) : isRunning ? (
                      <button
                        className="btn btn-icon"
                        title="Tạm dừng"
                        onClick={() => onPause(t.id)}
                      >
                        <Pause size={13} />
                      </button>
                    ) : (
                      <button
                        className="btn btn-icon"
                        title="Tải tiếp"
                        onClick={() => onResume(t.id)}
                      >
                        <Play size={13} />
                      </button>
                    )}

                    <button
                      className="btn btn-icon btn-danger"
                      title="Xoá khỏi danh sách"
                      onClick={() => onDelete(t.id)}
                    >
                      <Trash2 size={13} />
                    </button>
                  </div>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
};
