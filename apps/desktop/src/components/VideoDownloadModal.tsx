import React, { useEffect, useState } from "react";
import { Download, Film, X } from "lucide-react";
import { api } from "../api";
import type { AddVideoDownloadInput, AppSettings, VideoFormat, VideoInfo } from "../types";
import { normalizeExpectedHash } from "../utils/utilities";
import { formatBytes } from "../utils/format";
import { useVideoTools } from "./useVideoTools";

interface Props {
  settings: AppSettings;
  onClose: () => void;
  onSubmit: (input: AddVideoDownloadInput) => Promise<void>;
}

function validUrl(raw: string): boolean {
  try { return ["http:", "https:"].includes(new URL(raw).protocol); }
  catch { return false; }
}

function formatLabel(format: VideoFormat): string {
  if (format.is_best) return format.format_note ?? "Tốt nhất (ghép audio+video)";
  const video = format.vcodec && format.vcodec !== "none";
  const audio = format.acodec && format.acodec !== "none";
  return [format.resolution ?? (format.height ? `${format.height}p` : video ? "Video" : "Audio"),
    format.ext.toUpperCase(), format.fps ? `${format.fps}fps` : "",
    video && !audio ? "chỉ hình" : !video && audio ? "chỉ âm thanh" : "hình + âm thanh",
    format.filesize ? formatBytes(format.filesize) : "", format.format_note, `#${format.format_id}`,
  ].filter(Boolean).join(" · ");
}

export const VideoDownloadModal: React.FC<Props> = ({ settings, onClose, onSubmit }) => {
  const [url, setUrl] = useState("");
  const [expectedSha256, setExpectedSha256] = useState("");
  const [info, setInfo] = useState<VideoInfo | null>(null);
  const [format, setFormat] = useState(settings.video_format);
  const [inspecting, setInspecting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const tools = useVideoTools();

  useEffect(() => {
    let current = true;
    setInfo(null);
    setError(null);
    setInspecting(false);
    if (!validUrl(url.trim()) || !tools.status?.ytdlp_path) return;
    const timer = setTimeout(async () => {
      setInspecting(true);
      try {
        const result = await api.inspectVideo(url.trim());
        if (!current) return;
        if (settings.video_format && !result.formats.some((f) => f.format_id === settings.video_format)) {
          const best = result.formats.find((f) => f.is_best);
          if (best) result.formats.splice(1, 0, { ...best, format_id: settings.video_format, is_best: false,
            format_note: "Theo cài đặt mặc định", resolution: settings.video_format });
        }
        setInfo(result);
        setFormat(settings.video_format || result.formats.find((f) => f.is_best)?.format_id || "best");
      } catch (err) { if (current) setError(String(err)); }
      finally { if (current) setInspecting(false); }
    }, 500);
    return () => { current = false; clearTimeout(timer); };
  }, [url, tools.status?.ytdlp_path, settings.video_format]);

  const submit = async (autoStart: boolean) => {
    if (!info) return;
    setSubmitting(true);
    setError(null);
    try {
      await onSubmit({
        url: url.trim(), format_id: format, auto_start: autoStart,
        expected_sha256: normalizeExpectedHash(expectedSha256),
        source_meta: { title: info.title, thumbnail: info.thumbnail, duration_secs: info.duration_secs,
          format_id: format, webpage_url: info.webpage_url },
      });
      onClose();
    } catch (err) { setError(String(err)); }
    finally { setSubmitting(false); }
  };
  const duration = info?.duration_secs;
  const durationLabel = duration != null
    ? `${Math.floor(duration / 60)}:${Math.floor(duration % 60).toString().padStart(2, "0")}` : "Chưa rõ thời lượng";

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal video-modal" role="dialog" aria-modal="true" aria-label="Tải video" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <span><Film size={16} /> Tải video</span>
          <button className="btn btn-icon" aria-label="Đóng" onClick={onClose}><X size={14} /></button>
        </div>
        <div className="modal-body">
          <div className="field">
            <label htmlFor="video-url">Link video hoặc stream</label>
            <input id="video-url" className="input" autoFocus placeholder="YouTube, TikTok, Facebook, X, HLS/DASH..."
              value={url} onChange={(e) => setUrl(e.target.value)} />
          </div>
          <div className="field">
            <label htmlFor="video-expected-sha256">SHA-256 mong đợi (tuỳ chọn)</label>
            <input id="video-expected-sha256" className="input hash-input" spellCheck={false} placeholder="Mã hash của file video sau khi ghép"
              value={expectedSha256} onChange={(e) => setExpectedSha256(e.target.value)} />
          </div>
          {tools.status && !tools.status.ready && (
            <div className="probe-box video-warning">
              <strong>{!tools.status.ytdlp_path ? "Cần yt-dlp để đọc và tải video." : "Cần ffmpeg để ghép âm thanh và hình ảnh."}</strong>
              <span>Công cụ được tải từ bản phát hành chính thức và lưu trong dữ liệu ứng dụng.</span>
              <button className="btn" disabled={tools.busy} onClick={tools.install}>
                <Download size={14} /> {tools.busy ? "Đang tải công cụ..." : "Tải yt-dlp/ffmpeg ngay"}
              </button>
            </div>
          )}
          {tools.busy && <div className="probe-box" role="status">{tools.progressLabel}</div>}
          {(tools.error || error) && <div className="probe-box video-error" role="alert">{error ?? tools.error}</div>}
          {inspecting && <div className="probe-box" role="status">Đang đọc tiêu đề và định dạng video...</div>}
          {info && <>
            <div className="video-preview">
              {info.thumbnail && <img src={info.thumbnail} alt="Ảnh xem trước video" onError={(e) => { e.currentTarget.style.display = "none"; }} />}
              <div><strong>{info.title}</strong><p>{durationLabel}{info.extractor ? ` · ${info.extractor}` : ""}</p></div>
            </div>
            <div className="field">
              <label htmlFor="video-format">Chất lượng / định dạng</label>
              <select id="video-format" className="select" value={format} onChange={(e) => setFormat(e.target.value)}>
                {info.formats.map((f) => <option key={f.format_id} value={f.format_id}>{formatLabel(f)}</option>)}
              </select>
            </div>
            <div className="video-hint">File được lưu trong thư mục tải mặc định. Bạn có thể tạm dừng và tiếp tục từ danh sách tải.</div>
          </>}
        </div>
        <div className="modal-footer">
          <button className="btn" disabled={!info || submitting || inspecting} onClick={() => submit(false)}>Thêm vào hàng đợi</button>
          <button className="btn btn-primary" disabled={!info || submitting || inspecting || !tools.status?.ytdlp_path} onClick={() => submit(true)}>
            <Download size={14} /> {submitting ? "Đang thêm..." : "Tải video"}
          </button>
        </div>
      </div>
    </div>
  );
};
