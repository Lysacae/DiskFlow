export const APP_VERSION = "0.1.0.01";

const UNITS = ["o", "Ko", "Mo", "Go", "To", "Po"];

export function formatSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 o";
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < UNITS.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const digits = value >= 100 || unit === 0 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toLocaleString("fr-FR", {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  })} ${UNITS[unit]}`;
}

export function formatCount(value: number): string {
  return value.toLocaleString("fr-FR");
}

export function formatDate(seconds: number): string {
  if (!seconds) return "—";
  return new Date(seconds * 1000).toLocaleString("fr-FR");
}

export function percent(used: number, total: number): number {
  if (!total) return 0;
  return Math.max(0, Math.min(100, Math.round((used / total) * 100)));
}

export function gaugeColor(pct: number): string {
  if (pct >= 90) return "#e85d4c";
  if (pct >= 75) return "#e39b2b";
  return "#2563eb";
}

export function protectionLabel(protection: string): string {
  switch (protection) {
    case "systeme":
      return "Système";
    case "microsoft":
      return "Microsoft";
    case "sensible":
      return "Sensible";
    default:
      return "Libre";
  }
}

export function isNewerVersion(latest: string, current: string): boolean {
  const parse = (value: string) =>
    value
      .replace(/^v/i, "")
      .split(".")
      .map((part) => parseInt(part, 10) || 0);
  const left = parse(latest);
  const right = parse(current);
  for (let i = 0; i < 4; i += 1) {
    const delta = (left[i] || 0) - (right[i] || 0);
    if (delta !== 0) return delta > 0;
  }
  return false;
}
