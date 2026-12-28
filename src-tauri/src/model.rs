use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectorState {
    Connected,
    WaitingForCore,
    StatsDisabled,
    DataDirNotFound,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeInfo {
    pub index_id: String,
    pub remarks: String,
    pub protocol: String,
    pub address: String,
    pub port: i64,
    pub core_type: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedMetrics {
    pub proxy_up_bps: u64,
    pub proxy_down_bps: u64,
    pub direct_up_bps: u64,
    pub direct_down_bps: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficStats {
    pub today_up_bytes: u64,
    pub today_down_bytes: u64,
    pub total_up_bytes: u64,
    pub total_down_bytes: u64,
    pub session_up_bytes: u64,
    pub session_down_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetSnapshot {
    pub state: CollectorState,
    pub message: String,
    pub data_dir: Option<String>,
    pub monitor_endpoint: Option<String>,
    pub node: Option<NodeInfo>,
    pub speed: SpeedMetrics,
    pub traffic: TrafficStats,
    pub updated_at_ms: u64,
}

impl WidgetSnapshot {
    pub fn initial() -> Self {
        Self {
            state: CollectorState::WaitingForCore,
            message: "正在初始化 v2rayN 监控…".to_string(),
            data_dir: None,
            monitor_endpoint: None,
            node: None,
            speed: SpeedMetrics::default(),
            traffic: TrafficStats::default(),
            updated_at_ms: now_ms(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub v2rayn_data_dir: Option<String>,
    pub always_on_top: bool,
    pub locked: bool,
    pub compact_mode: bool,
    pub theme: String,
    pub opacity: f32,
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            v2rayn_data_dir: None,
            always_on_top: true,
            locked: false,
            compact_mode: false,
            theme: "dark".to_string(),
            opacity: 0.94,
            window_x: None,
            window_y: None,
        }
    }
}

pub fn now_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
