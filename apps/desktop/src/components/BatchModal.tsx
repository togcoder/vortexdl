import React, { useEffect, useState } from "react";
import { X } from "lucide-react";
import { api } from "../api";

interface BatchModalProps {
  defaultConnections: number;
  onClose: () => void;
  onSubmit: (pattern: string, connections: number, autoStart: boolean) => Promise<void>;
}

export const BatchModal: React.FC<BatchModalProps> = ({
  defaultConnections,
  onClose,
  onSubmit,
}) => {
  const [pattern, setPattern] = useState("https://example.com/archive-[01..05].zip");
  const [preview, setPreview] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [connections, setConnections] = useState(defaultConnections);
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    let alive = true;
    const timer = setTimeout(async () => {
      try {
        const urls = await api.expandBatchPreview(pattern);
        if (alive) {
          setPreview(urls);
          setError(null);
        }
      } catch (err) {
        if (alive) {
          setPreview([]);
          setError(String(err));
        }
      }
    }, 200);
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [pattern]);

  const handleRun = async (autoStart: boolean) => {
    setSubmitting(true);
    try {
      await onSubmit(pattern, connections, autoStart);
      onClose();
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <span>Tải hàng loạt theo Wildcard</span>
          <button className="btn btn-icon" onClick={onClose}>
            <X size={14} />
          </button>
        </div>
        <div className="modal-body">
          <div className="field">
            <label>Mẫu URL (hỗ trợ `[01..20]`, `[1..10:2]`, `[a..f]`)</label>
            <input
              className="input"
              value={pattern}
              onChange={(e) => setPattern(e.target.value)}
            />
          </div>

          <div className="field">
            <label>Số kết nối mỗi file: {connections}</label>
            <input
              type="range"
              min={1}
              max={16}
              value={connections}
              onChange={(e) => setConnections(Number(e.target.value))}
            />
          </div>

          {error ? (
            <div style={{ color: "var(--danger)", fontSize: 12 }}>{error}</div>
          ) : (
            <div className="probe-box" style={{ maxHeight: 170, overflowY: "auto" }}>
              <div style={{ fontWeight: 600 }}>Xem trước ({preview.length} liên kết):</div>
              {preview.slice(0, 15).map((u) => (
                <div key={u} style={{ fontFamily: "var(--font-mono)", fontSize: 11 }}>
                  {u}
                </div>
              ))}
              {preview.length > 15 && (
                <div style={{ color: "var(--text-muted)" }}>... và {preview.length - 15} link khác</div>
              )}
            </div>
          )}
        </div>
        <div className="modal-footer">
          <button
            className="btn"
            disabled={submitting || preview.length === 0}
            onClick={() => handleRun(false)}
          >
            Thêm tất cả (Tạm dừng)
          </button>
          <button
            className="btn btn-primary"
            disabled={submitting || preview.length === 0}
            onClick={() => handleRun(true)}
          >
            Tải tất cả ({preview.length})
          </button>
        </div>
      </div>
    </div>
  );
};
