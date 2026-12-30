<p align="center">
  <img src="docs/images/hero.png" alt="VortexDL. The network drops, the download does not: finished bytes stay on disk, the download picks up where it stopped, then the SHA-256 is checked." width="100%">
</p>

[![test](https://github.com/togcoder/vortexdl/actions/workflows/test.yml/badge.svg)](https://github.com/togcoder/vortexdl/actions/workflows/test.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

**English** | [Tiếng Việt](README.vi.md)

Most download managers give up after a fixed number of retries. Close the laptop lid, change VPN or wait for the router to restart, and a file that was 90% done becomes a failed one.

VortexDL treats a lost connection as something to wait out. It keeps every finished byte, listens for the network to come back, and carries on from there. The engine is written in Rust, with a Windows desktop app and a browser extension on top.

## What happens when things go wrong

| What goes wrong | What VortexDL does | Covered by a test |
| :--- | :--- | :--- |
| The connection drops mid-file | Waits without giving up, then continues from the saved position | `auto_resumes_after_mid_download_network_outage` |
| The network comes back | Resumes at once instead of sitting out the retry timer | `network_wakeup_resumes_waiting_download_immediately` |
| The link expires (401, 403, 410) | Saves its place and asks for a fresh link, then checks it is the same file | `expired_link_403_triggers_needs_refresh_and_resumes_seamlessly` |
| The server says "too many requests" | Halves its connections, honours `Retry-After`, recovers gradually | `rate_limit_429_scales_down_and_completes` |
| The app closes mid-download | Restarts from the checkpoint on disk | `pause_and_cold_restart_from_checkpoint` |
| The file arrives damaged | Compares it with the SHA-256 you expect and flags a mismatch | `expected_hash_enables_hashing_rejects_mismatch_and_preserves_both_files` |

These tests run against a local server that misbehaves on purpose. The resume tests compare the finished file's SHA-256 with the original.

## The app

![The VortexDL window with a finished video download and a paused file](docs/verification/final-ui/video-task-completed.png)

- **Fast on ordinary servers.** A file is split into segments, each on its own TCP connection. When one worker finishes early, it takes over part of a slower one.
- **Video.** Paste a page link and pick a format, with subtitles, playlists and MP3 extraction. This part uses [yt-dlp](https://github.com/yt-dlp/yt-dlp) and ffmpeg.
- **Browser extension** for Chrome, Edge and Brave. It spots media on the page and sends it to the app, or refreshes an expired link.
- **Queue.** Schedules, speed limits, batch patterns such as `[01..50]`, a link grabber for static pages, ZIP extraction, and shutdown or sleep when the queue is empty.
- **Closed to web pages.** The local bridge the extension talks to rejects requests that come from websites.

## Build it

VortexDL is young: there is no ready-made installer yet, and the interface is in Vietnamese. You need [Rust](https://rustup.rs) and [Node.js](https://nodejs.org) on Windows.

```powershell
git clone https://github.com/togcoder/vortexdl
cd vortexdl
powershell -ExecutionPolicy Bypass -File scripts\build.ps1
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

The installer script works for the current user only and adds an entry under Apps & features, so it uninstalls like any other program. For the extension, open `chrome://extensions`, turn on Developer mode, choose **Load unpacked** and pick `extensions/browser-mv3`.

You can also use the engine from the command line:

```powershell
cargo run -p vortex-cli -- inspect https://example.com/file.zip
cargo run -p vortex-cli -- download https://example.com/file.zip -o file.zip -c 8
```

## How it is put together

```mermaid
flowchart LR
  X[Browser extension] -->|local bridge| S
  D[Desktop app<br>Tauri and React] --> S[vortex-service<br>queue, SQLite, network monitor]
  S --> C[vortex-core<br>segments, checkpoints, retry policy]
  L[Command line] --> C
  S --> Y[yt-dlp and ffmpeg]
```

| Read next (in Vietnamese) | |
| :--- | :--- |
| [Resilience spec](docs/architecture/RESILIENCE_SPEC.md) | The state machine behind the table above |
| [Architecture](docs/architecture/ARCHITECTURE.md) | Layers and the bridge API |
| [Study of nine download managers](docs/research/OSS_TEARDOWN_MATRIX.md) | What was worth learning, and what to avoid |
| [Roadmap](docs/architecture/ROADMAP.md) | What comes next. BitTorrent is planned and not built yet |

## License

[MIT](LICENSE). Download only what you have the right to.
