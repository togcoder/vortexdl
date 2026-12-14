import React, { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { FolderOpen, X } from "lucide-react";
import { api } from "../api";
import type { AddDownloadInput, AppSettings, InspectResult } from "../types";
import { normalizeExpectedHash, toDatetimeLocal } from "../utils/utilities";
import { categoryLabel, formatBytes } from "../utils/format";

interface AddDownloadModalProps {
  initialInput?: Partial<AddDownloadInput> | null;
  settings: AppSettings;
  onClose: () => void;
  onSubmit: (input: AddDownloadInput) => Promise<void>;
}

export const AddDownloadModal: React.FC<AddDownloadModalProps> = ({
  initialInput,
  settings,
  onClose,
  onSubmit,
}) => {
  const [url, setUrl] = useState(initialInput?.url ?? "");
  const [filename, setFilename] = useState(initialInput?.filename ?? "");
  const [destPath, setDestPath] = useState(initialInput?.dest_path ?? "");
  const [connections, setConnections] = useState(
    initialInput?.connections ?? settings.default_connections
  );
  const [verifySha256, setVerifySha256] = useState(initialInput?.verify_sha256 ?? false);
  const [expectedSha256, setExpectedSha256] = useState(initialInput?.expected_sha256 ?? "");
  const [mirrorsText, setMirrorsText] = useState((initialInput?.mirrors ?? []).join("\n"));
  const [showMirrors, setShowMirrors] = useState((initialInput?.mirrors?.length ?? 0) > 0);
  const [scheduledAt, setScheduledAt] = useState(toDatetimeLocal(initialInput?.scheduled_at));
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [inspecting, setInspecting] = useState(false);
  const [inspectInfo, setInspectInfo] = useState<InspectResult | null>(null);
  const [inspectError, setInspectError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const headers = initialInput?.headers ?? {};

  useEffect(() => {
    const trimmed = url.trim();
    if (!/^https?:\/\/.+/i.test(trimmed)) {
      setInspectInfo(null);
      setInspectError(null);
      return;
    }
    const timer = setTimeout(async () => {
      setInspecting(true);
      setInspectError(null);
      try {
        const res = await api.inspectUrl(trimmed, headers);
        setInspectInfo(res);
        if (!filename) setFilename(res.filename);
        if (!destPath) setDestPath(res.suggested_dest);
      } catch (err) {
        setInspectError(String(err));
      } finally {
        setInspecting(false);
      }
    }, 350);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [url]);

  const handleBrowseFolder = async () => {
    const dir = await open({ directory: true, multiple: false, title: "Chọn thư mục lưu file" });
    if (typeof dir === "string" && dir.length > 0) {
      const name = filename.trim() || inspectInfo?.filename || "download.bin";
      const sep = dir.endsWith("\\") || dir.endsWith("/") ? "" : "\\";
      setDestPath(`${dir}${sep}${name}`);
    }
  };

  const handleSave = async (autoStart: boolean) => {
    if (!url.trim()) return;
    setSubmitting(true);
    setSubmitError(null);
    try {
      const mirrors = mirrorsText
        .split(/\r?\n/)
        .map((s) => s.trim())
        .filter((s) => /^https?:\/\/.+/i.test(s));
      await onSubmit({
        url: url.trim(),
        filename: filename.trim() || undefined,
        dest_path: destPath.trim() || undefined,
        headers,
        mirrors,
        connections,
        verify_sha256: verifySha256,
        expected_sha256: normalizeExpectedHash(expectedSha256),
        scheduled_at: scheduledAt ? new Date(scheduledAt).toISOString() : null,
        auto_start: autoStart,
        create_paused: !autoStart,
      });
      onClose();
    } catch (error) { setSubmitError(String(error));
    } finally {
      setSubmitting(false);
    }
  };

  const headerCount = Object.keys(headers).length;

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <span>Thêm tải xuống mới</span>
          <button className="btn btn-icon" onClick={onClose}>
            <X size={14} />
          </button>
        </div>

        <div className="modal-body">
          <div className="field">
            <label>Địa chỉ URL</label>
            <input
              className="input"
              autoFocus
              placeholder="https://example.com/file.zip"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
            />
          </div>

          {inspecting && <div className="probe-box">Đang kiểm tra thông tin file từ máy chủ...</div>}
          {inspectError && (
            <div className="probe-box" style={{ borderColor: "var(--warning)" }}>
              Không thể probe trước ({inspectError}). Bạn vẫn có thể bấm Tải ngay — engine sẽ tự chờ mạng và thử lại.
            </div>
          )}
          {inspectInfo && (
            <div className="probe-box">
              <div>
                <strong>Dung lượng:</strong>{" "}
                {inspectInfo.size_known ? formatBytes(inspectInfo.size_bytes) : "Chưa rõ"} ·{" "}
                <strong>Resume:</strong> {inspectInfo.resumable ? "Có (Đa luồng)" : "Không (1 luồng)"}
              </div>
              <div>
                <strong>Danh mục:</strong> {categoryLabel(inspectInfo.category)} ·{" "}
                <strong>MIME:</strong> {inspectInfo.content_type ?? "—"}
              </div>
            </div>
          )}

          <div className="field">
            <label>Tên file</label>
            <input
              className="input"
              placeholder="Tự động nhận diện"
              value={filename}
              onChange={(e) => setFilename(e.target.value)}
            />
          </div>

          <div className="field">
            <label>Lưu tại (tùy chọn)</label>
            <div className="input-row">
              <input
                className="input"
                placeholder="Mặc định tự phân loại trong thư mục VortexDL"
                value={destPath}
                onChange={(e) => setDestPath(e.target.value)}
              />
              <button className="btn" onClick={handleBrowseFolder} type="button">
                <FolderOpen size={14} /> Chọn
              </button>
            </div>
          </div>

          <div className="field">
            <label>Số kết nối song song: {connections}</label>
            <input
              type="range"
              min={1}
              max={32}
              value={connections}
              onChange={(e) => setConnections(Number(e.target.value))}
            />
          </div>

          <div className="field">
            <label htmlFor="scheduled-at">Hẹn giờ bắt đầu (tuỳ chọn)</label>
            <div className="input-row">
              <input id="scheduled-at" className="input" type="datetime-local" value={scheduledAt}
                onChange={(e) => setScheduledAt(e.target.value)} />
              <button className="btn" type="button" disabled={!scheduledAt} onClick={() => setScheduledAt("")}>Xoá lịch</button>
            </div>
            <span className="video-hint">Theo giờ máy tính. Giữ ứng dụng chạy để tự bắt đầu khi đến hẹn.</span>
          </div>
          <div className="field">
            <label htmlFor="expected-sha256">SHA-256 mong đợi (tuỳ chọn)</label>
            <input id="expected-sha256" className="input hash-input" spellCheck={false} placeholder="64 ký tự hex hoặc sha256:..."
              value={expectedSha256} onChange={(e) => setExpectedSha256(e.target.value)} />
          </div>
          <div className="field">
            <button
              type="button"
              className="btn"
              style={{ alignSelf: "flex-start" }}
              onClick={() => setShowMirrors((prev) => !prev)}
            >
              {showMirrors ? "Ẩn Mirror URLs" : "+ Thêm Mirror URLs dự phòng"}
            </button>
            {showMirrors && (
              <textarea
                className="input hash-input"
                rows={3}
                placeholder="Mỗi dòng một URL mirror của cùng file..."
                value={mirrorsText}
                onChange={(e) => setMirrorsText(e.target.value)}
              />
            )}
          </div>
          {submitError && <div className="probe-box video-error" role="alert">{submitError}</div>}
          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={verifySha256}
              onChange={(e) => setVerifySha256(e.target.checked)}
            />
            Tính và lưu mã kiểm tra toàn vẹn SHA-256 sau khi tải xong
          </label>

          {headerCount > 0 && (
            <div style={{ fontSize: 11.5, color: "var(--accent)" }}>
              Kèm {headerCount} HTTP header từ trình duyệt (Cookie / Referer / User-Agent).
            </div>
          )}
        </div>

        <div className="modal-footer">
          <button className="btn" disabled={submitting || !url.trim()} onClick={() => handleSave(false)}>
            Thêm vào hàng đợi (Tạm dừng)
          </button>
          <button
            className="btn btn-primary"
            disabled={submitting || !url.trim()}
            onClick={() => handleSave(true)}
          >
            {scheduledAt ? "Hẹn giờ tải" : "Tải ngay"}
          </button>
        </div>
      </div>
    </div>
  );
};
