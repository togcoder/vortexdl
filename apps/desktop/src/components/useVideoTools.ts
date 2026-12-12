import { useEffect, useState } from "react";
import { api } from "../api";
import type { VideoToolsProgress, VideoToolStatus } from "../types";
import { formatBytes } from "../utils/format";

export function useVideoTools() {
  const [status, setStatus] = useState<VideoToolStatus | null>(null);
  const [progress, setProgress] = useState<VideoToolsProgress | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const refresh = async () => {
    try {
      setError(null);
      const result = await api.getVideoToolStatus();
      setStatus(result);
    } catch (err) { setError(String(err)); }
  };

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    api.getVideoToolStatus().then((value) => { if (!disposed) setStatus(value); })
      .catch((err) => { if (!disposed) setError(String(err)); });
    api.subscribeVideoToolsProgress((value) => { if (!disposed) setProgress(value); })
      .then((stop) => { if (disposed) stop(); else unlisten = stop; })
      .catch((err) => { if (!disposed) setError(String(err)); });
    return () => { disposed = true; unlisten?.(); };
  }, []);

  const install = async () => {
    setBusy(true);
    setError(null);
    setProgress({ downloaded: 0, total: 0, stage: "yt-dlp" });
    try { setStatus(await api.downloadVideoTools()); }
    catch (err) { setError(String(err)); }
    finally { setBusy(false); }
  };

  const progressLabel = progress && progress.stage !== "completed"
    ? `${progress.stage}: ${formatBytes(progress.downloaded)}${progress.total > 0 ? ` / ${formatBytes(progress.total)} (${Math.min(100, progress.downloaded / progress.total * 100).toFixed(0)}%)` : " — đang chuẩn bị..."}`
    : null;

  return { status, progress, progressLabel, busy, error, refresh, install };
}
