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
pub struct ChannelTraffic {
    pub up_bytes: u64,
    pub down_bytes: u64,
}

impl ChannelTraffic {
    pub fn add_pair(a: Self, b: Self) -> Self {
        Self {
            up_bytes: a.up_bytes.saturating_add(b.up_bytes),
            down_bytes: a.down_bytes.saturating_add(b.down_bytes),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficBreakdown {
    pub proxy: ChannelTraffic,
    pub direct: ChannelTraffic,
    pub total: ChannelTraffic,
}

impl TrafficBreakdown {
    pub fn from_channels(proxy: ChannelTraffic, direct: ChannelTraffic) -> Self {
        Self {
            proxy,
            direct,
            total: ChannelTraffic::add_pair(proxy, direct),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficStats {
    pub today: TrafficBreakdown,
    pub total: TrafficBreakdown,
    pub session: TrafficBreakdown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetSnapshot {
    pub state: CollectorState,
    pub message_code: String,
    pub message_detail: Option<String>,
    pub data_dir: Option<String>,
    pub monitor_endpoint: Option<String>,
    pub direct_supported: bool,
    pub node: Option<NodeInfo>,
    pub speed: SpeedMetrics,
    pub traffic: TrafficStats,
    pub updated_at_ms: u64,
}

impl WidgetSnapshot {
    pub fn initial() -> Self {
        Self {
            state: CollectorState::WaitingForCore,
            message_code: "initializing".to_string(),
            message_detail: None,
            data_dir: None,
            monitor_endpoint: None,
            direct_supported: true,
            node: None,
            speed: SpeedMetrics::default(),
            traffic: TrafficStats::default(),
            updated_at_ms: now_ms(),
        }
    }
}

fn default_language() -> String {
    "en".to_string()
}

fn default_font_scale() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub v2rayn_data_dir: Option<String>,
    pub always_on_top: bool,
    pub locked: bool,
    pub compact_mode: bool,
    pub theme: String,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_font_scale")]
    pub font_scale: f32,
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
            language: default_language(),
            font_scale: default_font_scale(),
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
