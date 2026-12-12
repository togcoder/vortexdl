import React from "react";
import {
  Archive,
  Film,
  FileText,
  FolderKanban,
  Gauge,
  Image as ImageIcon,
  Layers,
  Magnet,
  Music,
  Package,
  Radio,
} from "lucide-react";
import type { BridgeStatus, Category, TaskRecord } from "../types";
import { categoryLabel } from "../utils/format";

export type CategoryFilter = "all" | "active" | "needs_refresh" | Category;

interface SidebarProps {
  tasks: TaskRecord[];
  filter: CategoryFilter;
  onSelectFilter: (f: CategoryFilter) => void;
  bridgeStatus: BridgeStatus | null;
  networkOnline: boolean;
  speedLimitKbps: number;
  onChangeSpeedLimit: (kbps: number) => void;
  capturedCount: number;
  onOpenCapturedMedia: () => void;
}

const CATEGORIES: Array<{ id: Category; icon: React.ReactNode }> = [
  { id: "video", icon: <Film size={15} /> },
  { id: "audio", icon: <Music size={15} /> },
  { id: "archive", icon: <Archive size={15} /> },
  { id: "program", icon: <Package size={15} /> },
  { id: "document", icon: <FileText size={15} /> },
  { id: "image", icon: <ImageIcon size={15} /> },
  { id: "torrent", icon: <Magnet size={15} /> },
  { id: "other", icon: <FolderKanban size={15} /> },
];

export const Sidebar: React.FC<SidebarProps> = ({
  tasks,
  filter,
  onSelectFilter,
  bridgeStatus,
  networkOnline,
  speedLimitKbps,
  onChangeSpeedLimit,
  capturedCount,
  onOpenCapturedMedia,
}) => {
  const activeCount = tasks.filter((t) =>
    ["queued", "probing", "downloading", "waiting_for_network", "verifying"].includes(t.state.state)
  ).length;
  const refreshCount = tasks.filter((t) => t.state.state === "needs_refresh").length;

  const countByCat = (cat: Category) => tasks.filter((t) => t.category === cat).length;

  return (
    <aside className="sidebar">
      <div className="brand">
        <div className="brand-mark">V</div>
        <div>
          <div className="brand-title">VortexDL</div>
          <div className="brand-sub">Resilient Engine v0.1</div>
        </div>
      </div>

      <div>
        <div className="nav-section-title">Trạng thái</div>
        <div className="nav-list">
          <button
            className={`nav-item ${filter === "all" ? "active" : ""}`}
            onClick={() => onSelectFilter("all")}
          >
            <span className="nav-item-left">
              <Layers size={15} /> Tất cả
            </span>
            <span className="badge-count">{tasks.length}</span>
          </button>
          <button
            className={`nav-item ${filter === "active" ? "active" : ""}`}
            onClick={() => onSelectFilter("active")}
          >
            <span className="nav-item-left">
              <Gauge size={15} /> Đang tải
            </span>
            <span className="badge-count">{activeCount}</span>
          </button>
          <button
            className={`nav-item ${filter === "needs_refresh" ? "active" : ""}`}
            onClick={() => onSelectFilter("needs_refresh")}
          >
            <span className="nav-item-left">
              <Radio size={15} /> Cần gia hạn
            </span>
            <span className="badge-count">{refreshCount}</span>
          </button>
        </div>
      </div>

      <div style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}>
        <div className="nav-section-title">Danh mục</div>
        <div className="nav-list">
          {CATEGORIES.map((c) => (
            <button
              key={c.id}
              className={`nav-item ${filter === c.id ? "active" : ""}`}
              onClick={() => onSelectFilter(c.id)}
            >
              <span className="nav-item-left">
                {c.icon} {categoryLabel(c.id)}
              </span>
              <span className="badge-count">{countByCat(c.id)}</span>
            </button>
          ))}
        </div>
      </div>

      <div className="sidebar-footer">
        <button className="btn" style={{ justifyContent: "space-between" }} onClick={onOpenCapturedMedia}>
          <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
            <Film size={14} /> Media trình duyệt
          </span>
          <span className="badge-count">{capturedCount}</span>
        </button>

        <div className="field" style={{ gap: 4 }}>
          <label style={{ fontSize: 11 }}>Giới hạn tốc độ toàn cục</label>
          <select
            className="select"
            value={speedLimitKbps}
            onChange={(e) => onChangeSpeedLimit(Number(e.target.value))}
          >
            <option value={0}>Không giới hạn</option>
            <option value={512}>512 KiB/s</option>
            <option value={2048}>2 MiB/s</option>
            <option value={5120}>5 MiB/s</option>
            <option value={10240}>10 MiB/s</option>
            <option value={25600}>25 MiB/s</option>
          </select>
        </div>

        <div className="status-card">
          <div className="status-row">
            <span>Mạng OS</span>
            <span style={{ display: "inline-flex", alignItems: "center", gap: 5 }}>
              <span className={`dot ${networkOnline ? "online" : "offline"}`} />
              {networkOnline ? "Online" : "Offline"}
            </span>
          </div>
          <div className="status-row">
            <span>Bridge MV3</span>
            <span style={{ fontFamily: "var(--font-mono)" }}>
              127.0.0.1:{bridgeStatus?.port ?? 17171}
            </span>
          </div>
        </div>
      </div>
    </aside>
  );
};
