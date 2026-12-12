import React, { useState } from "react";
import { RefreshCw, X } from "lucide-react";
import type { TaskRecord } from "../types";
import { formatBytes } from "../utils/format";

interface RefreshUrlModalProps {
  task: TaskRecord;
  onClose: () => void;
  onConfirm: (id: string, newUrl: string) => Promise<void>;
}

export const RefreshUrlModal: React.FC<RefreshUrlModalProps> = ({
  task,
  onClose,
  onConfirm,
}) => {
  const [newUrl, setNewUrl] = useState(task.url);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newUrl.trim()) return;
    setLoading(true);
    setError(null);
    try {
      await onConfirm(task.id, newUrl.trim());
      onClose();
    } catch (err) {
      setError(String(err));
    } finally {
      setLoading(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <form className="modal" onClick={(e) => e.stopPropagation()} onSubmit={handleSubmit}>
        <div className="modal-header">
          <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
            <RefreshCw size={15} /> Gia hạn địa chỉ tải (Refresh Address)
          </span>
          <button className="btn btn-icon" type="button" onClick={onClose}>
            <X size={14} />
          </button>
        </div>

        <div className="modal-body">
          <div className="probe-box">
            <div>
              <strong>File:</strong> {task.filename}
            </div>
            <div>
              <strong>Dữ liệu đã giữ nguyên trong .part:</strong>{" "}
              {formatBytes(task.downloaded_bytes)} / {formatBytes(task.total_bytes)}
            </div>
            <div style={{ color: "var(--text-muted)", fontSize: 11.5 }}>
              VortexDL đối chiếu theo ETag & kích thước file nên bạn có thể dán URL mới có token mới và tải tiếp ngay từ vị trí cũ.
            </div>
          </div>

          <div className="field">
            <label>URL mới còn hiệu lực</label>
            <input
              className="input"
              autoFocus
              value={newUrl}
              onChange={(e) => setNewUrl(e.target.value)}
              placeholder="Dán link mới..."
            />
          </div>

          {error && <div style={{ color: "var(--danger)", fontSize: 12 }}>{error}</div>}
        </div>

        <div className="modal-footer">
          <button className="btn" type="button" onClick={onClose}>
            Huỷ
          </button>
          <button className="btn btn-primary" type="submit" disabled={loading || !newUrl.trim()}>
            Cập nhật & Tải tiếp
          </button>
        </div>
      </form>
    </div>
  );
};
