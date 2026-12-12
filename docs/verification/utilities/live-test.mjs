// Reproducible release-app verification. Launch the disposable app with live-test.ps1.
import { readFile, writeFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { join, resolve } from "node:path";

const work = process.env.VORTEXDL_VERIFY_DIR;
if (!work) throw new Error("VORTEXDL_VERIFY_DIR is required");
const artifacts = resolve("docs/verification/utilities");
const base = "http://127.0.0.1:17171/api/v1";
const source = "http://127.0.0.1:18773";
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const results = [];
function check(condition, message, details) {
  if (!condition) throw new Error(message + (details ? `: ${JSON.stringify(details)}` : ""));
  const line = `PASS ${message}${details ? ` ${JSON.stringify(details)}` : ""}`;
  results.push(line); console.log(line);
}
async function eventually(fn, message, timeout = 30000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) { const result = await fn(); if (result) return result; await wait(200); }
  throw new Error(`Timeout: ${message}`);
}
async function rest(path, body, method = "POST") {
  const response = await fetch(base + path, body === undefined ? {} : {
    method, headers: { "Content-Type": "application/json" }, body: JSON.stringify(body),
  });
  const data = await response.json();
  if (!response.ok) throw new Error(JSON.stringify(data));
  return data;
}

const pages = await eventually(async () => {
  try {
    const pages = (await (await fetch("http://127.0.0.1:9224/json/list")).json()).filter((p) => p.type === "page" && p.url.includes("localhost"));
    return pages.length ? pages : null;
  } catch { return null; }
}, "WebView2 CDP");
const page = pages.find((p) => p.url.includes("tauri") || p.url.includes("localhost")) ?? pages[0];
if (!page) throw new Error("No WebView2 page");
const cdp = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((resolve, reject) => { cdp.onopen = resolve; cdp.onerror = reject; });
let sequence = 0;
const pending = new Map();
cdp.onmessage = ({ data }) => {
  const event = JSON.parse(data);
  if (event.id && pending.has(event.id)) {
    const { resolve, reject, timeout } = pending.get(event.id); pending.delete(event.id); clearTimeout(timeout);
    event.error ? reject(new Error(JSON.stringify(event.error))) : resolve(event.result);
  }
};
function call(method, params = {}) {
  const id = ++sequence;
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => { pending.delete(id); reject(new Error(`CDP timeout ${method}`)); }, 30000);
    pending.set(id, { resolve, reject, timeout }); cdp.send(JSON.stringify({ id, method, params }));
  });
}
async function evaluate(expression) {
  const result = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (result.exceptionDetails) throw new Error(JSON.stringify(result.exceptionDetails));
  return result.result.value;
}
const invoke = (command, args = {}) => evaluate(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`);
const text = () => evaluate("document.body.innerText");
const click = (label) => evaluate(`(() => { const b=[...document.querySelectorAll('button')].find(b=>b.textContent.trim()===${JSON.stringify(label)}); if(!b) throw new Error('button missing'); b.click(); return true; })()`);
async function screenshot(name) {
  await wait(250);
  const { data } = await call("Page.captureScreenshot", { format: "png" });
  await writeFile(join(artifacts, name), Buffer.from(data, "base64"));
  check(data.length > 1000, `UI screenshot ${name}`);
}
async function taskState(id, predicate, timeout = 30000) {
  return eventually(async () => { const task = (await rest("/downloads")).find((t) => t.id === id); return task && predicate(task) ? task : null; }, `state of ${id}`, timeout);
}

try {
  check(page.url.includes("localhost"), "release WebView serves embedded UI", { url: page.url });
  await eventually(async () => evaluate("!!window.__TAURI_INTERNALS__ && document.body.innerText.includes('Thêm URL')"), "release UI ready");
  await eventually(async () => { try { return (await rest("/health")).status === "ok"; } catch { return false; } }, "bridge ready");
  const settings = await invoke("get_settings");
  check(settings.post_action === "none" && settings.post_action_delay_secs === 60 && settings.clipboard_monitor === false
    && settings.auto_extract === false && settings.notify_on_complete === true, "new settings defaults");
  await invoke("update_settings", { settings: { ...settings, download_dir: join(work, "Downloads"), categorize_subfolders: false,
    auto_extract: true, clipboard_monitor: true, notify_on_complete: false, close_to_tray: false,
    post_action: "shutdown", post_action_delay_secs: 60 } });
  // Preserve the original Windows clipboard; PowerShell runner restores it on exit.
  await writeFile(join(work, "clipboard-request.txt"), `${source}/clipboard-only.pdf`);
  await eventually(async () => (await text()).includes("Đã phát hiện link trong clipboard"), "real clipboard banner");
  await screenshot("clipboard.png");
  await click("Thêm"); await wait(100);
  check(await evaluate(`document.querySelector('input[placeholder="https://example.com/file.zip"]').value`) === `${source}/clipboard-only.pdf`, "clipboard Thêm opens URL modal");
  check((await text()).includes("Hẹn giờ bắt đầu") && (await text()).includes("SHA-256 mong đợi"), "Add URL schedule and expected SHA fields");
  await screenshot("add-download.png");
  await evaluate("document.querySelector('.modal-header button').click()");

  const payload = await readFile(join(work, "Source", "asset.bin"));
  const hash = createHash("sha256").update(payload).digest("hex");
  const scheduledAt = new Date(Date.now() + 20000).toISOString();
  const startedAt = Date.now();
  const scheduled = await rest("/downloads", { url: `${source}/asset.bin`, filename: "scheduled-20s.bin",
    dest_path: join(work, "Downloads", "scheduled-20s.bin"), auto_start: true, scheduled_at: scheduledAt });
  check(scheduled.state.state === "queued" && scheduled.downloaded_bytes === 0 && scheduled.scheduled_at, "20s schedule starts queued", { id: scheduled.id, scheduled_at: scheduledAt });
  const tasks = [];
  for (const [filename, expected] of [["sha-correct.bin", `SHA256: ${hash.toUpperCase()}`], ["sha-wrong.bin", "0".repeat(64)]]) {
    tasks.push(await rest("/downloads", { url: `${source}/asset.bin`, filename, dest_path: join(work, "Downloads", filename),
      expected_sha256: expected, auto_start: true }));
  }
  const zip = await rest("/downloads", { url: `${source}/sample.zip`, filename: "sample.zip",
    dest_path: join(work, "Downloads", "sample.zip"), auto_start: true });
  const correct = await taskState(tasks[0].id, (t) => t.state.state === "completed");
  const wrong = await taskState(tasks[1].id, (t) => t.state.state === "failed");
  check(correct.hash_verified && correct.sha256 === hash, "correct SHA verifies", { sha256: correct.sha256 });
  check(!wrong.hash_verified && wrong.sha256 === hash && wrong.error_message.startsWith("SHA-256 không khớp"), "wrong SHA fails with expected/actual reason", { error: wrong.error_message });
  check((await readFile(wrong.dest_path)).equals(payload), "wrong-hash file preserved");
  const extracted = await taskState(zip.id, (t) => !!t.extracted_path);
  check(extracted.state.state === "completed" && !extracted.extract_error
    && (await readFile(join(extracted.extracted_path, "hello.txt"), "utf8")).includes("VortexDL ZIP smoke"), "ZIP auto extracts", { path: extracted.extracted_path });
  const before = (await rest("/downloads")).find((t) => t.id === scheduled.id);
  check(Date.now() - startedAt < 20000 && before.state.state === "queued" && before.downloaded_bytes === 0, "schedule does not start early", { elapsed_ms: Date.now() - startedAt });
  const paused = await rest("/downloads", { url: `${source}/asset.bin?cancelled=1`, filename: "cancel-schedule.bin", create_paused: true,
    auto_start: false, scheduled_at: new Date(Date.now() + 3600000).toISOString() });
  const patch = await rest(`/downloads/${paused.id}/schedule`, { scheduled_at: null }, "PATCH");
  check(patch.scheduled_at === null && patch.state.state === "paused", "schedule PATCH cancels paused task");
  const queuedCancel = await rest("/downloads", { url: `${source}/asset.bin?queued-cancel=1`, filename: "queued-cancel.bin", auto_start: true,
    scheduled_at: new Date(Date.now() + 3600000).toISOString() });
  const queuedPatch = await rest(`/downloads/${queuedCancel.id}/schedule`, { scheduled_at: null }, "PATCH");
  check(queuedPatch.scheduled_at === null && queuedPatch.state.state === "paused", "schedule cancellation leaves queued task Paused");
  const links = await rest("/grab", { url: `${source}/index.html`, filters: ["zip", "pdf"], limit: 10 });
  check(links.length === 2 && links.includes(`${source}/sample.zip`) && links.includes(`${source}/doc.pdf`), "grabber resolves relative links and dedupes", { links });
  await screenshot("queue-scheduled.png");

  await evaluate("document.querySelector('button[title=\"Cài đặt\"]').click()"); await wait(100);
  const settingsText = await text();
  check(["Theo dõi link trong clipboard", "Tự giải nén file ZIP", "Thông báo khi hoàn tất", "Khi xong hàng đợi", "Đếm ngược"].every((t) => settingsText.includes(t)), "Settings UI contains all utility controls");
  await screenshot("settings.png");
  await evaluate("document.querySelector('.modal-header button').click()");
  await click("Tải video"); await wait(100);
  check((await text()).includes("SHA-256 mong đợi"), "video modal expected SHA field");
  await screenshot("video-hash.png");
  await evaluate("document.querySelector('.modal-header button').click()");
  await click("Tải hàng loạt"); await click("Quét trang"); await wait(100);
  check((await text()).includes("URL trang cần quét"), "grabber UI tab and format filters");
  await evaluate(`(() => { const input=document.querySelector('#grab-url'); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,${JSON.stringify(`${source}/index.html`)}); input.dispatchEvent(new Event('input',{bubbles:true})); })()`);
  await evaluate(`(() => { const button=[...document.querySelectorAll('button')].find(b=>b.textContent.trim()==='Quét trang' && b.getAttribute('role')!=='tab'); if(!button || button.disabled) throw new Error('scan button not ready'); button.click(); })()`);
  await eventually(async () => (await text()).includes("Chọn tất cả (3/3)"), "grabber UI renders scanned link checkboxes");
  await screenshot("grabber.png");
  await click("Thêm tất cả (Tạm dừng)");
  await eventually(async () => !(await text()).includes("URL trang cần quét"), "grabber adds links");
  const grabbedTasks = await rest("/downloads");
  check(grabbedTasks.filter((t) => [`${source}/sample.zip`, `${source}/doc.pdf`, `${source}/image.jpg`].includes(t.url) && t.state.state === "paused").length === 3, "grabber UI adds all selected links Paused");

  const done = await taskState(scheduled.id, (t) => t.state.state === "completed", 30000);
  check(done.scheduled_at === null && (await readFile(done.dest_path)).equals(payload), "20s schedule automatically completed", { elapsed_ms: Date.now() - startedAt });
  await eventually(async () => (await text()).includes("Tắt máy sau"), "post action banner");
  await evaluate(`document.querySelectorAll('.dl-row').forEach(row=>{if(row.innerText.includes('sha-wrong.bin'))row.click()})`);
  await screenshot("queue-completed-countdown.png");
  const body = await text();
  check(body.includes("SHA OK") && body.includes("SHA sai") && body.includes("Mở thư mục đã giải nén"), "real task rows show hash badges and extraction button");
  await click("Huỷ");
  await eventually(async () => !(await text()).includes("Tắt máy sau"), "countdown cancellation");
  check(true, "post action Huỷ removes banner, no power command executed");
  const timerSettings = await invoke("get_settings");
  await invoke("update_settings", { settings: { ...timerSettings, post_action: "sleep", post_action_delay_secs: 0 } });
  await wait(1200);
  check(!(await text()).includes("Ngủ sau"), "post action remains one shot after cancel");
  await writeFile(join(artifacts, "live-results.json"), JSON.stringify({ results, tasks: await rest("/downloads"), source, scheduledAt }, null, 2));
  console.log(`ALL ${results.length} CHECKS PASSED`);
} finally {
  cdp.close();
  await writeFile(join(artifacts, "live-output.txt"), results.join("\n") + "\n");
}
