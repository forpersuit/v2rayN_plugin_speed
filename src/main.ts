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
    opacity: 0.94,
    windowX: null,
    windowY: null,
  },
  trafficScope: "today",
  settingsOpen: false,
  proxyDownHistory: Array(MAX_HISTORY).fill(0),
  directDownHistory: Array(MAX_HISTORY).fill(0),
};

const appRoot = document.getElementById("app")!;

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function getTargetWindowWidth(): number {
  return state.settings.compactMode ? 356 : 336;
}

let lastSizeKey = "";
let resizeRaf = 0;
function syncWindowSize(): void {
  if (resizeRaf) cancelAnimationFrame(resizeRaf);
  resizeRaf = requestAnimationFrame(() => {
    resizeRaf = 0;
    const shell = appRoot.querySelector<HTMLElement>(".shell");
    if (!shell) return;
    const w = getTargetWindowWidth();
    // Measure natural rendered height (card + 6px top/bottom shadow padding)
    // so fonts, DPI scaling, language, notice wrapping, and settings never clip.
    const measuredH = Math.ceil(shell.getBoundingClientRect().height);
    const minH = state.settings.compactMode ? 52 : 240;
    const h = Math.max(measuredH, minH);
    const key = `${w}x${h}`;
    if (key === lastSizeKey) return;
    lastSizeKey = key;
    void invoke("set_widget_size", { width: w, height: h }).catch(() => {
      // Ignored outside Tauri runtime
    });
  });
}

async function applySettingsPatch(patch: Partial<AppSettings>): Promise<void> {
  const next: AppSettings = { ...state.settings, ...patch };
  state.settings = next;
  render();
  try {
    state.settings = await invoke<AppSettings>("update_settings", {
      newSettings: next,
    });
  } catch {
    // Keep local UI responsive
  }
  render();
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

function renderStatusDot(): string {
  if (state.snapshot.state === "connected") {
    return `<span class="status-dot-wrap" title="Connected"><span class="status-ping"></span><span class="status-dot connected"></span></span>`;
  }
  if (
    state.snapshot.state === "error" ||
    state.snapshot.state === "data_dir_not_found"
  ) {
    return `<span class="status-dot-wrap"><span class="status-dot error"></span></span>`;
  }
  return `<span class="status-dot-wrap"><span class="status-dot"></span></span>`;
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
        ${renderStatusDot()}
        <span class="logo-badge" data-drag-region>${VS_LOGO_SVG}</span>
        <span class="node-name" title="${escapeHtml(nodeName)}" data-drag-region>${escapeHtml(nodeName)}</span>
      </div>
      <span class="compact-divider" data-drag-region></span>
      <div class="compact-speeds" data-drag-region>
        <span class="compact-ch proxy" title="${t.proxyChannel}" data-drag-region>↓${pDown}</span>
        ${
          snapshot.directSupported
            ? `<span class="compact-ch direct" title="${t.directChannel}" data-drag-region>↓${dDown}</span>`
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
        <div class="notice-banner ${snapshot.state === "error" || snapshot.state === "data_dir_not_found" ? "error" : ""}">
          <span>${escapeHtml(statusMessage)}</span>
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
          <span class="setting-label">${t.dataDir}</span>
          <div class="pill-btn-group">
            <span class="dir-value" title="${escapeHtml(snapshot.dataDir || t.autoDetect)}">${escapeHtml(snapshot.dataDir || t.autoDetect)}</span>
            <button class="mini-btn" data-action="pick-dir">${t.browse}</button>
            ${
              settings.v2raynDataDir
                ? `<button class="mini-btn" data-action="auto-dir">${t.autoBtn}</button>`
                : ""
            }
          </div>
        </div>
        <div class="setting-row">
          <span class="setting-label">${t.opacity} ${Math.round(settings.opacity * 100)}%</span>
          <input
            class="opacity-slider"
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
        ${renderStatusDot()}
        <span class="logo-badge" data-drag-region>${VS_LOGO_SVG}</span>
        <span class="node-name" title="${escapeHtml(nodeName)}" data-drag-region>${escapeHtml(nodeName)}</span>
        ${proto ? `<span class="proto-badge" data-drag-region>${escapeHtml(proto)}</span>` : ""}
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
            ${coreLabel ? `<span class="channel-meta" data-drag-region>${escapeHtml(coreLabel)}</span>` : ""}
          </div>
          <div class="speed-lines" data-drag-region>
            <div class="speed-line primary" data-drag-region>
              <span class="arrow-down">↓</span>
              <span class="speed-val">${formatSpeed(snapshot.speed.proxyDownBps)}</span>
            </div>
            <div class="speed-line secondary" data-drag-region>
              <span class="arrow-up">↑</span>
              <span class="speed-val">${formatSpeed(snapshot.speed.proxyUpBps)}</span>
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
                    <span class="speed-val">${formatSpeed(snapshot.speed.directDownBps)}</span>
                  </div>
                  <div class="speed-line secondary" data-drag-region>
                    <span class="arrow-up">↑</span>
                    <span class="speed-val">${formatSpeed(snapshot.speed.directUpBps)}</span>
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
            <path d="${proxySpark.area}" fill="url(#gradProxy)" />
            <path d="${proxySpark.line}" fill="none" stroke="var(--accent-proxy)" stroke-width="1.65" stroke-linejoin="round" stroke-linecap="round" />
            ${
              snapshot.directSupported
                ? `<path d="${directSpark.line}" fill="none" stroke="var(--accent-direct)" stroke-width="1.4" stroke-opacity="0.92" stroke-linejoin="round" stroke-linecap="round" />`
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
            <span class="traffic-cell"><span class="arrow-down">↓</span><strong>${formatBytes(breakdown.proxy.downBytes)}</strong></span>
            <span class="traffic-cell"><span class="arrow-up">↑</span><strong>${formatBytes(breakdown.proxy.upBytes)}</strong></span>
            <span class="traffic-sum">${formatBytes(proxySum)}</span>
          </div>
          <div class="traffic-row" data-drag-region>
            <span class="traffic-ch"><span class="ch-dot direct"></span>${t.directChannel}</span>
            ${
              snapshot.directSupported
                ? `
                  <span class="traffic-cell"><span class="arrow-down direct">↓</span><strong>${formatBytes(breakdown.direct.downBytes)}</strong></span>
                  <span class="traffic-cell"><span class="arrow-up">↑</span><strong>${formatBytes(breakdown.direct.upBytes)}</strong></span>
                  <span class="traffic-sum">${formatBytes(directSum)}</span>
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
            <span class="traffic-cell"><span class="arrow-down">↓</span><strong>${formatBytes(breakdown.total.downBytes)}</strong></span>
            <span class="traffic-cell"><span class="arrow-up">↑</span><strong>${formatBytes(breakdown.total.upBytes)}</strong></span>
            <span class="traffic-sum">${formatBytes(totalSum)}</span>
          </div>
        </div>
      </div>

      ${settingsHtml}
    </div>
  `;
}

function render(): void {
  document.documentElement.dataset.theme = state.settings.theme;
  document.documentElement.lang = state.settings.language === "zh" ? "zh-CN" : "en";
  const draggableClass = state.settings.locked ? "" : "draggable";
  const compactClass = state.settings.compactMode ? "compact" : "";

  appRoot.innerHTML = `
    <div class="shell">
      <div class="card ${draggableClass} ${compactClass}" style="opacity: ${state.settings.opacity.toFixed(2)}" data-drag-region>
        ${state.settings.compactMode ? renderCompact() : renderExpanded()}
      </div>
    </div>
  `;

  syncWindowSize();
}

function pushSnapshot(snap: WidgetSnapshot): void {
  state.snapshot = snap;
  state.proxyDownHistory.push(snap.speed.proxyDownBps);
  state.directDownHistory.push(snap.speed.directDownBps);
  if (state.proxyDownHistory.length > MAX_HISTORY) state.proxyDownHistory.shift();
  if (state.directDownHistory.length > MAX_HISTORY) state.directDownHistory.shift();
  render();
}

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

  const scopeBtn = target.closest<HTMLButtonElement>("[data-scope]");
  if (scopeBtn) {
    const scope = scopeBtn.dataset.scope as TrafficScope;
    if (scope === "today" || scope === "total" || scope === "session") {
      state.trafficScope = scope;
      render();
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
    case "toggle-compact":
      state.settingsOpen = false;
      void applySettingsPatch({ compactMode: !state.settings.compactMode });
      break;
    case "toggle-settings":
      state.settingsOpen = !state.settingsOpen;
      render();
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
    }
  }
});

appRoot.addEventListener("change", (e) => {
  const target = e.target as HTMLInputElement | null;
  if (target?.dataset.action === "opacity") {
    const val = Number(target.value) / 100;
    if (Number.isFinite(val)) {
      void applySettingsPatch({ opacity: Math.min(Math.max(val, 0.55), 1) });
    }
  }
});

async function bootstrap(): Promise<void> {
  render();
  try {
    const [settings, snapshot] = await Promise.all([
      invoke<AppSettings>("get_settings"),
      invoke<WidgetSnapshot>("get_snapshot"),
    ]);
    state.settings = settings;
    pushSnapshot(snapshot);

    await listen<WidgetSnapshot>("telemetry://snapshot", (event) => {
      pushSnapshot(event.payload);
    });
    await listen<AppSettings>("settings://changed", (event) => {
      state.settings = event.payload;
      render();
    });
  } catch {
    render();
  }
}

void bootstrap();
