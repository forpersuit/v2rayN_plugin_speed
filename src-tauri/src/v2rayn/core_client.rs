use crate::model::SpeedMetrics;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct XrayCounters {
    pub proxy_up_bytes: u64,
    pub proxy_down_bytes: u64,
    pub direct_up_bytes: u64,
    pub direct_down_bytes: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpeedSample {
    pub speed: SpeedMetrics,
    /// Proxy bytes transferred during this sample interval.
    pub delta_proxy_up_bytes: u64,
    pub delta_proxy_down_bytes: u64,
    /// Direct bytes transferred during this sample interval.
    pub delta_direct_up_bytes: u64,
    pub delta_direct_down_bytes: u64,
    /// Whether the active core exposes separate direct-channel counters.
    pub direct_supported: bool,
}

/// Parses Xray `/debug/vars` JSON output into cumulative outbound byte counters.
/// Matches `StatisticsXrayService.cs` tagging rules (`proxy*` and `direct`).
pub fn parse_xray_debug_vars(raw: &str) -> Option<XrayCounters> {
    let root: Value = serde_json::from_str(raw).ok()?;
    let outbound = root.get("stats")?.get("outbound")?.as_object()?;

    let mut counters = XrayCounters::default();
    for (tag, val) in outbound {
        let Some(obj) = val.as_object() else {
            continue;
        };
        let up = obj.get("uplink").and_then(|v| v.as_u64()).unwrap_or(0);
        let down = obj.get("downlink").and_then(|v| v.as_u64()).unwrap_or(0);

        if tag.starts_with("proxy") {
            counters.proxy_up_bytes = counters.proxy_up_bytes.saturating_add(up);
            counters.proxy_down_bytes = counters.proxy_down_bytes.saturating_add(down);
        } else if tag == "direct" {
            counters.direct_up_bytes = counters.direct_up_bytes.saturating_add(up);
            counters.direct_down_bytes = counters.direct_down_bytes.saturating_add(down);
        }
    }

    Some(counters)
}

/// Stateful differ for cumulative Xray counters.
/// Safely handles first sample and core restarts (counter resets).
#[derive(Debug, Default)]
pub struct XrayCounterTracker {
    prev: Option<XrayCounters>,
}

impl XrayCounterTracker {
    pub fn reset(&mut self) {
        self.prev = None;
    }

    pub fn update(&mut self, current: XrayCounters, elapsed_secs: f64) -> SpeedSample {
        let Some(prev) = self.prev else {
            self.prev = Some(current);
            return SpeedSample {
                direct_supported: true,
                ..Default::default()
            };
        };

        // Counter decreased => Xray restarted; treat current value as fresh baseline.
        if current.proxy_down_bytes < prev.proxy_down_bytes
            || current.proxy_up_bytes < prev.proxy_up_bytes
            || current.direct_down_bytes < prev.direct_down_bytes
            || current.direct_up_bytes < prev.direct_up_bytes
        {
            self.prev = Some(current);
            return SpeedSample {
                direct_supported: true,
                ..Default::default()
            };
        }

        let dt = elapsed_secs.max(0.2);
        let d_proxy_up = current.proxy_up_bytes.saturating_sub(prev.proxy_up_bytes);
        let d_proxy_down = current.proxy_down_bytes.saturating_sub(prev.proxy_down_bytes);
        let d_direct_up = current.direct_up_bytes.saturating_sub(prev.direct_up_bytes);
        let d_direct_down = current.direct_down_bytes.saturating_sub(prev.direct_down_bytes);

        self.prev = Some(current);

        SpeedSample {
            speed: SpeedMetrics {
                proxy_up_bps: ((d_proxy_up as f64) / dt).round() as u64,
                proxy_down_bps: ((d_proxy_down as f64) / dt).round() as u64,
                direct_up_bps: ((d_direct_up as f64) / dt).round() as u64,
                direct_down_bps: ((d_direct_down as f64) / dt).round() as u64,
            },
            delta_proxy_up_bytes: d_proxy_up,
            delta_proxy_down_bytes: d_proxy_down,
            delta_direct_up_bytes: d_direct_up,
            delta_direct_down_bytes: d_direct_down,
            direct_supported: true,
        }
    }
}

#[derive(Debug, Deserialize)]
struct ClashTrafficPayload {
    #[serde(default)]
    up: u64,
    #[serde(default)]
    down: u64,
}

/// Parses sing-box / mihomo `ws://<addr>/traffic` JSON frame (`{"up": ..., "down": ...}` in bytes/sec).
/// Note: Clash `/traffic` aggregates mixed traffic and does not split direct vs proxy outbounds.
pub fn parse_clash_traffic_frame(raw: &str) -> Option<SpeedSample> {
    let payload: ClashTrafficPayload = serde_json::from_str(raw).ok()?;
    Some(SpeedSample {
        speed: SpeedMetrics {
            proxy_up_bps: payload.up,
            proxy_down_bps: payload.down,
            direct_up_bps: 0,
            direct_down_bps: 0,
        },
        delta_proxy_up_bytes: payload.up,
        delta_proxy_down_bytes: payload.down,
        delta_direct_up_bytes: 0,
        delta_direct_down_bytes: 0,
        direct_supported: false,
    })
}

pub async fn fetch_xray_counters(
    client: &reqwest::Client,
    addr: &str,
) -> Result<XrayCounters, String> {
    let url = format!("http://{addr}/debug/vars");
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Cannot connect to Xray metrics {addr}: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Xray metrics returned HTTP {}", resp.status()));
    }

    let body = resp
        .text()
        .await
        .map_err(|e| format!("Failed reading Xray metrics response: {e}"))?;

    parse_xray_debug_vars(&body)
        .ok_or_else(|| "Missing stats.outbound in Xray /debug/vars".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_multiple_proxy_outbound_tags_and_separates_direct() {
        let sample = r#"{
            "stats": {
                "outbound": {
                    "proxy": { "uplink": 1000, "downlink": 5000 },
                    "proxy-2": { "uplink": 250, "downlink": 750 },
                    "direct": { "uplink": 300, "downlink": 900 },
                    "block": { "uplink": 999, "downlink": 999 }
                }
            }
        }"#;

        let c = parse_xray_debug_vars(sample).unwrap();
        assert_eq!(c.proxy_up_bytes, 1250);
        assert_eq!(c.proxy_down_bytes, 5750);
        assert_eq!(c.direct_up_bytes, 300);
        assert_eq!(c.direct_down_bytes, 900);
    }

    #[test]
    fn tracker_computes_dual_channel_rates_and_recovers_after_restart() {
        let mut tracker = XrayCounterTracker::default();

        // First sample establishes baseline with zero rate.
        let s0 = tracker.update(
            XrayCounters {
                proxy_up_bytes: 10_000,
                proxy_down_bytes: 50_000,
                direct_up_bytes: 1_000,
                direct_down_bytes: 2_000,
            },
            1.0,
        );
        assert!(s0.direct_supported);
        assert_eq!(s0.speed.proxy_down_bps, 0);
        assert_eq!(s0.delta_direct_down_bytes, 0);

        // Second sample after 1s -> exact diff for both proxy and direct channels.
        let s1 = tracker.update(
            XrayCounters {
                proxy_up_bytes: 12_048,
                proxy_down_bytes: 70_480,
                direct_up_bytes: 1_500,
                direct_down_bytes: 3_500,
            },
            1.0,
        );
        assert_eq!(s1.speed.proxy_up_bps, 2048);
        assert_eq!(s1.speed.proxy_down_bps, 20_480);
        assert_eq!(s1.delta_proxy_up_bytes, 2048);
        assert_eq!(s1.delta_proxy_down_bytes, 20_480);
        assert_eq!(s1.speed.direct_up_bps, 500);
        assert_eq!(s1.speed.direct_down_bps, 1500);
        assert_eq!(s1.delta_direct_up_bytes, 500);
        assert_eq!(s1.delta_direct_down_bytes, 1500);

        // Core restarted -> counters dropped; must not underflow or spike.
        let s2 = tracker.update(
            XrayCounters {
                proxy_up_bytes: 100,
                proxy_down_bytes: 200,
                direct_up_bytes: 10,
                direct_down_bytes: 20,
            },
            1.0,
        );
        assert_eq!(s2.speed.proxy_down_bps, 0);
        assert_eq!(s2.delta_direct_down_bytes, 0);

        // Next sample after restart resumes accurately.
        let s3 = tracker.update(
            XrayCounters {
                proxy_up_bytes: 1100,
                proxy_down_bytes: 5200,
                direct_up_bytes: 310,
                direct_down_bytes: 820,
            },
            1.0,
        );
        assert_eq!(s3.speed.proxy_up_bps, 1000);
        assert_eq!(s3.speed.proxy_down_bps, 5000);
        assert_eq!(s3.speed.direct_up_bps, 300);
        assert_eq!(s3.speed.direct_down_bps, 800);
    }

    #[test]
    fn parses_clash_websocket_traffic_frame_and_marks_direct_unsupported() {
        let frame = r#"{"up": 12345, "down": 678900}"#;
        let sample = parse_clash_traffic_frame(frame).unwrap();
        assert!(!sample.direct_supported);
        assert_eq!(sample.speed.proxy_up_bps, 12345);
        assert_eq!(sample.speed.proxy_down_bps, 678900);
        assert_eq!(sample.delta_proxy_up_bytes, 12345);
        assert_eq!(sample.delta_proxy_down_bytes, 678900);
        assert_eq!(sample.delta_direct_up_bytes, 0);
    }
}
