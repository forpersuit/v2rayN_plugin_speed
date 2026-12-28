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
  formatSpeedParts,
} from "./format";
import { type Language, getMessages } from "./i18n";

type TrafficScope = "today" | "total" | "session";

const MAX_HISTORY = 28;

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

function getTargetWindowSize(): [number, number] {
  if (state.settings.compactMode) {
    return [316, 66];
  }
  const hasNotice = state.snapshot.state !== "connected";
  const baseH = hasNotice ? 290 : 254;
  const extraSettingsH = state.settingsOpen ? 166 : 0;
  return [316, baseH + extraSettingsH];
}

let lastSizeKey = "";
async function syncWindowSize(): Promise<void> {
  const [w, h] = getTargetWindowSize();
  const key = `${w}x${h}`;
  if (key === lastSizeKey) return;
  lastSizeKey = key;
  try {
    await invoke("set_widget_size", { width: w, height: h });
  } catch {
    // Ignored outside Tauri runtime
  }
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

function statusDotClass(): string {
  if (state.snapshot.state === "connected") return "status-dot connected";
  if (
    state.snapshot.state === "error" ||
    state.snapshot.state === "data_dir_not_found"
  ) {
    return "status-dot error";
  }
  return "status-dot";
}

function renderCompact(): string {
  const { snapshot, settings } = state;
  const t = getMessages(settings.language);
  const nodeName = snapshot.node?.remarks || t.noNodeConnected;
  const pDown = formatCompactSpeed(snapshot.speed.proxyDownBps);
  const pUp = formatCompactSpeed(snapshot.speed.proxyUpBps);
  const dDown = formatCompactSpeed(snapshot.speed.directDownBps);
  const dUp = formatCompactSpeed(snapshot.speed.directUpBps);

  return `
    <div class="compact-stack" data-drag-region>
      <div class="compact-top" data-drag-region>
        <div class="node-wrap" data-drag-region>
          <span class="${statusDotClass()}"></span>
          <span class="node-name" title="${escapeHtml(nodeName)}" data-drag-region>${escapeHtml(nodeName)}</span>
        </div>
        <div class="actions">
          <button class="icon-btn" data-action="toggle-compact" title="${t.expandView}" aria-label="${t.expandView}">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
              <polyline points="6 9 12 15 18 9"></polyline>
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
      <div class="compact-bottom" data-drag-region>
        <span class="compact-ch" data-drag-region>
          <span class="ch-dot proxy"></span>
          <span>${t.proxyChannel}</span>
          <strong>↓${pDown}</strong>
          <span>↑${pUp}</span>
        </span>
        <span class="compact-ch" data-drag-region>
          <span class="ch-dot direct"></span>
          <span>${t.directChannel}</span>
          ${
            snapshot.directSupported
              ? `<strong>↓${dDown}</strong><span>↑${dUp}</span>`
              : `<span>${t.directUnavailable}</span>`
          }
        </span>
      </div>
    </div>
  `;
}

function renderExpanded(): string {
  const { snapshot, settings, settingsOpen } = state;
  const t = getMessages(settings.language);
  const nodeName = snapshot.node?.remarks || t.waitingNode;
  const proto = snapshot.node?.protocol || "";

  const pDown = formatSpeedParts(snapshot.speed.proxyDownBps);
  const pUp = formatSpeedParts(snapshot.speed.proxyUpBps);
  const dDown = formatSpeedParts(snapshot.speed.directDownBps);
  const dUp = formatSpeedParts(snapshot.speed.directUpBps);

  const sharedPeak = Math.max(
    ...state.proxyDownHistory,
    ...state.directDownHistory,
    1024
  );
  const proxySpark = buildSparklinePath(
    state.proxyDownHistory,
    284,
    16,
    sharedPeak,
    2
  );
  const directSpark = buildSparklinePath(
    state.directDownHistory,
    284,
    16,
    sharedPeak,
    2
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
        <span class="${statusDotClass()}"></span>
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
        <button class="icon-btn" data-action="toggle-compact" title="${t.compactMode}" aria-label="${t.compactMode}">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
            <polyline points="18 15 12 9 6 15"></polyline>
          </svg>
        </button>
        <button class="icon-btn ${settingsOpen ? "active" : ""}" data-action="toggle-settings" title="${t.settings}" aria-label="${t.settings}">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
            <circle cx="12" cy="12" r="3"></circle>
            <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51h.01a1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"></path>
          </svg>
        </button>
      </div>
    </div>

    ${noticeHtml}

    <div class="channels-box" data-drag-region>
      <div class="channel-row" data-drag-region>
        <span class="channel-tag" data-drag-region>
          <span class="channel-bar proxy"></span>
          ${t.proxyChannel}
        </span>
        <div class="channel-speed" data-drag-region>
          <span class="arrow-down">↓</span>
          <span class="speed-num">${pDown.num}</span>
          <span class="speed-unit">${pDown.unit}</span>
        </div>
        <div class="channel-speed" data-drag-region>
          <span class="arrow-up">↑</span>
          <span class="speed-num">${pUp.num}</span>
          <span class="speed-unit">${pUp.unit}</span>
        </div>
      </div>

      <div class="channel-row" data-drag-region>
        <span class="channel-tag" data-drag-region>
          <span class="channel-bar direct"></span>
          ${t.directChannel}
        </span>
        ${
          snapshot.directSupported
            ? `
              <div class="channel-speed" data-drag-region>
                <span class="arrow-down">↓</span>
                <span class="speed-num">${dDown.num}</span>
                <span class="speed-unit">${dDown.unit}</span>
              </div>
              <div class="channel-speed" data-drag-region>
                <span class="arrow-up">↑</span>
                <span class="speed-num">${dUp.num}</span>
                <span class="speed-unit">${dUp.unit}</span>
              </div>
            `
            : `<span class="speed-na" data-drag-region>${t.directUnavailable} (sing-box)</span>`
        }
      </div>
    </div>

    <div class="spark-wrap" data-drag-region>
      <svg class="spark-svg" viewBox="0 0 284 16" preserveAspectRatio="none">
        <defs>
          <linearGradient id="gradProxy" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="#38bdf8" stop-opacity="0.34" />
            <stop offset="100%" stop-color="#38bdf8" stop-opacity="0.02" />
          </linearGradient>
        </defs>
        <path d="${proxySpark.area}" fill="url(#gradProxy)" />
        <path d="${proxySpark.line}" fill="none" stroke="var(--accent-proxy)" stroke-width="1.4" stroke-linejoin="round" />
        ${
          snapshot.directSupported
            ? `<path d="${directSpark.line}" fill="none" stroke="var(--accent-direct)" stroke-width="1.2" stroke-opacity="0.9" stroke-linejoin="round" />`
            : ""
        }
      </svg>
    </div>

    <div class="traffic-section">
      <div class="traffic-header">
        <span class="traffic-title" data-drag-region>Traffic</span>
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
                <span class="traffic-cell"><span class="arrow-down">↓</span><strong>${formatBytes(breakdown.direct.downBytes)}</strong></span>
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
  `;
}

function render(): void {
  document.documentElement.dataset.theme = state.settings.theme;
  document.documentElement.lang = state.settings.language === "zh" ? "zh-CN" : "en";
  const draggableClass = state.settings.locked ? "" : "draggable";

  appRoot.innerHTML = `
    <div class="shell">
      <div class="card ${draggableClass}" style="opacity: ${state.settings.opacity.toFixed(2)}" data-drag-region>
        ${state.settings.compactMode ? renderCompact() : renderExpanded()}
      </div>
    </div>
  `;

  void syncWindowSize();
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
