export function formatDuration(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  if (h > 0) {
    return `${h}:${String(m).padStart(2, "0")}:${String(r).padStart(2, "0")}`;
  }
  return `${m}:${String(r).padStart(2, "0")}`;
}

export function formatDurationPrecise(seconds: number): string {
  const safe = Math.max(0, seconds);
  const m = Math.floor(safe / 60);
  const s = Math.floor(safe % 60);
  const tenths = Math.floor((safe - Math.floor(safe)) * 10);
  return `${m}:${String(s).padStart(2, "0")}.${tenths}`;
}

export function formatBytes(bytes: number): string {
  if (bytes <= 0) return "0 МБ";
  const mb = bytes / (1024 * 1024);
  if (mb >= 1024) {
    return `${(mb / 1024).toFixed(2)} ГБ`;
  }
  if (mb < 10) {
    return `${mb.toFixed(1)} МБ`;
  }
  return `${Math.round(mb)} МБ`;
}

export function formatTimeHM(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "--:--";
  return d.toLocaleTimeString("ru-RU", { hour: "2-digit", minute: "2-digit" });
}

const MONTHS_RU = [
  "января",
  "февраля",
  "марта",
  "апреля",
  "мая",
  "июня",
  "июля",
  "августа",
  "сентября",
  "октября",
  "ноября",
  "декабря",
];

export function formatDateGroupKey(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "unknown";
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(
    d.getDate()
  ).padStart(2, "0")}`;
}

export function formatDateGroupTitle(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "Без даты";
  const now = new Date();
  const base = `${d.getDate()} ${MONTHS_RU[d.getMonth()]}`;
  if (d.getFullYear() !== now.getFullYear()) {
    return `${base} ${d.getFullYear()}`;
  }
  return base;
}

export function formatDateGroupSubtitle(iso: string): string | null {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return null;
  const now = new Date();
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const target = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const diffDays = Math.round((today - target) / 86_400_000);
  if (diffDays === 0) return "Сегодня";
  if (diffDays === 1) return "Вчера";
  return null;
}

export function formatBufferLabel(secs: number): string {
  if (secs < 60) return `${secs} сек`;
  const m = secs / 60;
  return Number.isInteger(m) ? `${m} мин` : `${secs} сек`;
}

export function humanEncoderLabel(encoder: string): string {
  switch (encoder) {
    case "av1_nvenc":
      return "AV1 NVENC";
    case "hevc_nvenc":
      return "HEVC NVENC";
    case "h264_nvenc":
      return "H.264 NVENC";
    case "av1_amf":
      return "AV1 AMF";
    case "hevc_amf":
      return "HEVC AMF";
    case "h264_amf":
      return "H.264 AMF";
    case "av1_qsv":
      return "AV1 QSV";
    case "hevc_qsv":
      return "HEVC QSV";
    case "h264_qsv":
      return "H.264 QSV";
    case "libx264":
      return "CPU x264";
    default:
      return encoder.toUpperCase();
  }
}

export function gameAccentColor(game: string): [string, string] {
  const g = game.toLowerCase();
  if (g.includes("counter-strike") || g.includes("cs2")) return ["#3b2b59", "#6b4799"];
  if (g.includes("dota")) return ["#4a2232", "#7d3145"];
  if (g.includes("red dead") || g.includes("rdr")) return ["#4a2a24", "#7a3e31"];
  if (g.includes("valorant")) return ["#4c2136", "#8c3556"];
  if (g.includes("minecraft")) return ["#263b36", "#3d6152"];
  return ["#2a233d", "#483570"];
}
