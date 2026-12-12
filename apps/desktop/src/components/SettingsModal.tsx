import React, { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { FolderOpen, X } from "lucide-react";
import type { AppSettings } from "../types";

interface SettingsModalProps {
  settings: AppSettings;
  onClose: () => void;
  onSave: (s: AppSettings) => Promise<void>;
}

export const SettingsModal: React.FC<SettingsModalProps> = ({
  settings,
  onClose,
  onSave,
}) => {
  const [form, setForm] = useState<AppSettings>(settings);
  const [saving, setSaving] = useState(false);

  const pickDir = async () => {
    const dir = await open({ directory: true, multiple: false, title: "Chọn thư mục tải mặc định" });
    if (typeof dir === "string" && dir.length > 0) {
      setForm({ ...form, download_dir: dir });
    }
  };

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      await onSave(form);
      onClose();
    } finally {
      setSaving(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <form className="modal" onClick={(e) => e.stopPropagation()} onSubmit={handleSave}>
        <div className="modal-header">
          <span>Cài đặt VortexDL</span>
          <button className="btn btn-icon" type="button" onClick={onClose}>
            <X size={14} />
          </button>
        </div>

        <div className="modal-body">
          <div className="field">
            <label>Thư mục lưu mặc định</label>
            <div className="input-row">
              <input
                className="input"
                value={form.download_dir}
                onChange={(e) => setForm({ ...form, download_dir: e.target.value })}
              />
              <button className="btn" type="button" onClick={pickDir}>
                <FolderOpen size={14} /> Chọn
              </button>
            </div>
          </div>

          <div className="input-row">
            <div className="field" style={{ flex: 1 }}>
              <label>Số luồng mặc định / file</label>
              <input
                type="number"
                min={1}
                max={32}
                className="input"
                value={form.default_connections}
                onChange={(e) =>
                  setForm({ ...form, default_connections: Math.max(1, Number(e.target.value)) })
                }
              />
            </div>
            <div className="field" style={{ flex: 1 }}>
              <label>Số file tải đồng thời</label>
              <input
                type="number"
                min={1}
                max={16}
                className="input"
                value={form.max_concurrent_downloads}
                onChange={(e) =>
                  setForm({ ...form, max_concurrent_downloads: Math.max(1, Number(e.target.value)) })
                }
              />
            </div>
          </div>

          <div className="input-row">
            <div className="field" style={{ flex: 1 }}>
              <label>Giới hạn tốc độ (KiB/s, 0 = không giới hạn)</label>
              <input
                type="number"
                min={0}
                className="input"
                value={form.global_speed_limit_kbps}
                onChange={(e) =>
                  setForm({ ...form, global_speed_limit_kbps: Math.max(0, Number(e.target.value)) })
                }
              />
            </div>
            <div className="field" style={{ flex: 1 }}>
              <label>Cổng Bridge trình duyệt</label>
              <input
                type="number"
                min={1024}
                max={65535}
                className="input"
                value={form.bridge_port}
                onChange={(e) =>
                  setForm({ ...form, bridge_port: Math.max(1024, Number(e.target.value)) })
                }
              />
            </div>
          </div>

          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={form.categorize_subfolders}
              onChange={(e) => setForm({ ...form, categorize_subfolders: e.target.checked })}
            />
            Tự động phân loại vào thư mục con (Videos, Programs, Compressed...)
          </label>

          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={form.close_to_tray}
              onChange={(e) => setForm({ ...form, close_to_tray: e.target.checked })}
            />
            Thu nhỏ xuống System Tray khi bấm nút đóng (X)
          </label>

          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={form.auto_resume_on_startup}
              onChange={(e) => setForm({ ...form, auto_resume_on_startup: e.target.checked })}
            />
            Tự động tải tiếp các tác vụ đang dở khi mở lại ứng dụng
          </label>
        </div>

        <div className="modal-footer">
          <button className="btn" type="button" onClick={onClose}>
            Huỷ
          </button>
          <button className="btn btn-primary" type="submit" disabled={saving}>
            Lưu cài đặt
          </button>
        </div>
      </form>
    </div>
  );
};
