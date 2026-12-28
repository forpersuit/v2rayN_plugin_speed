import "./styles.css";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import {
  type AppSettings,
  type TrafficBreakdown,
  type WidgetSnapshot,
  buildSparklinePath,
  formatBytes,
  formatCompactSpeed,
  formatSpeed,
} from "./format";
import { type Language, getMessages } from "./i18n";

type TrafficScope = "today" | "total" | "session";

const MAX_HISTORY = 30;

const VS_LOGO_SVG = `
<svg viewBox="0 0 256 256" fill="none" xmlns="http://www.w3.org/2000/svg" aria-hidden="true">
  <defs>
    <linearGradient id="vsL" x1="20" y1="26" x2="128" y2="234" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#3B82F6"/>
      <stop offset="100%" stop-color="#1D4ED8"/>
    </linearGradient>
    <linearGradient id="vsR" x1="236" y1="26" x2="120" y2="236" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#38BDF8"/>
      <stop offset="100%" stop-color="#0284C7"/>
    </linearGradient>
  </defs>
  <path d="M14 38C11 31 16 26 23 26H56C61 26 65 29 67 34L128 178L140 226C137 233 133 236 128 236C122 236 116 232 113 224L14 38Z" fill="url(#vsL)"/>
  <path d="M189 34C191 29 195 26 200 26H233C240 26 245 31 242 38L143 224C140 232 134 236 128 236C123 236 118 233 115 227L103 204L128 178L189 34Z" fill="url(#vsR)"/>
  <g transform="translate(128,72) skewX(-5) scale(0.86) translate(-128,-81)">
    <path d="M155 46L147 59C142 56 136 54 129 54C120 54 115 57.5 115 62.5C115 67 119 70 130 72.5L138 74.5C152 78 160 85.5 160 98C160 114 146 125 126 125C113 125 103 121 95 114L104 100.5C110 105.5 118 108.5 126.5 108.5C136.5 108.5 142 104.5 142 99.5C142 94.5 137.5 91.5 126.5 89L118.5 87C105.5 83.8 97.5 76.5 97.5 64C97.5 49 111 38 130 38C141 38 149 41 155 46Z" fill="#38BDF8"/>
  </g>
</svg>`;

const emptyBreakdown = (): TrafficBreakdown => ({
  proxy: { upBytes: 0, downBytes: 0 },
  direct: { upBytes: 0, downBytes: 0 },
  total: { upBytes: 0, downBytes: 0 },
});

const state: {
  snapshot: WidgetSnapshot;
  settings: AppSettings;
  trafficScope: TrafficScope;
  settingsOpen: boolean;
  isDraggingOpacity: boolean;
  proxyDownHistory: number[];
  directDownHistory: number[];
} = {
  snapshot: {
    state: "waiting_for_core",
    messageCode: "initializing",
    messageDetail: null,
    dataDir: null,
    monitorEndpoint: null,
    directSupported: true,
    node: null,
    speed: { proxyUpBps: 0, proxyDownBps: 0, directUpBps: 0, directDownBps: 0 },
    traffic: {
      today: emptyBreakdown(),
      total: emptyBreakdown(),
      session: emptyBreakdown(),
    },
    updatedAtMs: 0,
  },
  settings: {
    v2raynDataDir: null,
    alwaysOnTop: true,
    locked: false,
    compactMode: false,
    theme: "dark",
    language: "en",
    fontScale: 1.0,
    opacity: 0.94,
    windowX: null,
    windowY: null,
  },
  trafficScope: "today",
  settingsOpen: false,
  isDraggingOpacity: false,
  proxyDownHistory: Array(MAX_HISTORY).fill(0),
  directDownHistory: Array(MAX_HISTORY).fill(0),
};

const appRoot = document.getElementById("app")!;

/** Tracks the structural layout signature so telemetry ticks patch in place without destroying focus. */
let renderedStructureKey = "";
let lastSizeKey = "";
let resizeRaf = 0;

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function getEffectiveScale(): number {
  const raw = state.settings.fontScale;
  if (!Number.isFinite(raw)) return 1.0;
  return Math.min(Math.max(raw, 0.85), 1.35);
}

function syncWindowSize(force = false): void {
  if (resizeRaf) cancelAnimationFrame(resizeRaf);
  resizeRaf = requestAnimationFrame(() => {
    resizeRaf = 0;
    const shell = appRoot.querySelector<HTMLElement>(".shell");
    if (!shell) return;
    const scale = getEffectiveScale();
    // offsetWidth / offsetHeight are always in unscaled CSS pixels across WebView2/WebKit/GTK.
    const w = Math.ceil(shell.offsetWidth * scale);
    const baseMinH = state.settings.compactMode ? 52 : 240;
    const h = Math.ceil(Math.max(shell.offsetHeight, baseMinH) * scale);
    const key = `${w}x${h}`;
    if (!force && key === lastSizeKey) return;
    lastSizeKey = key;
    void invoke("set_widget_size", { width: w, height: h }).catch(() => {
      // Ignored outside Tauri runtime
    });
  });
}

function normalizeSettingsInvariant(settings: AppSettings): void {
  // Single source of truth: the settings drawer cannot remain open in compact mode.
  if (settings.compactMode) {
    state.settingsOpen = false;
  }
}

async function applySettingsPatch(
  patch: Partial<AppSettings>,
  skipFullRender = false
): Promise<void> {
  const next: AppSettings = { ...state.settings, ...patch };
  state.settings = next;
  normalizeSettingsInvariant(next);
  if (!skipFullRender) {
    render(true);
  }
  try {
    const saved = await invoke<AppSettings>("update_settings", {
      newSettings: next,
    });
    state.settings = saved;
    normalizeSettingsInvariant(saved);
  } catch {
    // Keep local UI responsive
  }
  if (!skipFullRender && !state.isDraggingOpacity) {
    render(false);
  }
}

async function pickDataDir(): Promise<void> {
  const t = getMessages(state.settings.language);
  try {
    const selected = await open({
      directory: true,
      multiple: false,
      title: t.pickDirTitle,
    });
    if (typeof selected === "string" && selected.length > 0) {
      await applySettingsPatch({ v2raynDataDir: selected });
    }
  } catch {
    // Dialog cancelled or unavailable
  }
}

function activeBreakdown(): TrafficBreakdown {
  switch (state.trafficScope) {
    case "today":
      return state.snapshot.traffic.today;
    case "total":
      return state.snapshot.traffic.total;
    case "session":
      return state.snapshot.traffic.session;
  }
}

function logoHaloStateClass(): string {
  if (state.snapshot.state === "connected") return "connected";
  if (
    state.snapshot.state === "error" ||
    state.snapshot.state === "data_dir_not_found"
  ) {
    return "error";
  }
  return "";
}

function logoHaloTooltip(): string {
  const t = getMessages(state.settings.language);
  if (state.snapshot.state === "connected") {
    return state.settings.language === "zh" ? "已连接" : "Connected";
  }
  return t.statusMsg(state.snapshot.messageCode, state.snapshot.messageDetail);
}

function computeStructureKey(): string {
  const { snapshot, settings, settingsOpen, trafficScope } = state;
  const noticeKind =
    snapshot.state === "connected"
      ? "none"
      : snapshot.state === "data_dir_not_found"
        ? "dir"
        : "retry";
  return [
    settings.compactMode ? "compact" : "expanded",
    settingsOpen ? "cfg1" : "cfg0",
    settings.language,
    getEffectiveScale().toFixed(2),
    settings.theme,
    settings.alwaysOnTop ? "top1" : "top0",
    settings.locked ? "lock1" : "lock0",
    settings.v2raynDataDir ? "customDir" : "autoDir",
    snapshot.directSupported ? "dir1" : "dir0",
    noticeKind,
    trafficScope,
  ].join("|");
}

function renderCompact(): string {
  const { snapshot, settings } = state;
  const t = getMessages(settings.language);
  const nodeName = snapshot.node?.remarks || t.noNodeConnected;
  const pDown = formatCompactSpeed(snapshot.speed.proxyDownBps);
  const dDown = formatCompactSpeed(snapshot.speed.directDownBps);

  return `
    <div class="compact-capsule" data-drag-region>
      <div class="compact-left" data-drag-region>
        <span class="logo-badge ${logoHaloStateClass()}" id="logo-halo" title="${escapeHtml(logoHaloTooltip())}" data-drag-region>${VS_LOGO_SVG}</span>
        <span class="node-name" id="node-name" title="${escapeHtml(nodeName)}" data-drag-region>${escapeHtml(nodeName)}</span>
      </div>
      <span class="compact-divider" data-drag-region></span>
      <div class="compact-speeds" data-drag-region>
        <span class="compact-ch proxy" id="compact-proxy" title="${t.proxyChannel}" data-drag-region>↓${pDown}</span>
        ${
          snapshot.directSupported
            ? `<span class="compact-ch direct" id="compact-direct" title="${t.directChannel}" data-drag-region>↓${dDown}</span>`
            : ""
        }
      </div>
      <div class="actions">
        <button class="icon-btn" data-action="toggle-compact" title="${t.expandView}" aria-label="${t.expandView}">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
            <polyline points="15 3 21 3 21 9"></polyline>
            <polyline points="9 21 3 21 3 15"></polyline>
            <line x1="21" y1="3" x2="14" y2="10"></line>
            <line x1="3" y1="21" x2="10" y2="14"></line>
          </svg>
        </button>
        <button class="icon-btn ${settings.locked ? "active" : ""}" data-action="toggle-lock" title="${settings.locked ? t.unlockPos : t.lockPos}" aria-label="${t.lockPos}">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
            <rect x="5" y="11" width="14" height="10" rx="2"></rect>
            <path d="${settings.locked ? "M8 11V7a4 4 0 0 1 8 0v4" : "M8 11V7a4 4 0 0 1 7.6-1.7"}"></path>
          </svg>
        </button>
      </div>
    </div>
  `;
}

function renderExpanded(): string {
  const { snapshot, settings, settingsOpen } = state;
  const t = getMessages(settings.language);
  const nodeName = snapshot.node?.remarks || t.waitingNode;
  const proto = snapshot.node?.protocol || "";
  const coreLabel = snapshot.node?.coreType || "";

  const sharedPeak = Math.max(
    ...state.proxyDownHistory,
    ...state.directDownHistory,
    1024
  );
  const proxySpark = buildSparklinePath(
    state.proxyDownHistory,
    296,
    44,
    sharedPeak,
    3
  );
  const directSpark = buildSparklinePath(
    state.directDownHistory,
    296,
    44,
    sharedPeak,
    3
  );

  const breakdown = activeBreakdown();
  const proxySum = breakdown.proxy.downBytes + breakdown.proxy.upBytes;
  const directSum = breakdown.direct.downBytes + breakdown.direct.upBytes;
  const totalSum = breakdown.total.downBytes + breakdown.total.upBytes;

  const statusMessage = t.statusMsg(snapshot.messageCode, snapshot.messageDetail);
  const noticeHtml =
    snapshot.state !== "connected"
      ? `
        <div class="notice-banner ${snapshot.state === "error" || snapshot.state === "data_dir_not_found" ? "error" : ""}" id="notice-banner">
          <span id="notice-text">${escapeHtml(statusMessage)}</span>
          ${
            snapshot.state === "data_dir_not_found"
              ? `<button class="notice-link" data-action="pick-dir">${t.selectDir}</button>`
              : `<button class="notice-link" data-action="refresh">${t.retry}</button>`
          }
        </div>
      `
      : "";

  const settingsHtml = settingsOpen
    ? `
      <div class="settings-panel">
        <div class="setting-row">
          <span class="setting-label">${t.language}</span>
          <div class="pill-btn-group">
            <button class="mini-btn ${settings.language === "en" ? "active" : ""}" data-lang="en">EN</button>
            <button class="mini-btn ${settings.language === "zh" ? "active" : ""}" data-lang="zh">中文</button>
          </div>
        </div>
        <div class="setting-row">
          <span class="setting-label">${t.fontSize}</span>
          <div class="pill-btn-group">
            ${[
              { label: "S", value: 0.9 },
              { label: "M", value: 1.0 },
              { label: "L", value: 1.12 },
              { label: "XL", value: 1.25 },
            ]
              .map(
                (opt) =>
                  `<button class="mini-btn ${Math.abs(getEffectiveScale() - opt.value) < 0.03 ? "active" : ""}" data-scale="${opt.value}">${opt.label}</button>`
              )
              .join("")}
          </div>
        </div>
        <div class="setting-row">
          <span class="setting-label has-tip" title="${escapeHtml(t.dataDirTip)}">${t.dataDir}</span>
          <div class="pill-btn-group">
            <span class="dir-value" id="dir-value" title="${escapeHtml(`${snapshot.dataDir || t.autoDetect}\n${t.dataDirTip}`)}">${escapeHtml(snapshot.dataDir || t.autoDetect)}</span>
            <button class="mini-btn" data-action="pick-dir" title="${escapeHtml(t.dataDirTip)}">${t.browse}</button>
            ${
              settings.v2raynDataDir
                ? `<button class="mini-btn" data-action="auto-dir">${t.autoBtn}</button>`
                : ""
            }
          </div>
        </div>
        <div class="setting-row">
          <span class="setting-label" id="opacity-label">${t.opacity} ${Math.round(settings.opacity * 100)}%</span>
          <input
            class="opacity-slider"
            id="opacity-slider"
            type="range"
            min="60"
            max="100"
            value="${Math.round(settings.opacity * 100)}"
            data-action="opacity"
          />
        </div>
        <div class="setting-row">
          <span class="setting-label">${t.appearance}</span>
          <div class="pill-btn-group">
            <button class="mini-btn" data-action="toggle-theme">${settings.theme === "dark" ? t.themeLight : t.themeDark}</button>
            <button class="mini-btn" data-action="reset-session">${t.resetSession}</button>
            <button class="mini-btn danger" data-action="quit">${t.quit}</button>
          </div>
        </div>
      </div>
    `
    : "";

  return `
    <div class="header" data-drag-region>
      <div class="node-wrap" data-drag-region>
        <span class="logo-badge ${logoHaloStateClass()}" id="logo-halo" title="${escapeHtml(logoHaloTooltip())}" data-drag-region>${VS_LOGO_SVG}</span>
        <span class="node-name" id="node-name" title="${escapeHtml(nodeName)}" data-drag-region>${escapeHtml(nodeName)}</span>
        <span class="proto-badge" id="proto-badge" ${proto ? "" : 'style="display:none"'} data-drag-region>${escapeHtml(proto)}</span>
      </div>
      <div class="actions">
        <button class="icon-btn ${settings.alwaysOnTop ? "active" : ""}" data-action="toggle-top" title="${t.pinTop}" aria-label="${t.pinTop}">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
            <path d="M12 17v5"></path>
            <path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16h14v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V6h1a1 1 0 0 0 0-2H8a1 1 0 0 0 0 2h1z"></path>
          </svg>
        </button>
        <button class="icon-btn ${settings.locked ? "active" : ""}" data-action="toggle-lock" title="${settings.locked ? t.unlockPos : t.lockPos}" aria-label="${t.lockPos}">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
            <rect x="5" y="11" width="14" height="10" rx="2"></rect>
            <path d="${settings.locked ? "M8 11V7a4 4 0 0 1 8 0v4" : "M8 11V7a4 4 0 0 1 7.6-1.7"}"></path>
          </svg>
        </button>
        <button class="icon-btn ${settingsOpen ? "active" : ""}" data-action="toggle-settings" title="${t.settings}" aria-label="${t.settings}">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
            <circle cx="12" cy="12" r="3"></circle>
            <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51h.01a1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"></path>
          </svg>
        </button>
        <button class="icon-btn" data-action="toggle-compact" title="${t.compactMode}" aria-label="${t.compactMode}">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
            <polyline points="4 14 10 14 10 20"></polyline>
            <polyline points="20 10 14 10 14 4"></polyline>
            <line x1="14" y1="10" x2="21" y2="3"></line>
            <line x1="3" y1="21" x2="10" y2="14"></line>
          </svg>
        </button>
      </div>
    </div>

    <div class="body" data-drag-region>
      ${noticeHtml}

      <div class="speed-grid" data-drag-region>
        <div class="speed-card" data-drag-region>
          <div class="speed-card-head" data-drag-region>
            <span class="channel-tag" data-drag-region>
              <span class="channel-bar proxy"></span>
              ${t.proxyChannel}
            </span>
            <span class="channel-meta" id="proxy-core" data-drag-region>${escapeHtml(coreLabel)}</span>
          </div>
          <div class="speed-lines" data-drag-region>
            <div class="speed-line primary" data-drag-region>
              <span class="arrow-down">↓</span>
              <span class="speed-val" id="speed-proxy-down">${formatSpeed(snapshot.speed.proxyDownBps)}</span>
            </div>
            <div class="speed-line secondary" data-drag-region>
              <span class="arrow-up">↑</span>
              <span class="speed-val" id="speed-proxy-up">${formatSpeed(snapshot.speed.proxyUpBps)}</span>
            </div>
          </div>
        </div>

        <div class="speed-card" data-drag-region>
          <div class="speed-card-head" data-drag-region>
            <span class="channel-tag" data-drag-region>
              <span class="channel-bar direct"></span>
              ${t.directChannel}
            </span>
            <span class="channel-meta direct" data-drag-region>${snapshot.directSupported ? "LAN" : t.directUnavailable}</span>
          </div>
          ${
            snapshot.directSupported
              ? `
                <div class="speed-lines" data-drag-region>
                  <div class="speed-line primary" data-drag-region>
                    <span class="arrow-down direct">↓</span>
                    <span class="speed-val" id="speed-direct-down">${formatSpeed(snapshot.speed.directDownBps)}</span>
                  </div>
                  <div class="speed-line secondary" data-drag-region>
                    <span class="arrow-up">↑</span>
                    <span class="speed-val" id="speed-direct-up">${formatSpeed(snapshot.speed.directUpBps)}</span>
                  </div>
                </div>
              `
              : `<div class="speed-na" data-drag-region>${t.directUnavailable}</div>`
          }
        </div>
      </div>

      <div class="chart-card" data-drag-region>
        <div class="chart-head" data-drag-region>
          <span class="section-label" data-drag-region>${t.throughputTitle}</span>
          <div class="chart-legend" data-drag-region>
            <span class="legend-item"><span class="ch-dot proxy"></span>${t.proxyChannel}</span>
            <span class="legend-item"><span class="ch-dot direct"></span>${t.directChannel}</span>
          </div>
        </div>
        <div class="spark-wrap" data-drag-region>
          <svg class="spark-svg" viewBox="0 0 296 44" preserveAspectRatio="none">
            <defs>
              <linearGradient id="gradProxy" x1="0" y1="0" x2="0" y2="1">
                <stop offset="0%" stop-color="#38bdf8" stop-opacity="0.32" />
                <stop offset="100%" stop-color="#38bdf8" stop-opacity="0.0" />
              </linearGradient>
            </defs>
            <line x1="0" y1="12" x2="296" y2="12" stroke="var(--grid-line)" stroke-dasharray="2 3" stroke-width="1" />
            <line x1="0" y1="28" x2="296" y2="28" stroke="var(--grid-line)" stroke-dasharray="2 3" stroke-width="1" />
            <path id="spark-proxy-area" d="${proxySpark.area}" fill="url(#gradProxy)" />
            <path id="spark-proxy-line" d="${proxySpark.line}" fill="none" stroke="var(--accent-proxy)" stroke-width="1.65" stroke-linejoin="round" stroke-linecap="round" />
            ${
              snapshot.directSupported
                ? `<path id="spark-direct-line" d="${directSpark.line}" fill="none" stroke="var(--accent-direct)" stroke-width="1.4" stroke-opacity="0.92" stroke-linejoin="round" stroke-linecap="round" />`
                : ""
            }
          </svg>
        </div>
      </div>

      <div class="traffic-card">
        <div class="traffic-header">
          <span class="section-label" data-drag-region>${t.trafficTitle}</span>
          <div class="traffic-tabs">
            <button class="tab-btn ${state.trafficScope === "today" ? "active" : ""}" data-scope="today">${t.scopeToday}</button>
            <button class="tab-btn ${state.trafficScope === "total" ? "active" : ""}" data-scope="total">${t.scopeTotal}</button>
            <button class="tab-btn ${state.trafficScope === "session" ? "active" : ""}" data-scope="session">${t.scopeSession}</button>
          </div>
        </div>

        <div class="traffic-table" data-drag-region>
          <div class="traffic-row" data-drag-region>
            <span class="traffic-ch"><span class="ch-dot proxy"></span>${t.proxyChannel}</span>
            <span class="traffic-cell"><span class="arrow-down">↓</span><strong id="t-proxy-down">${formatBytes(breakdown.proxy.downBytes)}</strong></span>
            <span class="traffic-cell"><span class="arrow-up">↑</span><strong id="t-proxy-up">${formatBytes(breakdown.proxy.upBytes)}</strong></span>
            <span class="traffic-sum" id="t-proxy-sum">${formatBytes(proxySum)}</span>
          </div>
          <div class="traffic-row" data-drag-region>
            <span class="traffic-ch"><span class="ch-dot direct"></span>${t.directChannel}</span>
            ${
              snapshot.directSupported
                ? `
                  <span class="traffic-cell"><span class="arrow-down direct">↓</span><strong id="t-direct-down">${formatBytes(breakdown.direct.downBytes)}</strong></span>
                  <span class="traffic-cell"><span class="arrow-up">↑</span><strong id="t-direct-up">${formatBytes(breakdown.direct.upBytes)}</strong></span>
                  <span class="traffic-sum" id="t-direct-sum">${formatBytes(directSum)}</span>
                `
                : `
                  <span class="traffic-cell">-</span>
                  <span class="traffic-cell">-</span>
                  <span class="traffic-sum">${t.directUnavailable}</span>
                `
            }
          </div>
          <div class="traffic-row total" data-drag-region>
            <span class="traffic-ch"><span class="ch-dot total"></span>${t.totalChannel}</span>
            <span class="traffic-cell"><span class="arrow-down">↓</span><strong id="t-total-down">${formatBytes(breakdown.total.downBytes)}</strong></span>
            <span class="traffic-cell"><span class="arrow-up">↑</span><strong id="t-total-up">${formatBytes(breakdown.total.upBytes)}</strong></span>
            <span class="traffic-sum" id="t-total-sum">${formatBytes(totalSum)}</span>
          </div>
        </div>
      </div>

      ${settingsHtml}
    </div>
  `;
}

function setText(id: string, value: string): void {
  const el = document.getElementById(id);
  if (el && el.textContent !== value) {
    el.textContent = value;
  }
}

/** Patch live metrics in place so sliders, buttons, and hover states never lose focus. */
function patchTelemetryInPlace(): void {
  const { snapshot, settings } = state;
  const t = getMessages(settings.language);

  const halo = document.getElementById("logo-halo");
  if (halo) {
    halo.className = `logo-badge ${logoHaloStateClass()}`;
    halo.title = logoHaloTooltip();
  }

  const nodeEl = document.getElementById("node-name");
  const nodeName = snapshot.node?.remarks || (settings.compactMode ? t.noNodeConnected : t.waitingNode);
  if (nodeEl) {
    if (nodeEl.textContent !== nodeName) nodeEl.textContent = nodeName;
    nodeEl.title = nodeName;
  }

  if (settings.compactMode) {
    setText("compact-proxy", `↓${formatCompactSpeed(snapshot.speed.proxyDownBps)}`);
    if (snapshot.directSupported) {
      setText("compact-direct", `↓${formatCompactSpeed(snapshot.speed.directDownBps)}`);
    }
    return;
  }

  const protoEl = document.getElementById("proto-badge");
  const proto = snapshot.node?.protocol || "";
  if (protoEl) {
    protoEl.textContent = proto;
    protoEl.style.display = proto ? "" : "none";
  }

  setText("proxy-core", snapshot.node?.coreType || "");
  setText("speed-proxy-down", formatSpeed(snapshot.speed.proxyDownBps));
  setText("speed-proxy-up", formatSpeed(snapshot.speed.proxyUpBps));
  if (snapshot.directSupported) {
    setText("speed-direct-down", formatSpeed(snapshot.speed.directDownBps));
    setText("speed-direct-up", formatSpeed(snapshot.speed.directUpBps));
  }

  const sharedPeak = Math.max(
    ...state.proxyDownHistory,
    ...state.directDownHistory,
    1024
  );
  const proxySpark = buildSparklinePath(state.proxyDownHistory, 296, 44, sharedPeak, 3);
  const directSpark = buildSparklinePath(state.directDownHistory, 296, 44, sharedPeak, 3);
  document.getElementById("spark-proxy-area")?.setAttribute("d", proxySpark.area);
  document.getElementById("spark-proxy-line")?.setAttribute("d", proxySpark.line);
  document.getElementById("spark-direct-line")?.setAttribute("d", directSpark.line);

  const breakdown = activeBreakdown();
  setText("t-proxy-down", formatBytes(breakdown.proxy.downBytes));
  setText("t-proxy-up", formatBytes(breakdown.proxy.upBytes));
  setText("t-proxy-sum", formatBytes(breakdown.proxy.downBytes + breakdown.proxy.upBytes));
  if (snapshot.directSupported) {
    setText("t-direct-down", formatBytes(breakdown.direct.downBytes));
    setText("t-direct-up", formatBytes(breakdown.direct.upBytes));
    setText("t-direct-sum", formatBytes(breakdown.direct.downBytes + breakdown.direct.upBytes));
  }
  setText("t-total-down", formatBytes(breakdown.total.downBytes));
  setText("t-total-up", formatBytes(breakdown.total.upBytes));
  setText("t-total-sum", formatBytes(breakdown.total.downBytes + breakdown.total.upBytes));

  const noticeText = document.getElementById("notice-text");
  if (noticeText) {
    const nextMsg = t.statusMsg(snapshot.messageCode, snapshot.messageDetail);
    if (noticeText.textContent !== nextMsg) {
      noticeText.textContent = nextMsg;
      // Re-measure height in case a notice wrapped between 1 and 2 lines.
      syncWindowSize(false);
    }
  }

  const dirEl = document.getElementById("dir-value");
  if (dirEl) {
    const label = snapshot.dataDir || t.autoDetect;
    if (dirEl.textContent !== label) {
      dirEl.textContent = label;
    }
    const nextTitle = `${label}\n${t.dataDirTip}`;
    if (dirEl.title !== nextTitle) {
      dirEl.title = nextTitle;
    }
  }
}

function render(forceRebuild = false): void {
  document.documentElement.dataset.theme = state.settings.theme;
  document.documentElement.lang = state.settings.language === "zh" ? "zh-CN" : "en";

  const nextKey = computeStructureKey();
  // Never tear down the DOM while the user is actively dragging the opacity slider.
  if (!forceRebuild && (state.isDraggingOpacity || nextKey === renderedStructureKey)) {
    patchTelemetryInPlace();
    return;
  }

  renderedStructureKey = nextKey;
  const draggableClass = state.settings.locked ? "" : "draggable";
  const compactClass = state.settings.compactMode ? "compact" : "";
  const scale = getEffectiveScale();
  // Avoid transform at default 1.0x so text stays 1:1 pixel-crisp.
  const scaleStyle = Math.abs(scale - 1.0) < 0.005 ? "" : `style="transform: scale(${scale.toFixed(2)})"`;

  appRoot.innerHTML = `
    <div class="shell ${compactClass}" ${scaleStyle}>
      <div class="card ${draggableClass} ${compactClass}" style="opacity: ${state.settings.opacity.toFixed(2)}" data-drag-region>
        ${state.settings.compactMode ? renderCompact() : renderExpanded()}
      </div>
    </div>
  `;

  syncWindowSize(true);
}

function pushSnapshot(snap: WidgetSnapshot): void {
  state.snapshot = snap;
  state.proxyDownHistory.push(snap.speed.proxyDownBps);
  state.directDownHistory.push(snap.speed.directDownBps);
  if (state.proxyDownHistory.length > MAX_HISTORY) state.proxyDownHistory.shift();
  if (state.directDownHistory.length > MAX_HISTORY) state.directDownHistory.shift();
  render(false);
}

appRoot.addEventListener("pointerdown", (e) => {
  const target = e.target as HTMLElement | null;
  if (target?.dataset.action === "opacity") {
    state.isDraggingOpacity = true;
  }
});

window.addEventListener("pointerup", () => {
  if (state.isDraggingOpacity) {
    state.isDraggingOpacity = false;
    render(false);
  }
});

window.addEventListener("pointercancel", () => {
  if (state.isDraggingOpacity) {
    state.isDraggingOpacity = false;
    render(false);
  }
});

appRoot.addEventListener("mousedown", (e) => {
  if (e.button !== 0 || state.settings.locked) return;
  const target = e.target as HTMLElement | null;
  if (!target) return;
  if (target.closest("button, input")) return;
  if (target.closest("[data-drag-region]")) {
    void getCurrentWindow().startDragging();
  }
});

appRoot.addEventListener("click", (e) => {
  const target = e.target as HTMLElement | null;
  if (!target) return;

  const langBtn = target.closest<HTMLButtonElement>("[data-lang]");
  if (langBtn) {
    const lang = langBtn.dataset.lang as Language;
    if (lang === "en" || lang === "zh") {
      void applySettingsPatch({ language: lang });
    }
    return;
  }

  const scaleBtn = target.closest<HTMLButtonElement>("[data-scale]");
  if (scaleBtn) {
    const nextScale = Number(scaleBtn.dataset.scale);
    if (Number.isFinite(nextScale)) {
      void applySettingsPatch({ fontScale: nextScale });
    }
    return;
  }

  const scopeBtn = target.closest<HTMLButtonElement>("[data-scope]");
  if (scopeBtn) {
    const scope = scopeBtn.dataset.scope as TrafficScope;
    if (scope === "today" || scope === "total" || scope === "session") {
      state.trafficScope = scope;
      render(false);
    }
    return;
  }

  const actionBtn = target.closest<HTMLElement>("[data-action]");
  if (!actionBtn) return;

  switch (actionBtn.dataset.action) {
    case "toggle-top":
      void applySettingsPatch({ alwaysOnTop: !state.settings.alwaysOnTop });
      break;
    case "toggle-lock":
      void applySettingsPatch({ locked: !state.settings.locked });
      break;
    case "toggle-compact": {
      const nextCompact = !state.settings.compactMode;
      // Always collapse the settings drawer when switching compact <-> expanded.
      state.settingsOpen = false;
      void applySettingsPatch({ compactMode: nextCompact });
      break;
    }
    case "toggle-settings":
      if (state.settings.compactMode) {
        // Guard: expanding settings from compact mode shouldn't leave inconsistent state.
        state.settingsOpen = true;
        void applySettingsPatch({ compactMode: false });
      } else {
        state.settingsOpen = !state.settingsOpen;
        render(false);
      }
      break;
    case "toggle-theme":
      void applySettingsPatch({
        theme: state.settings.theme === "dark" ? "light" : "dark",
      });
      break;
    case "pick-dir":
      void pickDataDir();
      break;
    case "auto-dir":
      void applySettingsPatch({ v2raynDataDir: null });
      break;
    case "reset-session":
      void invoke("reset_session_traffic");
      break;
    case "refresh":
      void invoke("refresh_now");
      break;
    case "quit":
      void invoke("quit_app");
      break;
  }
});

appRoot.addEventListener("input", (e) => {
  const target = e.target as HTMLInputElement | null;
  if (target?.dataset.action === "opacity") {
    const val = Number(target.value) / 100;
    if (Number.isFinite(val)) {
      state.settings.opacity = Math.min(Math.max(val, 0.55), 1);
      const card = appRoot.querySelector<HTMLElement>(".card");
      if (card) card.style.opacity = state.settings.opacity.toFixed(2);
      const t = getMessages(state.settings.language);
      setText("opacity-label", `${t.opacity} ${Math.round(state.settings.opacity * 100)}%`);
    }
  }
});

appRoot.addEventListener("change", (e) => {
  const target = e.target as HTMLInputElement | null;
  if (target?.dataset.action === "opacity") {
    const val = Number(target.value) / 100;
    if (Number.isFinite(val)) {
      state.isDraggingOpacity = false;
      void applySettingsPatch(
        { opacity: Math.min(Math.max(val, 0.55), 1) },
        true
      );
    }
  }
});

async function bootstrap(): Promise<void> {
  render(true);
  try {
    const [settings, snapshot] = await Promise.all([
      invoke<AppSettings>("get_settings"),
      invoke<WidgetSnapshot>("get_snapshot"),
    ]);
    state.settings = settings;
    normalizeSettingsInvariant(settings);
    pushSnapshot(snapshot);

    await listen<WidgetSnapshot>("telemetry://snapshot", (event) => {
      pushSnapshot(event.payload);
    });
    await listen<AppSettings>("settings://changed", (event) => {
      const next = event.payload;
      const modeChanged = next.compactMode !== state.settings.compactMode;
      state.settings = next;
      normalizeSettingsInvariant(next);
      if (state.isDraggingOpacity) {
        // Defer structural rebuild while slider drag is active.
        return;
      }
      render(modeChanged);
    });
  } catch {
    render(true);
  }
}

void bootstrap();
