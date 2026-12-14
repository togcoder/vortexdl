import React, { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Download, FolderOpen, RefreshCw, X } from "lucide-react";
import type { AppSettings, PostAction } from "../types";
import { useVideoTools } from "./useVideoTools";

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
  const tools = useVideoTools();
  const [error, setError] = useState<string | null>(null);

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
    } catch (err) { setError(String(err));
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

          <div className="field">
            <label htmlFor="proxy-url">Proxy HTTP / SOCKS5 (tuỳ chọn)</label>
            <input
              id="proxy-url"
              className="input"
              placeholder="http://127.0.0.1:7890 hoặc socks5://127.0.0.1:1080 (để trống = theo hệ thống)"
              value={form.proxy_url}
              onChange={(e) => setForm({ ...form, proxy_url: e.target.value })}
            />
          </div>

          <section className="video-tools-section" aria-label="Tiện ích nâng cao">
            <strong>Tiện ích nâng cao</strong>
            <label className="checkbox-row"><input type="checkbox" checked={form.clipboard_monitor}
              onChange={(e) => setForm({ ...form, clipboard_monitor: e.target.checked })} />Theo dõi link trong clipboard</label>
            <label className="checkbox-row"><input type="checkbox" checked={form.auto_extract}
              onChange={(e) => setForm({ ...form, auto_extract: e.target.checked })} />Tự giải nén file ZIP sau khi tải xong</label>
            <label className="checkbox-row"><input type="checkbox" checked={form.notify_on_complete}
              onChange={(e) => setForm({ ...form, notify_on_complete: e.target.checked })} />Thông báo khi hoàn tất, lỗi hoặc cần gia hạn link</label>
            <div className="input-row">
              <div className="field" style={{ flex: 1 }}>
                <label htmlFor="post-action">Khi xong hàng đợi</label>
                <select id="post-action" className="select" value={form.post_action}
                  onChange={(e) => setForm({ ...form, post_action: e.target.value as PostAction })}>
                  <option value="none">Không thực hiện</option><option value="shutdown">Tắt máy</option>
                  <option value="sleep">Ngủ</option><option value="hibernate">Ngủ đông</option>
                </select>
              </div>
              <div className="field" style={{ flex: 1 }}>
                <label htmlFor="post-action-delay">Đếm ngược (giây)</label>
                <input id="post-action-delay" className="input" type="number" min={0} max={86400}
                  value={form.post_action_delay_secs} onChange={(e) => setForm({ ...form,
                    post_action_delay_secs: Math.min(86400, Math.max(0, Number(e.target.value))) })} />
              </div>
            </div>
            {form.post_action !== "none" && <div className="probe-box video-warning">
              Lưu công việc trước khi để máy tải. Hành động sẽ đếm ngược một lần trong phiên sau khi hàng đợi hoàn tất
              và thực hiện thật khi hết đếm ngược (link cần gia hạn sẽ chặn hành động; bạn luôn có thể bấm Huỷ trên banner).
            </div>}
          </section>
          <section className="video-tools-section" aria-label="Công cụ video">
            <strong>Công cụ video</strong>
            <div className="video-hint">Để trống đường dẫn để tự tìm trong dữ liệu ứng dụng và PATH.</div>
            <div className="field">
              <label htmlFor="ytdlp-path">Đường dẫn yt-dlp</label>
              <input id="ytdlp-path" className="input" placeholder="Tự động" value={form.ytdlp_path}
                onChange={(e) => setForm({ ...form, ytdlp_path: e.target.value })} />
              <span className="tool-path">{tools.status?.ytdlp_path ?? "Chưa tìm thấy yt-dlp"}</span>
            </div>
            <div className="field">
              <label htmlFor="ffmpeg-path">Đường dẫn ffmpeg</label>
              <input id="ffmpeg-path" className="input" placeholder="Tự động" value={form.ffmpeg_path}
                onChange={(e) => setForm({ ...form, ffmpeg_path: e.target.value })} />
              <span className="tool-path">{tools.status?.ffmpeg_path ?? "Chưa tìm thấy ffmpeg"}</span>
            </div>
            <div className="field">
              <label htmlFor="default-video-format">Định dạng video mặc định</label>
              <select id="default-video-format" className="select" value={form.video_format}
                onChange={(e) => setForm({ ...form, video_format: e.target.value })}>
                <option value="bestvideo*+bestaudio/best">Tốt nhất (ghép audio+video)</option>
                <option value="bestvideo[height<=1080]+bestaudio/best[height<=1080]">Tối đa 1080p</option>
                <option value="bestvideo[height<=720]+bestaudio/best[height<=720]">Tối đa 720p</option>
                <option value="best">Một file có sẵn hình và âm thanh</option>
                <option value="bestaudio/best">Âm thanh tốt nhất</option>
              </select>
            </div>
            <div className="input-row">
              <button className="btn" type="button" disabled={tools.busy || saving} onClick={async () => {
                setError(null); setSaving(true);
                try { await onSave(form); await tools.refresh(); } catch (err) { setError(String(err)); }
                finally { setSaving(false); }
              }}><RefreshCw size={14} /> Lưu và kiểm tra</button>
              <button className="btn" type="button" disabled={tools.busy} onClick={tools.install}>
                <Download size={14} /> {tools.busy ? "Đang tải..." : "Tải công cụ"}
              </button>
            </div>
            {tools.status && <span className="video-hint">{tools.status.ready ? "Sẵn sàng tải và ghép video." : "Cần bổ sung công cụ để tải hoặc ghép video."}</span>}
            {tools.busy && <div className="probe-box" role="status">{tools.progressLabel}</div>}
            {(error || tools.error) && <div className="probe-box video-error" role="alert">{error ?? tools.error}</div>}
          </section>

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
