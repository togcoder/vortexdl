export function normalizeExpectedHash(raw: string): string | undefined {
  const hash = raw.trim().toLowerCase().replace(/^sha256:\s*/, "");
  if (!hash) return undefined;
  if (!/^[a-f0-9]{64}$/.test(hash)) throw new Error("SHA-256 phải gồm đúng 64 ký tự hex (0-9, a-f).");
  return hash;
}

export function toDatetimeLocal(iso?: string | null): string {
  if (!iso) return "";
  const date = new Date(iso);
  if (!Number.isFinite(date.getTime())) return "";
  return new Date(date.getTime() - date.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
}

export function formatSchedule(iso: string): string {
  const date = new Date(iso);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(date.getHours())}:${pad(date.getMinutes())} ${pad(date.getDate())}/${pad(date.getMonth() + 1)}`;
}

export const postActionLabel: Record<string, string> = {
  none: "Không thực hiện", shutdown: "Tắt máy", sleep: "Ngủ", hibernate: "Ngủ đông",
};
