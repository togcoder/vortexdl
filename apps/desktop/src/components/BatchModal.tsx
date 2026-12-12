import React, { useEffect, useState } from "react";
import { X } from "lucide-react";
import { api } from "../api";

interface BatchModalProps {
  defaultConnections: number;
  onClose: () => void;
  onSubmit: (pattern: string, connections: number, autoStart: boolean) => Promise<void>;
}
const FORMATS = ["zip", "rar", "7z", "mp4", "mp3", "pdf", "jpg", "png"];

export const BatchModal: React.FC<BatchModalProps> = ({ defaultConnections, onClose, onSubmit }) => {
  const [tab, setTab] = useState<"wildcard" | "grab">("wildcard");
  const [pattern, setPattern] = useState("https://example.com/archive-[01..05].zip");
  const [preview, setPreview] = useState<string[]>([]);
  const [pageUrl, setPageUrl] = useState("");
  const [filters, setFilters] = useState(["zip", "mp4", "pdf", "jpg"]);
  const [links, setLinks] = useState<string[]>([]);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [limit, setLimit] = useState(100);
  const [scanning, setScanning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [connections, setConnections] = useState(defaultConnections);
  const [submitting, setSubmitting] = useState(false);
  const [added, setAdded] = useState(0);

  useEffect(() => {
    if (tab !== "wildcard") return;
    let alive = true;
    const timer = setTimeout(async () => {
      try {
        const urls = await api.expandBatchPreview(pattern);
        if (alive) { setPreview(urls); setError(null); }
      } catch (err) { if (alive) { setPreview([]); setError(String(err)); } }
    }, 200);
    return () => { alive = false; clearTimeout(timer); };
  }, [pattern, tab]);

  const scan = async () => {
    setScanning(true); setError(null); setLinks([]); setSelected(new Set());
    try {
      const found = await api.scanSiteLinks(pageUrl.trim(), filters, limit);
      setLinks(found); setSelected(new Set(found));
      if (!found.length) setError("Không tìm thấy link theo định dạng đã chọn.");
    } catch (err) { setError(String(err)); }
    finally { setScanning(false); }
  };

  const handleRun = async (autoStart: boolean) => {
    setSubmitting(true); setError(null); setAdded(0);
    try {
      if (tab === "wildcard") await onSubmit(pattern, connections, autoStart);
      else {
        // Remove each successful URL so retrying after an error cannot enqueue duplicates.
        for (const url of links.filter((link) => selected.has(link))) {
          await api.addDownload({ url, connections, auto_start: autoStart, create_paused: !autoStart });
          setLinks((prev) => prev.filter((link) => link !== url));
          setSelected((prev) => { const next = new Set(prev); next.delete(url); return next; });
          setAdded((prev) => prev + 1);
        }
      }
      onClose();
    } catch (err) { setError(String(err)); }
    finally { setSubmitting(false); }
  };
  const count = tab === "wildcard" ? preview.length : selected.size;

  return <div className="modal-backdrop" onClick={submitting || scanning ? undefined : onClose}>
    <div className="modal" role="dialog" aria-modal="true" aria-label="Tải hàng loạt" onClick={(e) => e.stopPropagation()}>
      <div className="modal-header"><span>Tải hàng loạt</span>
        <button className="btn btn-icon" disabled={submitting || scanning} aria-label="Đóng" onClick={onClose}><X size={14} /></button>
      </div>
      <div className="modal-body">
        <div className="batch-tabs" role="tablist">
          <button className={`btn ${tab === "wildcard" ? "active" : ""}`} role="tab" aria-selected={tab === "wildcard"}
            disabled={submitting || scanning} onClick={() => { setTab("wildcard"); setError(null); }}>Wildcard</button>
          <button className={`btn ${tab === "grab" ? "active" : ""}`} role="tab" aria-selected={tab === "grab"}
            disabled={submitting || scanning} onClick={() => { setTab("grab"); setError(null); }}>Quét trang</button>
        </div>
        {tab === "wildcard" ? <>
          <div className="field"><label htmlFor="batch-pattern">Mẫu URL (hỗ trợ [01..20], [1..10:2], [a..f])</label>
            <input id="batch-pattern" className="input" value={pattern} onChange={(e) => setPattern(e.target.value)} disabled={submitting} /></div>
          <div className="probe-box grab-results"><strong>Xem trước ({preview.length} liên kết):</strong>
            {preview.slice(0, 15).map((url) => <div className="tool-path" key={url}>{url}</div>)}
            {preview.length > 15 && <span>... và {preview.length - 15} link khác</span>}
          </div>
        </> : <>
          <div className="field"><label htmlFor="grab-url">URL trang cần quét</label>
            <input id="grab-url" className="input" type="url" placeholder="https://example.com/downloads" value={pageUrl}
              disabled={scanning || submitting} onChange={(e) => setPageUrl(e.target.value)} /></div>
          <div className="format-filters">{FORMATS.map((format) => <label className="checkbox-row" key={format}>
            <input type="checkbox" checked={filters.includes(format)} disabled={scanning || submitting}
              onChange={(e) => setFilters((prev) => e.target.checked ? [...prev, format] : prev.filter((f) => f !== format))} />{format}
          </label>)}</div>
          <div className="input-row">
            <div className="field" style={{ flex: 1 }}><label htmlFor="grab-limit">Tối đa liên kết (1–500)</label>
              <input id="grab-limit" className="input" type="number" min={1} max={500} value={limit} disabled={scanning || submitting}
                onChange={(e) => setLimit(Math.max(1, Math.min(500, Number(e.target.value))))} /></div>
            <button className="btn" disabled={scanning || submitting || !pageUrl.trim()} onClick={scan}>
              {scanning ? "Đang quét..." : "Quét trang"}</button>
          </div>
          <span className="video-hint">Quét href/src trong HTML tĩnh, không chạy JavaScript. Bỏ chọn mọi định dạng để lấy tất cả link HTTP(S).</span>
          {!!links.length && <div className="probe-box grab-results">
            <label className="checkbox-row"><input type="checkbox" checked={selected.size === links.length} disabled={submitting}
              onChange={(e) => setSelected(e.target.checked ? new Set(links) : new Set())} />Chọn tất cả ({selected.size}/{links.length})</label>
            {links.map((url) => <label key={url} className="checkbox-row tool-path"><input type="checkbox" checked={selected.has(url)} disabled={submitting}
              onChange={(e) => setSelected((prev) => { const next = new Set(prev); if (e.target.checked) next.add(url); else next.delete(url); return next; })} />{url}</label>)}
          </div>}
        </>}
        <div className="field"><label>Số kết nối mỗi file: {connections}</label>
          <input type="range" min={1} max={16} value={connections} disabled={submitting}
            onChange={(e) => setConnections(Number(e.target.value))} /></div>
        {submitting && tab === "grab" && <div role="status">Đã thêm {added} liên kết...</div>}
        {error && <div className="probe-box video-error" role="alert">{error}</div>}
      </div>
      <div className="modal-footer">
        <button className="btn" disabled={submitting || scanning || !count} onClick={() => handleRun(false)}>Thêm tất cả (Tạm dừng)</button>
        <button className="btn btn-primary" disabled={submitting || scanning || !count} onClick={() => handleRun(true)}>Tải tất cả ({count})</button>
      </div>
    </div>
  </div>;
};
