import React, { useState } from "react";
import { Check, Copy, FolderOpen, RefreshCw } from "lucide-react";
import { HashBadge } from "./HashBadge";
import type { TaskRecord } from "../types";
import { formatBytes } from "../utils/format";

interface InspectorDrawerProps {
  task: TaskRecord | null;
  onRefresh: (task: TaskRecord) => void;
  onShowInFolder: (path: string) => void;
  onOpenExtracted: (path: string) => void;
}

export const InspectorDrawer: React.FC<InspectorDrawerProps> = ({
  task,
  onRefresh,
  onShowInFolder,
  onOpenExtracted,
}) => {
  const [copied, setCopied] = useState(false);

  if (!task) {
    return (
      <section className="inspector" style={{ justifyContent: "center", alignItems: "center" }}>
        <span style={{ color: "var(--text-muted)" }}>
          Chọn một tác vụ để xem bản đồ phân mảnh đa kết nối (Segment Map) và chi tiết kỹ thuật.
        </span>
      </section>
    );
  }

  const total = Math.max(task.total_bytes, 1);

  return (
    <section className="inspector">
      <div className="inspector-header">
        <div style={{ display: "flex", alignItems: "center", gap: 8, minWidth: 0 }}>
          <strong style={{ whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>
            {task.filename}
          </strong>
          <span className="badge-count">
            {task.resumable ? "Hỗ trợ Resume" : "Single-stream"}
          </span>
          <span className="badge-count">{task.segments.length} segments</span>
          <HashBadge task={task} />
        </div>

        <div style={{ display: "flex", gap: 6 }}>
          {task.state.state === "needs_refresh" && (
            <button className="btn btn-warning" onClick={() => onRefresh(task)}>
              <RefreshCw size={13} /> Cập nhật link mới (Refresh Address)
            </button>
          )}
          {task.extracted_path && <button className="btn" onClick={() => onOpenExtracted(task.extracted_path!)}>
            <FolderOpen size={13} /> Mở thư mục đã giải nén
          </button>}
          <button
            className="btn"
            onClick={async () => {
              try {
                await navigator.clipboard.writeText(task.url);
                setCopied(true);
                setTimeout(() => setCopied(false), 1500);
              } catch {
                // Ignore clipboard denial.
              }
            }}
          >
            {copied ? <Check size={13} /> : <Copy size={13} />} {copied ? "Đã copy" : "Copy URL"}
          </button>
          <button className="btn" onClick={() => onShowInFolder(task.dest_path)}>
            <FolderOpen size={13} /> Thư mục lưu
          </button>
        </div>
      </div>

      <div className="segment-map" title="Bản đồ phân mảnh động theo byte offset">
        {task.segments.length === 0 ? (
          <div
            className="segment-slice"
            style={{ width: "100%" }}
          >
            <div
              className="segment-slice-done"
              style={{
                width:
                  task.state.state === "completed"
                    ? "100%"
                    : `${Math.min(100, (task.downloaded_bytes / total) * 100)}%`,
              }}
            />
          </div>
        ) : (
          task.segments.map((seg, i) => {
            const span = Math.max(seg.end - seg.start, 1);
            const widthPct = (span / total) * 100;
            const donePct = Math.min(100, Math.max(0, ((seg.pos - seg.start) / span) * 100));
            return (
              <div
                key={`${seg.start}-${i}`}
                className="segment-slice"
                style={{ width: `${widthPct}%` }}
                title={`Segment #${i + 1}: ${formatBytes(seg.pos - seg.start)} / ${formatBytes(span)}`}
              >
                <div className="segment-slice-done" style={{ width: `${donePct}%` }} />
              </div>
            );
          })
        )}
      </div>

      <div className="inspector-grid">
        <div className="kv">
          <span className="kv-label">Đường dẫn lưu</span>
          <span className="kv-val" title={task.dest_path}>
            {task.dest_path}
          </span>
        </div>
        <div className="kv">
          <span className="kv-label">ETag / Định danh Resume</span>
          <span className="kv-val">{task.etag ?? "(không có ETag)"}</span>
        </div>
        <div className="kv">
          <span className="kv-label">SHA-256 nhận được</span>
          <span className="kv-val" title={task.sha256 ?? task.error_message ?? ""}>
            {task.sha256 ?? task.error_message ?? "—"}
          </span>
        </div>
        {task.expected_sha256 && <div className="kv">
          <span className="kv-label">SHA-256 mong đợi</span><span className="kv-val" title={task.expected_sha256}>{task.expected_sha256}</span>
        </div>}
        {(task.error_message || task.extract_error) && <div className="kv inspector-error">
          <span className="kv-label">Lỗi gần nhất</span><span className="kv-val" title={task.error_message ?? task.extract_error ?? ""}>
            {task.error_message ?? task.extract_error}</span>
        </div>}
      </div>
    </section>
  );
};
