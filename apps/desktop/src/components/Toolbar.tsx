import React from "react";
import {
  Film,
  Layers,
  Moon,
  Pause,
  Play,
  Plus,
  Search,
  Settings,
  Sun,
  Trash2,
} from "lucide-react";

interface ToolbarProps {
  search: string;
  onSearchChange: (q: string) => void;
  theme: "dark" | "light";
  onToggleTheme: () => void;
  onOpenAdd: () => void;
  onOpenBatch: () => void;
  onOpenVideo: () => void;
  onResumeAll: () => void;
  onPauseAll: () => void;
  onClearCompleted: () => void;
  onOpenSettings: () => void;
}

export const Toolbar: React.FC<ToolbarProps> = ({
  search,
  onSearchChange,
  theme,
  onToggleTheme,
  onOpenAdd,
  onOpenBatch,
  onOpenVideo,
  onResumeAll,
  onPauseAll,
  onClearCompleted,
  onOpenSettings,
}) => {
  return (
    <header className="toolbar">
      <button className="btn btn-primary" onClick={onOpenAdd} title="Ctrl+N">
        <Plus size={15} /> Thêm URL
      </button>
      <button className="btn" onClick={onOpenVideo}><Film size={14} /> Tải video</button>
      <button className="btn" onClick={onOpenBatch}>
        <Layers size={14} /> Tải hàng loạt
      </button>
      <button className="btn" onClick={onResumeAll}>
        <Play size={14} /> Tiếp tục tất cả
      </button>
      <button className="btn" onClick={onPauseAll}>
        <Pause size={14} /> Tạm dừng tất cả
      </button>
      <button className="btn" onClick={onClearCompleted}>
        <Trash2 size={14} /> Dọn mục đã xong
      </button>

      <div className="search-box">
        <Search size={14} color="var(--text-muted)" />
        <input
          placeholder="Tìm theo tên file hoặc URL..."
          value={search}
          onChange={(e) => onSearchChange(e.target.value)}
        />
      </div>

      <button className="btn btn-icon" onClick={onToggleTheme} title="Đổi giao diện Sáng/Tối">
        {theme === "dark" ? <Sun size={15} /> : <Moon size={15} />}
      </button>
      <button className="btn btn-icon" onClick={onOpenSettings} title="Cài đặt">
        <Settings size={15} />
      </button>
    </header>
  );
};
