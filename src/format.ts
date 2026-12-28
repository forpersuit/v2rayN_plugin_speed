import type { Language } from "./i18n";

export type CollectorState =
  | "connected"
  | "waiting_for_core"
  | "stats_disabled"
  | "data_dir_not_found"
  | "error";

export interface NodeInfo {
  indexId: string;
  remarks: string;
  protocol: string;
  address: string;
  port: number;
  coreType: string;
}

export interface SpeedMetrics {
  proxyUpBps: number;
  proxyDownBps: number;
  directUpBps: number;
  directDownBps: number;
}

export interface ChannelTraffic {
  upBytes: number;
  downBytes: number;
}

export interface TrafficBreakdown {
  proxy: ChannelTraffic;
  direct: ChannelTraffic;
  total: ChannelTraffic;
}

export interface TrafficStats {
  today: TrafficBreakdown;
  total: TrafficBreakdown;
  session: TrafficBreakdown;
}

export interface WidgetSnapshot {
  state: CollectorState;
  messageCode: string;
  messageDetail: string | null;
  dataDir: string | null;
  monitorEndpoint: string | null;
  directSupported: boolean;
  node: NodeInfo | null;
  speed: SpeedMetrics;
  traffic: TrafficStats;
  updatedAtMs: number;
}

export interface AppSettings {
  v2raynDataDir: string | null;
  alwaysOnTop: boolean;
  locked: boolean;
  compactMode: boolean;
  theme: "dark" | "light";
  language: Language;
  fontScale: number;
  opacity: number;
  windowX: number | null;
  windowY: number | null;
}

export interface FormattedValue {
  num: string;
  unit: string;
}

const SIZE_UNITS = ["B", "KB", "MB", "GB", "TB", "PB"];

export function formatBytesParts(bytes: number): FormattedValue {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return { num: "0", unit: "B" };
  }
  let value = bytes;
  let unitIdx = 0;
  while (value >= 1024 && unitIdx < SIZE_UNITS.length - 1) {
    value /= 1024;
    unitIdx++;
  }
  const num =
    unitIdx === 0
      ? Math.round(value).toString()
      : value >= 100
        ? value.toFixed(0)
        : value >= 10
          ? value.toFixed(1)
          : value.toFixed(2);
  return { num, unit: SIZE_UNITS[unitIdx] };
}

export function formatSpeedParts(bps: number): FormattedValue {
  const { num, unit } = formatBytesParts(bps);
  return { num, unit: `${unit}/s` };
}

export function formatBytes(bytes: number): string {
  const { num, unit } = formatBytesParts(bytes);
  return `${num} ${unit}`;
}

export function formatSpeed(bps: number): string {
  const { num, unit } = formatSpeedParts(bps);
  return `${num} ${unit}`;
}

export function formatCompactSpeed(bps: number): string {
  const { num, unit } = formatBytesParts(bps);
  const shortUnit = unit === "B" ? "B" : unit[0];
  return `${num}${shortUnit}/s`;
}

export function buildSparklinePath(
  samples: number[],
  width: number,
  height: number,
  maxOverride?: number,
  padding = 2
): { line: string; area: string } {
  if (samples.length < 2) {
    const y = height - padding;
    return {
      line: `M 0 ${y} L ${width} ${y}`,
      area: `M 0 ${y} L ${width} ${y} L ${width} ${height} L 0 ${height} Z`,
    };
  }

  const maxVal = Math.max(maxOverride ?? 0, ...samples, 1024);
  const usableH = Math.max(height - padding * 2, 1);
  const stepX = width / (samples.length - 1);

  const pts = samples.map((v, i) => {
    const x = i * stepX;
    const ratio = Math.min(Math.max(v / maxVal, 0), 1);
    const y = padding + usableH * (1 - Math.sqrt(ratio));
    return [x, y] as const;
  });

  const line = pts
    .map(([x, y], idx) => `${idx === 0 ? "M" : "L"} ${x.toFixed(1)} ${y.toFixed(1)}`)
    .join(" ");
  const area = `${line} L ${width.toFixed(1)} ${height.toFixed(1)} L 0 ${height.toFixed(1)} Z`;
  return { line, area };
}
