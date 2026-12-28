use crate::model::AppSettings;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

const APP_CONFIG_DIR: &str = "v2rayn-speed-widget";
const SETTINGS_FILE: &str = "settings.json";
const DIRECT_TRAFFIC_FILE: &str = "direct_traffic.json";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectTrafficRecord {
    pub today_up_bytes: u64,
    pub today_down_bytes: u64,
    pub total_up_bytes: u64,
    pub total_down_bytes: u64,
    pub date_ticks: i64,
}

fn config_file_path(filename: &str) -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join(APP_CONFIG_DIR).join(filename))
}

pub fn settings_path() -> Option<PathBuf> {
    config_file_path(SETTINGS_FILE)
}

pub fn load_settings() -> AppSettings {
    let Some(path) = settings_path() else {
        return AppSettings::default();
    };
    let Ok(raw) = fs::read_to_string(&path) else {
        return AppSettings::default();
    };
    serde_json::from_str::<AppSettings>(&raw).unwrap_or_default()
}

pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    let path = settings_path().ok_or_else(|| "Unable to locate system config directory".to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create config directory: {e}"))?;
    }
    let payload = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("Failed to serialize settings: {e}"))?;
    fs::write(&path, payload).map_err(|e| format!("Failed to write settings file: {e}"))
}

pub fn load_direct_traffic(today_ticks: i64) -> DirectTrafficRecord {
    let Some(path) = config_file_path(DIRECT_TRAFFIC_FILE) else {
        return DirectTrafficRecord {
            date_ticks: today_ticks,
            ..Default::default()
        };
    };
    let Ok(raw) = fs::read_to_string(&path) else {
        return DirectTrafficRecord {
            date_ticks: today_ticks,
            ..Default::default()
        };
    };
    let mut rec = serde_json::from_str::<DirectTrafficRecord>(&raw).unwrap_or_default();
    if rec.date_ticks != today_ticks {
        rec.today_up_bytes = 0;
        rec.today_down_bytes = 0;
        rec.date_ticks = today_ticks;
    }
    rec
}

pub fn save_direct_traffic(record: &DirectTrafficRecord) {
    let Some(path) = config_file_path(DIRECT_TRAFFIC_FILE) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(payload) = serde_json::to_string_pretty(record) {
        let _ = fs::write(path, payload);
    }
}
