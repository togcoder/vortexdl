import React, { useEffect, useMemo, useState } from "react";
import { Trash2, X } from "lucide-react";
import { postActionLabel } from "./utils/utilities";
import { api } from "./api";
import { AddDownloadModal } from "./components/AddDownloadModal";
import { BatchModal } from "./components/BatchModal";
import { CapturedMediaModal } from "./components/CapturedMediaModal";
import { DownloadTable } from "./components/DownloadTable";
import { InspectorDrawer } from "./components/InspectorDrawer";
import { RefreshUrlModal } from "./components/RefreshUrlModal";
import { SettingsModal } from "./components/SettingsModal";
import { Sidebar, type CategoryFilter } from "./components/Sidebar";
import { Toolbar } from "./components/Toolbar";
import { VideoDownloadModal } from "./components/VideoDownloadModal";
import type {
  AddDownloadInput,
  AppSettings,
  BridgeStatus,
  CapturedMediaItem,
  TaskRecord,
  PostAction,
} from "./types";

const DEFAULT_SETTINGS: AppSettings = {
  ytdlp_path: "",
  ffmpeg_path: "",
  video_format: "bestvideo*+bestaudio/best",
  download_dir: "",
  default_connections: 8,
  max_concurrent_downloads: 3,
  global_speed_limit_kbps: 0,
  categorize_subfolders: true,
  close_to_tray: true,
  auto_resume_on_startup: false,
  bridge_port: 17171,
  post_action: "none", post_action_delay_secs: 60,
  clipboard_monitor: false, auto_extract: false, notify_on_complete: true,
  proxy_url: "",
};

const VIDEO_PAGE_RE =
  /^https?:\/\/([^/]*\.)?(youtube\.com|youtu\.be|tiktok\.com|bilibili\.com|twitch\.tv|vimeo\.com|dailymotion\.com|x\.com|twitter\.com|facebook\.com|fb\.watch)\//i;

function extractDroppedHttpUrl(raw: string): string | null {
  const m = raw.trim().match(/https?:\/\/[^\s"'<>]+/i);
  return m ? m[0] : null;
}

export const App: React.FC = () => {
  const [tasks, setTasks] = useState<TaskRecord[]>([]);
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [bridgeStatus, setBridgeStatus] = useState<BridgeStatus | null>(null);
  const [capturedMedia, setCapturedMedia] = useState<CapturedMediaItem[]>([]);
  const [clipboardUrl, setClipboardUrl] = useState<string | null>(null);
  const [postCountdown, setPostCountdown] = useState<{ action: PostAction; seconds: number } | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [networkOnline, setNetworkOnline] = useState(true);

  const [filter, setFilter] = useState<CategoryFilter>("all");
  const [search, setSearch] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [theme, setTheme] = useState<"dark" | "light">(() =>
    localStorage.getItem("vortexdl_theme") === "light" ? "light" : "dark"
  );

  const [addPrompt, setAddPrompt] = useState<Partial<AddDownloadInput> | null>(null);
  const [showAdd, setShowAdd] = useState(false);
  const [showVideo, setShowVideo] = useState(false);
  const [videoInitialUrl, setVideoInitialUrl] = useState<string | null>(null);
  const [showBatch, setShowBatch] = useState(false);
  const [showSettings, setShowSettings] = useState(false);
  const [showCaptured, setShowCaptured] = useState(false);
  const [refreshTask, setRefreshTask] = useState<TaskRecord | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<TaskRecord | null>(null);
  const [dragActive, setDragActive] = useState(false);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    localStorage.setItem("vortexdl_theme", theme);
  }, [theme]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let unlistenClipboard: (() => void) | undefined;
    let disposed = false;

    (async () => {
      try {
        const [initialTasks, loadedSettings, status, media] = await Promise.all([
          api.listTasks(),
          api.getSettings(),
          api.getBridgeStatus(),
          api.listCapturedMedia(),
        ]);
        setTasks(initialTasks);
        setSettings(loadedSettings);
        setBridgeStatus(status);
        setCapturedMedia(media);
        if (initialTasks.length > 0) setSelectedId(initialTasks[0].id);
      } catch (err) {
        console.error("Failed to initialize VortexDL state:", err);
      }

      unlistenClipboard = await api.subscribeClipboardUrl((url) => setClipboardUrl(url));
      unlisten = await api.subscribeEvents((ev) => {
        switch (ev.type) {
          case "task_added":
            setTasks((prev) => [ev.task, ...prev.filter((t) => t.id !== ev.task.id)]);
            setSelectedId(ev.task.id);
            break;
          case "task_updated":
            setTasks((prev) => prev.map((t) => (t.id === ev.task.id ? ev.task : t)));
            break;
          case "task_progress":
            setTasks((prev) =>
              prev.map((t) =>
                t.id === ev.id
                  ? {
                      ...t,
                      total_bytes: ev.snapshot.total_bytes,
                      downloaded_bytes: ev.snapshot.downloaded_bytes,
                      speed_bps: ev.snapshot.speed_bps,
                      active_connections: ev.snapshot.active_connections,
                      target_connections: ev.snapshot.target_connections,
                      resumable: ev.snapshot.resumable,
                      segments: ev.snapshot.segments,
                    }
                  : t
              )
            );
            break;
          case "task_removed":
            setTasks((prev) => prev.filter((t) => t.id !== ev.id));
            break;
          case "incoming_bridge_prompt":
            setAddPrompt(ev.input);
            setShowAdd(true);
            break;
          case "media_captured":
            setCapturedMedia((prev) => [ev.item, ...prev.filter((m) => m.url !== ev.item.url)]);
            break;
          case "network_status_changed":
            setNetworkOnline(ev.online);
            break;
          case "post_action_countdown":
            setPostCountdown({ action: ev.action, seconds: ev.seconds_remaining });
            break;
          case "post_action_cancelled":
            setPostCountdown(null);
            break;
          case "post_action_finished":
            setPostCountdown(null);
            if (ev.dry_run) setNotice(`Đã mô phỏng: ${postActionLabel[ev.action]}. Chưa thực hiện hành động nguồn.`);
            break;
          case "settings_updated":
            setSettings(ev.settings);
            break;
        }
      });
      if (disposed) { unlisten?.(); unlistenClipboard?.(); }
    })();

    return () => {
      disposed = true;
      unlisten?.();
      unlistenClipboard?.();
    };
  }, []);

  const openUrlSmart = (rawUrl: string) => {
    const clean = extractDroppedHttpUrl(rawUrl);
    if (!clean) return;
    if (VIDEO_PAGE_RE.test(clean)) {
      setVideoInitialUrl(clean);
      setShowVideo(true);
    } else {
      setAddPrompt({ url: clean });
      setShowAdd(true);
    }
  };

  const anyModalOpen =
    showAdd || showVideo || showBatch || showSettings || showCaptured || !!refreshTask || !!deleteTarget;

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "n") {
        e.preventDefault();
        setAddPrompt(null);
        setShowAdd(true);
      }
    };
    const onPaste = (e: ClipboardEvent) => {
      if (anyModalOpen) return;
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.tagName === "SELECT" || target.isContentEditable)) {
        return;
      }
      const text = e.clipboardData?.getData("text/plain") ?? "";
      if (extractDroppedHttpUrl(text)) {
        e.preventDefault();
        openUrlSmart(text);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("paste", onPaste);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("paste", onPaste);
    };
  }, [anyModalOpen]);

  const runAction = async (action: () => Promise<unknown>) => {
    try { await action(); } catch (error) { setNotice(String(error)); }
  };

  const filteredTasks = useMemo(() => {
    const q = search.trim().toLowerCase();
    return tasks.filter((t) => {
      if (filter === "active") {
        if (!["queued", "probing", "downloading", "waiting_for_network", "verifying"].includes(t.state.state)) {
          return false;
        }
      } else if (filter === "needs_refresh") {
        if (t.state.state !== "needs_refresh") return false;
      } else if (filter !== "all") {
        if (t.category !== filter) return false;
      }
      if (!q) return true;
      return (
        t.filename.toLowerCase().includes(q) ||
        t.url.toLowerCase().includes(q)
      );
    });
  }, [tasks, filter, search]);

  const selectedTask = useMemo(
    () => tasks.find((t) => t.id === selectedId) ?? null,
    [tasks, selectedId]
  );

  return (
    <div
      className="app-shell"
      onDragOver={(e) => {
        if (e.dataTransfer.types.includes("text/uri-list") || e.dataTransfer.types.includes("text/plain")) {
          e.preventDefault();
          setDragActive(true);
        }
      }}
      onDragLeave={(e) => {
        if (e.currentTarget.contains(e.relatedTarget as Node)) return;
        setDragActive(false);
      }}
      onDrop={(e) => {
        e.preventDefault();
        setDragActive(false);
        const raw = e.dataTransfer.getData("text/uri-list") || e.dataTransfer.getData("text/plain");
        if (raw) openUrlSmart(raw);
      }}
    >
      {dragActive && (
        <div className="drop-overlay">
          <div>Thả đường dẫn vào đây để thêm vào VortexDL</div>
        </div>
      )}
      <Sidebar
        tasks={tasks}
        filter={filter}
        onSelectFilter={setFilter}
        bridgeStatus={bridgeStatus}
        networkOnline={networkOnline}
        speedLimitKbps={settings.global_speed_limit_kbps}
        onChangeSpeedLimit={async (kbps) => {
          const updated = await api.setSpeedLimitKbps(kbps);
          setSettings(updated);
        }}
        capturedCount={capturedMedia.length}
        onOpenCapturedMedia={() => setShowCaptured(true)}
      />

      <div className="main-area">
        <Toolbar
          search={search}
          onSearchChange={setSearch}
          theme={theme}
          onToggleTheme={() => setTheme((prev) => (prev === "dark" ? "light" : "dark"))}
          onOpenAdd={() => {
            setAddPrompt(null);
            setShowAdd(true);
          }}
          onOpenVideo={() => {
            setVideoInitialUrl(null);
            setShowVideo(true);
          }}
          onOpenBatch={() => setShowBatch(true)}
          onResumeAll={() => api.resumeAll()}
          onPauseAll={() => api.pauseAll()}
          onClearCompleted={() => api.clearCompleted()}
          onOpenSettings={() => setShowSettings(true)}
        />

        {postCountdown && <div className="global-banner power-banner" role="status">
          <div><strong>{postActionLabel[postCountdown.action]} sau {postCountdown.seconds} giây</strong>
            <span>Hàng đợi đã hoàn tất. Hãy lưu công việc của bạn.</span></div>
          <button className="btn" onClick={() => runAction(() => api.triggerPostActionNow())}>Thực hiện ngay</button>
          <button className="btn btn-warning" onClick={() => runAction(async () => {
            await api.cancelPostAction(); setPostCountdown(null);
          })}>Huỷ</button>
        </div>}
        {clipboardUrl && <div className="global-banner" role="status">
          <div><strong>Đã phát hiện link trong clipboard</strong><span title={clipboardUrl}>{clipboardUrl}</span></div>
          <button className="btn btn-primary" onClick={() => {
            setAddPrompt({ url: clipboardUrl }); setShowAdd(true); setClipboardUrl(null);
          }}>Thêm</button><button className="btn" onClick={() => setClipboardUrl(null)}>Bỏ qua</button>
        </div>}
        {notice && <div className="global-banner" role="alert"><div>{notice}</div>
          <button className="btn" onClick={() => setNotice(null)}>Đóng</button></div>}

        <DownloadTable
          tasks={filteredTasks}
          selectedId={selectedId}
          onSelect={setSelectedId}
          onPause={(id) => api.pauseTask(id)}
          onResume={(id) => api.resumeTask(id)}
          onRefresh={(task) => setRefreshTask(task)}
          onOpenFile={(path) => api.openDownloadedFile(path)}
          onShowInFolder={(path) => api.showInFolder(path)}
          onDelete={(id) => {
            const target = tasks.find((t) => t.id === id) ?? null;
            setDeleteTarget(target);
          }}
          onCancelSchedule={(id) => runAction(() => api.scheduleTask(id, null))}
          onOpenAdd={() => {
            setAddPrompt(null);
            setShowAdd(true);
          }}
        />

        <InspectorDrawer
          task={selectedTask}
          onRefresh={(task) => setRefreshTask(task)}
          onShowInFolder={(path) => api.showInFolder(path)}
          onOpenExtracted={(path) => runAction(() => api.openDownloadedFile(path))}
        />
      </div>

      {showAdd && (
        <AddDownloadModal
          initialInput={addPrompt}
          settings={settings}
          onClose={() => setShowAdd(false)}
          onSubmit={async (input) => {
            await api.addDownload(input);
          }}
        />
      )}

      {showVideo && (
        <VideoDownloadModal
          initialUrl={videoInitialUrl ?? undefined}
          settings={settings}
          onClose={() => {
            setShowVideo(false);
            setVideoInitialUrl(null);
          }}
          onSubmit={async (input) => {
            await api.addVideoDownload(input);
          }}
          onSubmitPlaylist={async (items) => {
            await api.addPlaylistDownloads(items);
          }}
        />
      )}

      {deleteTarget && (
        <div className="modal-backdrop" onClick={() => setDeleteTarget(null)}>
          <div className="modal" style={{ width: "min(440px, 100%)" }} onClick={(e) => e.stopPropagation()}>
            <div className="modal-header">
              <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                <Trash2 size={15} /> Xoá tác vụ tải xuống
              </span>
              <button className="btn btn-icon" onClick={() => setDeleteTarget(null)}>
                <X size={14} />
              </button>
            </div>
            <div className="modal-body">
              <div>
                Bạn muốn xoá <strong>{deleteTarget.filename}</strong> khỏi danh sách?
              </div>
              <div style={{ fontSize: 12, color: "var(--text-muted)" }}>
                Chọn <strong>Xoá kèm file</strong> nếu muốn dọn luôn file đã tải hoặc file tạm `.part` trên ổ đĩa.
              </div>
            </div>
            <div className="modal-footer">
              <button className="btn" onClick={() => setDeleteTarget(null)}>
                Huỷ
              </button>
              <button
                className="btn"
                onClick={async () => {
                  const id = deleteTarget.id;
                  setDeleteTarget(null);
                  await runAction(() => api.removeTask(id, false));
                }}
              >
                Chỉ xoá khỏi danh sách
              </button>
              <button
                className="btn btn-danger"
                onClick={async () => {
                  const id = deleteTarget.id;
                  setDeleteTarget(null);
                  await runAction(() => api.removeTask(id, true));
                }}
              >
                Xoá kèm file trên ổ đĩa
              </button>
            </div>
          </div>
        </div>
      )}

      {refreshTask && (
        <RefreshUrlModal
          task={refreshTask}
          onClose={() => setRefreshTask(null)}
          onConfirm={async (id, newUrl) => {
            await api.refreshTaskUrl(id, newUrl, null);
          }}
        />
      )}

      {showBatch && (
        <BatchModal
          defaultConnections={settings.default_connections}
          onClose={() => setShowBatch(false)}
          onSubmit={async (pattern, connections, autoStart) => {
            await api.addBatchDownloads(pattern, connections, autoStart);
          }}
        />
      )}

      {showSettings && (
        <SettingsModal
          settings={settings}
          onClose={() => setShowSettings(false)}
          onSave={async (updated) => {
            const saved = await api.updateSettings(updated);
            setSettings(saved);
          }}
        />
      )}

      {showCaptured && (
        <CapturedMediaModal
          items={capturedMedia}
          onClose={() => setShowCaptured(false)}
          onDownload={(item) => {
            setShowCaptured(false);
            setAddPrompt({
              url: item.url,
              headers: item.headers,
              auto_start: true,
            });
            setShowAdd(true);
          }}
        />
      )}
    </div>
  );
};
