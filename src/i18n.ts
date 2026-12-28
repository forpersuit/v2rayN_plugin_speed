export type Language = "en" | "zh";

export interface Messages {
  noNodeConnected: string;
  waitingNode: string;
  proxyChannel: string;
  directChannel: string;
  totalChannel: string;
  directUnavailable: string;
  trafficTitle: string;
  throughputTitle: string;
  scopeToday: string;
  scopeTotal: string;
  scopeSession: string;
  pinTop: string;
  lockPos: string;
  unlockPos: string;
  compactMode: string;
  expandView: string;
  settings: string;
  dataDir: string;
  dataDirTip: string;
  autoDetect: string;
  browse: string;
  autoBtn: string;
  pickDirTitle: string;
  opacity: string;
  fontSize: string;
  language: string;
  appearance: string;
  themeLight: string;
  themeDark: string;
  resetSession: string;
  quit: string;
  retry: string;
  selectDir: string;
  statusMsg: (code: string, detail: string | null) => string;
}

const EN: Messages = {
  noNodeConnected: "No active node",
  waitingNode: "Waiting for node",
  proxyChannel: "Proxy",
  directChannel: "Direct",
  totalChannel: "Total",
  directUnavailable: "N/A",
  trafficTitle: "Traffic",
  throughputTitle: "Throughput · 30s",
  scopeToday: "Today",
  scopeTotal: "Total",
  scopeSession: "Session",
  pinTop: "Always on top",
  lockPos: "Lock position",
  unlockPos: "Unlock drag",
  compactMode: "Compact mode",
  expandView: "Expand view",
  settings: "Settings",
  dataDir: "v2rayN Dir",
  dataDirTip: "Select the v2rayN installation or data folder containing guiConfigs/ and binConfigs/. Leave on Auto to detect automatically.",
  autoDetect: "Auto-detect",
  browse: "Browse",
  autoBtn: "Auto",
  pickDirTitle: "Select v2rayN root folder (contains guiConfigs / binConfigs)",
  opacity: "Opacity",
  fontSize: "Text Size",
  language: "Language",
  appearance: "Actions",
  themeLight: "Light",
  themeDark: "Dark",
  resetSession: "Reset Session",
  quit: "Quit",
  retry: "Retry",
  selectDir: "Browse",
  statusMsg(code, detail) {
    switch (code) {
      case "initializing":
        return "Initializing v2rayN monitor…";
      case "data_dir_not_found":
        return "v2rayN data folder not found. Select it in Settings.";
      case "stats_disabled":
        return "Enable 'Real-time speed' or 'Traffic statistics' in v2rayN.";
      case "waiting_core_config":
        return "Waiting for v2rayN to start proxy core…";
      case "connecting_core":
        return "Connecting to proxy core metrics…";
      case "waiting_xray":
        return detail ? `Waiting for Xray core (${detail})…` : "Waiting for Xray core…";
      case "waiting_singbox":
        return detail ? `Waiting for sing-box / mihomo (${detail})…` : "Waiting for sing-box…";
      case "invalid_clash_addr":
        return detail ? `Invalid Clash API address: ${detail}` : "Invalid Clash API address";
      case "config_error":
        return detail || "Failed to parse v2rayN configuration";
      default:
        return detail || "Waiting for v2rayN…";
    }
  },
};

const ZH: Messages = {
  noNodeConnected: "未连接节点",
  waitingNode: "等待节点连接",
  proxyChannel: "代理",
  directChannel: "直连",
  totalChannel: "总计",
  directUnavailable: "不支持",
  trafficTitle: "流量统计",
  throughputTitle: "实时吞吐 · 30s",
  scopeToday: "今日",
  scopeTotal: "累计",
  scopeSession: "会话",
  pinTop: "窗口置顶",
  lockPos: "锁定位置",
  unlockPos: "解锁拖动",
  compactMode: "紧凑模式",
  expandView: "展开视图",
  settings: "设置",
  dataDir: "v2rayN 目录",
  dataDirTip: "请选择包含 guiConfigs/ 和 binConfigs/ 的 v2rayN 安装或数据目录；点击「自动」可恢复自动探测。",
  autoDetect: "自动探测",
  browse: "选择",
  autoBtn: "自动",
  pickDirTitle: "选择 v2rayN 根目录（含 guiConfigs / binConfigs）",
  opacity: "不透明度",
  fontSize: "字体缩放",
  language: "语言",
  appearance: "快捷操作",
  themeLight: "浅色",
  themeDark: "深色",
  resetSession: "清会话",
  quit: "退出",
  retry: "重试",
  selectDir: "选择目录",
  statusMsg(code, detail) {
    switch (code) {
      case "initializing":
        return "正在初始化 v2rayN 监控…";
      case "data_dir_not_found":
        return "未找到 v2rayN 数据目录，请在设置中指定";
      case "stats_disabled":
        return "请在 v2rayN 设置中开启「显示实时网速」或「启用流量统计」";
      case "waiting_core_config":
        return "等待 v2rayN 生成内核配置并启动代理…";
      case "connecting_core":
        return "正在连接代理内核监控口…";
      case "waiting_xray":
        return detail ? `等待 Xray 代理运行 (${detail})…` : "等待 Xray 代理运行…";
      case "waiting_singbox":
        return detail ? `等待 sing-box / mihomo 运行 (${detail})…` : "等待 sing-box 运行…";
      case "invalid_clash_addr":
        return detail ? `无效的 Clash API 地址: ${detail}` : "无效的 Clash API 地址";
      case "config_error":
        return detail || "解析 v2rayN 配置文件失败";
      default:
        return detail || "正在连接 v2rayN…";
    }
  },
};

export function getMessages(lang: Language): Messages {
  return lang === "zh" ? ZH : EN;
}
