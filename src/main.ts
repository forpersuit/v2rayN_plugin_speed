import "./styles.css";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import {
  type AppSettings,
  type WidgetSnapshot,
  buildSparklinePath,
  formatBytes,
  formatSpeed,
  formatSpeedParts,
} from "./format";

type TrafficScope = "today" | "total" | "session";

const MAX_HISTORY = 28;

const state: {
  snapshot: WidgetSnapshot;
  settings: AppSettings;
  trafficScope: TrafficScope;
  settingsOpen: boolean;
  downHistory: number[];
  upHistory: number[];
} = {
  snapshot: {
    state: "waiting_for_core",
    message: "正在连接 v2rayN…",
    dataDir: null,
    monitorEndpoint: null,
    node: null,
    speed: { proxyUpBps: 0, proxyDownBps: 0, directUpBps: 0, directDownBps: 0 },
    traffic: {
      todayUpBytes: 0,
      todayDownBytes: 0,
      totalUpBytes: 0,
      totalDownBytes: 0,
      sessionUpBytes: 0,
      sessionDownBytes: 0,
    },
    updatedAtMs: 0,
  },
  settings: {
    v2raynDataDir: null,
    alwaysOnTop: true,
    locked: false,
    compactMode: false,
    theme: "dark",
    opacity: 0.94,
    windowX: null,
    windowY: null,
  },
  trafficScope: "today",
  settingsOpen: false,
  downHistory: Array(MAX_HISTORY).fill(0),
  upHistory: Array(MAX_HISTORY).fill(0),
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
    return [292, 60];
  }
  const hasNotice = state.snapshot.state !== "connected";
  const baseH = hasNotice ? 210 : 176;
  const extraSettingsH = state.settingsOpen ? 148 : 0;
  return [288, baseH + extraSettingsH];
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
    // Ignored outside Tauri runtime (e.g., browser dev preview)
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
  try {
    const selected = await open({
      directory: true,
      multiple: false,
      title: "选择 v2rayN 根目录（含 guiConfigs / binConfigs）",
    });
    if (typeof selected === "string" && selected.length > 0) {
      await applySettingsPatch({ v2raynDataDir: selected });
    }
  } catch {
    // Dialog cancelled or unavailable
  }
}

function activeTrafficPair(): { up: number; down: number } {
  const t = state.snapshot.traffic;
  switch (state.trafficScope) {
    case "today":
      return { up: t.todayUpBytes, down: t.todayDownBytes };
    case "total":
      return { up: t.totalUpBytes, down: t.totalDownBytes };
    case "session":
      return { up: t.sessionUpBytes, down: t.sessionDownBytes };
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
  const nodeName = snapshot.node?.remarks || "未连接节点";
  const up = formatSpeed(snapshot.speed.proxyUpBps);
  const down = formatSpeed(snapshot.speed.proxyDownBps);

  return `
    <div class="compact-row" data-drag-region>
      <div class="compact-left" data-drag-region>
        <span class="${statusDotClass()}"></span>
        <span class="node-name" title="${escapeHtml(nodeName)}" data-drag-region>${escapeHtml(nodeName)}</span>
      </div>
      <div class="compact-speeds" data-drag-region>
        <span class="compact-speed-item"><span class="arrow-up">↑</span>${up}</span>
        <span class="compact-speed-item"><span class="arrow-down">↓</span>${down}</span>
      </div>
      <div class="actions">
        <button class="icon-btn" data-action="toggle-compact" title="展开视图" aria-label="展开视图">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
            <polyline points="6 9 12 15 18 9"></polyline>
          </svg>
        </button>
        <button class="icon-btn ${settings.locked ? "active" : ""}" data-action="toggle-lock" title="${settings.locked ? "解锁拖动" : "锁定位置"}" aria-label="锁定位置">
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
  const nodeName = snapshot.node?.remarks || "等待节点连接";
  const proto = snapshot.node?.protocol || "";
  const upParts = formatSpeedParts(snapshot.speed.proxyUpBps);
  const downParts = formatSpeedParts(snapshot.speed.proxyDownBps);
  const traffic = activeTrafficPair();
  const downSpark = buildSparklinePath(state.downHistory, 256, 16, 2);
  const upSpark = buildSparklinePath(state.upHistory, 256, 16, 2);

  const noticeHtml =
    snapshot.state !== "connected"
      ? `
        <div class="notice-banner ${snapshot.state === "error" || snapshot.state === "data_dir_not_found" ? "error" : ""}">
          <span>${escapeHtml(snapshot.message)}</span>
          ${
            snapshot.state === "data_dir_not_found"
              ? `<button class="notice-link" data-action="pick-dir">选择目录</button>`
              : `<button class="notice-link" data-action="refresh">重试</button>`
          }
        </div>
      `
      : "";

  const settingsHtml = settingsOpen
    ? `
      <div class="settings-panel">
        <div class="setting-row">
          <span class="setting-label">数据目录</span>
          <div class="pill-btn-group">
            <span class="dir-value" title="${escapeHtml(snapshot.dataDir || "自动探测")}">${escapeHtml(snapshot.dataDir || "自动探测")}</span>
            <button class="mini-btn" data-action="pick-dir">选择</button>
            ${
              settings.v2raynDataDir
                ? `<button class="mini-btn" data-action="auto-dir">自动</button>`
                : ""
            }
          </div>
        </div>
        <div class="setting-row">
          <span class="setting-label">不透明度 ${Math.round(settings.opacity * 100)}%</span>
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
          <span class="setting-label">外观与会话</span>
          <div class="pill-btn-group">
            <button class="mini-btn" data-action="toggle-theme">${settings.theme === "dark" ? "浅色" : "深色"}</button>
            <button class="mini-btn" data-action="reset-session">清会话</button>
            <button class="mini-btn danger" data-action="quit">退出</button>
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
        <button class="icon-btn ${settings.alwaysOnTop ? "active" : ""}" data-action="toggle-top" title="置顶显示" aria-label="置顶显示">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
            <path d="M12 17v5"></path>
            <path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16h14v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V6h1a1 1 0 0 0 0-2H8a1 1 0 0 0 0 2h1z"></path>
          </svg>
        </button>
        <button class="icon-btn ${settings.locked ? "active" : ""}" data-action="toggle-lock" title="${settings.locked ? "解锁拖动" : "锁定位置"}" aria-label="锁定位置">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
            <rect x="5" y="11" width="14" height="10" rx="2"></rect>
            <path d="${settings.locked ? "M8 11V7a4 4 0 0 1 8 0v4" : "M8 11V7a4 4 0 0 1 7.6-1.7"}"></path>
          </svg>
        </button>
        <button class="icon-btn" data-action="toggle-compact" title="紧凑模式" aria-label="紧凑模式">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
            <polyline points="18 15 12 9 6 15"></polyline>
          </svg>
        </button>
        <button class="icon-btn ${settingsOpen ? "active" : ""}" data-action="toggle-settings" title="设置" aria-label="设置">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
            <circle cx="12" cy="12" r="3"></circle>
            <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51h.01a1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"></path>
          </svg>
        </button>
      </div>
    </div>

    ${noticeHtml}

    <div class="speed-grid" data-drag-region>
      <div class="speed-tile" data-drag-region>
        <span class="speed-label" data-drag-region><span class="arrow-down">↓</span> 下载</span>
        <div class="speed-val" data-drag-region>
          <span class="speed-num" data-drag-region>${downParts.num}</span>
          <span class="speed-unit" data-drag-region>${downParts.unit}</span>
        </div>
      </div>
      <div class="speed-tile" data-drag-region>
        <span class="speed-label" data-drag-region><span class="arrow-up">↑</span> 上传</span>
        <div class="speed-val" data-drag-region>
          <span class="speed-num" data-drag-region>${upParts.num}</span>
          <span class="speed-unit" data-drag-region>${upParts.unit}</span>
        </div>
      </div>
    </div>

    <div class="spark-wrap" data-drag-region>
      <svg class="spark-svg" viewBox="0 0 256 16" preserveAspectRatio="none">
        <defs>
          <linearGradient id="gradDown" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="#38bdf8" stop-opacity="0.34" />
            <stop offset="100%" stop-color="#38bdf8" stop-opacity="0.02" />
          </linearGradient>
        </defs>
        <path d="${downSpark.area}" fill="url(#gradDown)" />
        <path d="${downSpark.line}" fill="none" stroke="var(--accent-down)" stroke-width="1.4" stroke-linejoin="round" />
        <path d="${upSpark.line}" fill="none" stroke="var(--accent-up)" stroke-width="1.15" stroke-opacity="0.85" stroke-linejoin="round" />
      </svg>
    </div>

    <div class="traffic-bar">
      <div class="traffic-tabs">
        <button class="tab-btn ${state.trafficScope === "today" ? "active" : ""}" data-scope="today">今日</button>
        <button class="tab-btn ${state.trafficScope === "total" ? "active" : ""}" data-scope="total">总计</button>
        <button class="tab-btn ${state.trafficScope === "session" ? "active" : ""}" data-scope="session">会话</button>
      </div>
      <div class="traffic-nums" data-drag-region>
        <span><span class="arrow-down">↓</span><strong>${formatBytes(traffic.down)}</strong></span>
        <span><span class="arrow-up">↑</span><strong>${formatBytes(traffic.up)}</strong></span>
      </div>
    </div>

    ${settingsHtml}
  `;
}

function render(): void {
  document.documentElement.dataset.theme = state.settings.theme;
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
  state.downHistory.push(snap.speed.proxyDownBps);
  state.upHistory.push(snap.speed.proxyUpBps);
  if (state.downHistory.length > MAX_HISTORY) state.downHistory.shift();
  if (state.upHistory.length > MAX_HISTORY) state.upHistory.shift();
  render();
}

// Event delegation avoids rebinding listeners on every 1Hz telemetry tick.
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
    // Fallback preview mode if opened in a plain browser without Tauri runtime
    render();
  }
}

void bootstrap();
