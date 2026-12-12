import React from "react";
import { Download, X } from "lucide-react";
import type { CapturedMediaItem } from "../types";

interface CapturedMediaModalProps {
  items: CapturedMediaItem[];
  onClose: () => void;
  onDownload: (item: CapturedMediaItem) => void;
}

export const CapturedMediaModal: React.FC<CapturedMediaModalProps> = ({
  items,
  onClose,
  onDownload,
}) => {
  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" style={{ width: "min(680px, 100%)" }} onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <span>Media trình duyệt đã bắt ({items.length})</span>
          <button className="btn btn-icon" onClick={onClose}>
            <X size={14} />
          </button>
        </div>
        <div className="modal-body" style={{ maxHeight: 420, overflowY: "auto" }}>
          {items.length === 0 ? (
            <div style={{ color: "var(--text-muted)", textAlign: "center", padding: 20 }}>
              Chưa có luồng video/audio nào được gửi từ Extension MV3.
            </div>
          ) : (
            items.map((item) => (
              <div key={item.id} className="probe-box" style={{ flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 10 }}>
                <div style={{ minWidth: 0, flex: 1 }}>
                  <div style={{ fontWeight: 600, whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>
                    {item.page_title || item.mime}
                  </div>
                  <div style={{ fontFamily: "var(--font-mono)", fontSize: 11, color: "var(--text-muted)", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }} title={item.url}>
                    {item.url}
                  </div>
                  <div style={{ fontSize: 11, color: "var(--accent)" }}>{item.mime}</div>
                </div>
                <button className="btn btn-primary" onClick={() => onDownload(item)}>
                  <Download size={13} /> Tải
                </button>
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
};
