pub mod config;
pub mod core_client;
pub mod discovery;
pub mod sqlite;

use crate::model::{
    now_ms, ChannelTraffic, CollectorState, NodeInfo, SpeedMetrics, TrafficBreakdown, TrafficStats,
    WidgetSnapshot,
};
use crate::provider::{DataProvider, ProviderCommand};
use crate::settings::{load_direct_traffic, save_direct_traffic, DirectTrafficRecord};
use crate::v2rayn::config::{read_gui_config, resolve_monitor_endpoints, MonitorEndpoint};
use crate::v2rayn::core_client::{
    fetch_xray_counters, parse_clash_traffic_frame, SpeedSample, XrayCounterTracker,
};
use crate::v2rayn::discovery::discover_v2rayn_dir;
use crate::v2rayn::sqlite::{query_node_and_baseline, today_dotnet_ticks, DbTrafficBaseline};
use futures_util::StreamExt;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

/// Scheme A: Zero-modification passive telemetry provider for official v2rayN.
pub struct V2rayNPassiveProvider {
    configured_dir: Option<PathBuf>,
    persist_direct: bool,
}

impl V2rayNPassiveProvider {
    pub fn new(configured_dir: Option<PathBuf>) -> Self {
        Self {
            configured_dir,
            persist_direct: true,
        }
    }

    #[cfg(test)]
    fn new_in_memory(configured_dir: Option<PathBuf>) -> Self {
        Self {
            configured_dir,
            persist_direct: false,
        }
    }
}

struct RuntimeContext {
    data_dir: Option<PathBuf>,
    node: Option<NodeInfo>,
    active_index_id: Option<String>,
    endpoints: Vec<MonitorEndpoint>,
    active_endpoint: Option<MonitorEndpoint>,
    stats_disabled: bool,
    direct_supported: bool,
    /// Proxy baseline from v2rayN `guiNDB.db` (`ServerStatItem`).
    proxy_baseline: DbTrafficBaseline,
    /// Proxy delta bytes accrued since `proxy_baseline` was loaded for the active node.
    proxy_node_accrued_up: u64,
    proxy_node_accrued_down: u64,
    /// Direct channel persistent record (v2rayN does not persist direct traffic in SQLite).
    direct_record: DirectTrafficRecord,
    direct_dirty: bool,
    persist_direct: bool,
    /// Session-scoped counters since widget start (or last manual reset).
    session_proxy_up: u64,
    session_proxy_down: u64,
    session_direct_up: u64,
    session_direct_down: u64,
    last_day_ticks: i64,
    last_speed: SpeedMetrics,
}

impl RuntimeContext {
    fn new(persist_direct: bool) -> Self {
        let today_ticks = today_dotnet_ticks();
        let direct_record = if persist_direct {
            load_direct_traffic(today_ticks)
        } else {
            DirectTrafficRecord {
                date_ticks: today_ticks,
                ..Default::default()
            }
        };
        Self {
            data_dir: None,
            node: None,
            active_index_id: None,
            endpoints: Vec::new(),
            active_endpoint: None,
            stats_disabled: false,
            direct_supported: true,
            proxy_baseline: DbTrafficBaseline::default(),
            proxy_node_accrued_up: 0,
            proxy_node_accrued_down: 0,
            direct_record,
            direct_dirty: false,
            persist_direct,
            session_proxy_up: 0,
            session_proxy_down: 0,
            session_direct_up: 0,
            session_direct_down: 0,
            last_day_ticks: today_ticks,
            last_speed: SpeedMetrics::default(),
        }
    }

    fn rollover_day_if_needed(&mut self) {
        let now_ticks = today_dotnet_ticks();
        if now_ticks != self.last_day_ticks {
            self.last_day_ticks = now_ticks;
            self.proxy_baseline.today_up_bytes = 0;
            self.proxy_baseline.today_down_bytes = 0;
            self.proxy_baseline.total_up_bytes = self
                .proxy_baseline
                .total_up_bytes
                .saturating_add(self.proxy_node_accrued_up);
            self.proxy_baseline.total_down_bytes = self
                .proxy_baseline
                .total_down_bytes
                .saturating_add(self.proxy_node_accrued_down);
            self.proxy_node_accrued_up = 0;
            self.proxy_node_accrued_down = 0;

            self.direct_record.today_up_bytes = 0;
            self.direct_record.today_down_bytes = 0;
            self.direct_record.date_ticks = now_ticks;
            self.direct_dirty = true;
        }
    }

    fn apply_sample(&mut self, sample: SpeedSample) {
        self.rollover_day_if_needed();
        self.last_speed = sample.speed;
        self.direct_supported = sample.direct_supported;

        self.proxy_node_accrued_up = self
            .proxy_node_accrued_up
            .saturating_add(sample.delta_proxy_up_bytes);
        self.proxy_node_accrued_down = self
            .proxy_node_accrued_down
            .saturating_add(sample.delta_proxy_down_bytes);
        self.session_proxy_up = self
            .session_proxy_up
            .saturating_add(sample.delta_proxy_up_bytes);
        self.session_proxy_down = self
            .session_proxy_down
            .saturating_add(sample.delta_proxy_down_bytes);

        if sample.delta_direct_up_bytes > 0 || sample.delta_direct_down_bytes > 0 {
            self.direct_record.today_up_bytes = self
                .direct_record
                .today_up_bytes
                .saturating_add(sample.delta_direct_up_bytes);
            self.direct_record.today_down_bytes = self
                .direct_record
                .today_down_bytes
                .saturating_add(sample.delta_direct_down_bytes);
            self.direct_record.total_up_bytes = self
                .direct_record
                .total_up_bytes
                .saturating_add(sample.delta_direct_up_bytes);
            self.direct_record.total_down_bytes = self
                .direct_record
                .total_down_bytes
                .saturating_add(sample.delta_direct_down_bytes);
            self.session_direct_up = self
                .session_direct_up
                .saturating_add(sample.delta_direct_up_bytes);
            self.session_direct_down = self
                .session_direct_down
                .saturating_add(sample.delta_direct_down_bytes);
            self.direct_dirty = true;
        }
    }

    fn flush_direct_if_dirty(&mut self) {
        if self.persist_direct && self.direct_dirty {
            save_direct_traffic(&self.direct_record);
            self.direct_dirty = false;
        }
    }

    fn build_snapshot(
        &self,
        state: CollectorState,
        message_code: &str,
        message_detail: Option<String>,
    ) -> WidgetSnapshot {
        let mut node = self.node.clone();
        if let (Some(n), Some(ep)) = (&mut node, &self.active_endpoint) {
            if n.core_type.is_empty() {
                n.core_type = ep.core_label().to_string();
            }
        }

        let today = TrafficBreakdown::from_channels(
            ChannelTraffic {
                up_bytes: self
                    .proxy_baseline
                    .today_up_bytes
                    .saturating_add(self.proxy_node_accrued_up),
                down_bytes: self
                    .proxy_baseline
                    .today_down_bytes
                    .saturating_add(self.proxy_node_accrued_down),
            },
            ChannelTraffic {
                up_bytes: self.direct_record.today_up_bytes,
                down_bytes: self.direct_record.today_down_bytes,
            },
        );

        let total = TrafficBreakdown::from_channels(
            ChannelTraffic {
                up_bytes: self
                    .proxy_baseline
                    .total_up_bytes
                    .saturating_add(self.proxy_node_accrued_up),
                down_bytes: self
                    .proxy_baseline
                    .total_down_bytes
                    .saturating_add(self.proxy_node_accrued_down),
            },
            ChannelTraffic {
                up_bytes: self.direct_record.total_up_bytes,
                down_bytes: self.direct_record.total_down_bytes,
            },
        );

        let session = TrafficBreakdown::from_channels(
            ChannelTraffic {
                up_bytes: self.session_proxy_up,
                down_bytes: self.session_proxy_down,
            },
            ChannelTraffic {
                up_bytes: self.session_direct_up,
                down_bytes: self.session_direct_down,
            },
        );

        WidgetSnapshot {
            state,
            message_code: message_code.to_string(),
            message_detail,
            data_dir: self
                .data_dir
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            monitor_endpoint: self.active_endpoint.as_ref().map(|e| e.display_label()),
            direct_supported: self.direct_supported,
            node,
            speed: if state == CollectorState::Connected {
                self.last_speed
            } else {
                SpeedMetrics::default()
            },
            traffic: TrafficStats {
                today,
                total,
                session,
            },
            updated_at_ms: now_ms(),
        }
    }

    fn reload_metadata(
        &mut self,
        configured_dir: Option<&Path>,
    ) -> (CollectorState, &'static str, Option<String>) {
        self.rollover_day_if_needed();
        let Some(dir) = discover_v2rayn_dir(configured_dir) else {
            self.data_dir = None;
            self.node = None;
            self.endpoints.clear();
            self.active_endpoint = None;
            return (CollectorState::DataDirNotFound, "data_dir_not_found", None);
        };

        let dir_changed = self.data_dir.as_deref() != Some(dir.as_path());
        self.data_dir = Some(dir.clone());

        let gui_cfg = match read_gui_config(&dir) {
            Ok(cfg) => cfg,
            Err(err) => {
                self.endpoints.clear();
                self.active_endpoint = None;
                return (CollectorState::Error, "config_error", Some(err));
            }
        };

        self.endpoints = resolve_monitor_endpoints(&dir, gui_cfg.enable_tun);
        self.stats_disabled = !gui_cfg.enable_statistics && !gui_cfg.display_real_time_speed;

        if let Some(index_id) = gui_cfg.index_id {
            let switched =
                self.active_index_id.as_deref() != Some(index_id.as_str()) || dir_changed;
            if switched {
                self.active_index_id = Some(index_id.clone());
                self.proxy_node_accrued_up = 0;
                self.proxy_node_accrued_down = 0;
                match query_node_and_baseline(&dir, &index_id, self.last_day_ticks) {
                    Ok(db_snap) => {
                        self.node = db_snap.node;
                        self.proxy_baseline = db_snap.baseline;
                    }
                    Err(_) => {
                        self.node = Some(NodeInfo {
                            index_id,
                            remarks: "Active Node".to_string(),
                            protocol: "Proxy".to_string(),
                            address: String::new(),
                            port: 0,
                            core_type: String::new(),
                        });
                        self.proxy_baseline = DbTrafficBaseline::default();
                    }
                }
            } else if let Ok(db_snap) = query_node_and_baseline(&dir, &index_id, self.last_day_ticks)
            {
                if db_snap.node.is_some() {
                    self.node = db_snap.node;
                }
            }
        } else {
            self.active_index_id = None;
            self.node = None;
        }

        if self.endpoints.is_empty() {
            self.active_endpoint = None;
            if self.stats_disabled {
                return (CollectorState::StatsDisabled, "stats_disabled", None);
            }
            return (CollectorState::WaitingForCore, "waiting_core_config", None);
        }

        (CollectorState::WaitingForCore, "connecting_core", None)
    }
}

fn setup_fs_watcher(
    data_dir: &Path,
    fs_tx: mpsc::UnboundedSender<()>,
) -> Option<RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if res.is_ok() {
            let _ = fs_tx.send(());
        }
    })
    .ok()?;

    let gui_dir = data_dir.join("guiConfigs");
    let bin_dir = data_dir.join("binConfigs");
    if gui_dir.is_dir() {
        let _ = watcher.watch(&gui_dir, RecursiveMode::NonRecursive);
    }
    if bin_dir.is_dir() {
        let _ = watcher.watch(&bin_dir, RecursiveMode::NonRecursive);
    }
    Some(watcher)
}

impl DataProvider for V2rayNPassiveProvider {
    fn start(
        self: Box<Self>,
        snapshot_tx: watch::Sender<WidgetSnapshot>,
        mut cmd_rx: mpsc::UnboundedReceiver<ProviderCommand>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut configured_dir = self.configured_dir;
            let mut ctx = RuntimeContext::new(self.persist_direct);
            let http_client = reqwest::Client::builder()
                .timeout(Duration::from_millis(1200))
                .no_proxy()
                .build()
                .expect("build loopback http client");

            let (fs_tx, mut fs_rx) = mpsc::unbounded_channel::<()>();
            let mut _watcher: Option<RecommendedWatcher> = None;
            let mut watched_dir: Option<PathBuf> = None;

            let (ws_tx, mut ws_rx) =
                mpsc::unbounded_channel::<Result<SpeedSample, (&'static str, Option<String>)>>();
            let mut ws_task: Option<tokio::task::JoinHandle<()>> = None;
            let mut ws_endpoint: Option<MonitorEndpoint> = None;

            let mut xray_tracker = XrayCounterTracker::default();
            let mut last_xray_tick = Instant::now();
            let mut last_meta_refresh = Instant::now() - Duration::from_secs(10);
            let mut last_direct_flush = Instant::now();

            let mut tick = tokio::time::interval(Duration::from_secs(1));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            let refresh_metadata = |ctx: &mut RuntimeContext,
                                    configured_dir: &Option<PathBuf>,
                                    watched_dir: &mut Option<PathBuf>,
                                    watcher: &mut Option<RecommendedWatcher>,
                                    fs_tx: &mpsc::UnboundedSender<()>|
             -> (CollectorState, &'static str, Option<String>) {
                let res = ctx.reload_metadata(configured_dir.as_deref());
                if ctx.data_dir != *watched_dir {
                    *watcher = ctx
                        .data_dir
                        .as_deref()
                        .and_then(|d| setup_fs_watcher(d, fs_tx.clone()));
                    *watched_dir = ctx.data_dir.clone();
                }
                res
            };

            let (init_state, init_code, init_detail) = refresh_metadata(
                &mut ctx,
                &configured_dir,
                &mut watched_dir,
                &mut _watcher,
                &fs_tx,
            );
            let _ = snapshot_tx.send(ctx.build_snapshot(init_state, init_code, init_detail));

            loop {
                tokio::select! {
                    Some(cmd) = cmd_rx.recv() => {
                        match cmd {
                            ProviderCommand::SetDataDir(new_dir) => {
                                configured_dir = new_dir;
                                xray_tracker.reset();
                                if let Some(handle) = ws_task.take() {
                                    handle.abort();
                                }
                                ws_endpoint = None;
                                let (st, code, detail) = refresh_metadata(&mut ctx, &configured_dir, &mut watched_dir, &mut _watcher, &fs_tx);
                                let _ = snapshot_tx.send(ctx.build_snapshot(st, code, detail));
                            }
                            ProviderCommand::ResetSessionTraffic => {
                                ctx.session_proxy_up = 0;
                                ctx.session_proxy_down = 0;
                                ctx.session_direct_up = 0;
                                ctx.session_direct_down = 0;
                                let cur = snapshot_tx.borrow().clone();
                                let _ = snapshot_tx.send(ctx.build_snapshot(cur.state, &cur.message_code, cur.message_detail));
                            }
                            ProviderCommand::RefreshNow => {
                                let (st, code, detail) = refresh_metadata(&mut ctx, &configured_dir, &mut watched_dir, &mut _watcher, &fs_tx);
                                let _ = snapshot_tx.send(ctx.build_snapshot(st, code, detail));
                            }
                        }
                    }

                    Some(_) = fs_rx.recv() => {
                        while fs_rx.try_recv().is_ok() {}
                        let (st, code, detail) = refresh_metadata(&mut ctx, &configured_dir, &mut watched_dir, &mut _watcher, &fs_tx);
                        last_meta_refresh = Instant::now();
                        if ctx.endpoints.is_empty() {
                            if let Some(handle) = ws_task.take() {
                                handle.abort();
                            }
                            ws_endpoint = None;
                            let _ = snapshot_tx.send(ctx.build_snapshot(st, code, detail));
                        }
                    }

                    Some(ws_res) = ws_rx.recv() => {
                        match ws_res {
                            Ok(sample) => {
                                ctx.apply_sample(sample);
                                let _ = snapshot_tx.send(ctx.build_snapshot(CollectorState::Connected, "ok", None));
                            }
                            Err((code, detail)) => {
                                let _ = snapshot_tx.send(ctx.build_snapshot(CollectorState::WaitingForCore, code, detail));
                            }
                        }
                    }

                    _ = tick.tick() => {
                        if last_direct_flush.elapsed() >= Duration::from_secs(10) {
                            ctx.flush_direct_if_dirty();
                            last_direct_flush = Instant::now();
                        }

                        if last_meta_refresh.elapsed() >= Duration::from_secs(5) || ctx.data_dir.is_none() {
                            let (st, code, detail) = refresh_metadata(&mut ctx, &configured_dir, &mut watched_dir, &mut _watcher, &fs_tx);
                            last_meta_refresh = Instant::now();
                            if ctx.data_dir.is_none() || ctx.endpoints.is_empty() {
                                if let Some(handle) = ws_task.take() {
                                    handle.abort();
                                }
                                ws_endpoint = None;
                                let _ = snapshot_tx.send(ctx.build_snapshot(st, code, detail));
                                continue;
                            }
                        }

                        let desired = ctx.endpoints.first().cloned();
                        match desired {
                            Some(MonitorEndpoint::ClashApi { addr, secret }) => {
                                let target = MonitorEndpoint::ClashApi { addr: addr.clone(), secret: secret.clone() };
                                ctx.active_endpoint = Some(target.clone());
                                ctx.direct_supported = false;
                                xray_tracker.reset();
                                if ws_endpoint.as_ref() != Some(&target) || ws_task.as_ref().map(|h| h.is_finished()).unwrap_or(true) {
                                    if let Some(handle) = ws_task.take() {
                                        handle.abort();
                                    }
                                    ws_endpoint = Some(target);
                                    ws_task = Some(spawn_clash_ws_worker(addr, secret, ws_tx.clone()));
                                }
                            }
                            Some(MonitorEndpoint::XrayMetrics { addr }) => {
                                if let Some(handle) = ws_task.take() {
                                    handle.abort();
                                }
                                ws_endpoint = None;
                                ctx.active_endpoint = Some(MonitorEndpoint::XrayMetrics { addr: addr.clone() });
                                ctx.direct_supported = true;

                                match fetch_xray_counters(&http_client, &addr).await {
                                    Ok(counters) => {
                                        let dt = last_xray_tick.elapsed().as_secs_f64();
                                        last_xray_tick = Instant::now();
                                        let sample = xray_tracker.update(counters, dt);
                                        ctx.apply_sample(sample);
                                        let _ = snapshot_tx.send(ctx.build_snapshot(CollectorState::Connected, "ok", None));
                                    }
                                    Err(_) => {
                                        let mut connected_fallback = false;
                                        for ep in ctx.endpoints.iter().skip(1) {
                                            if let MonitorEndpoint::XrayMetrics { addr: fb_addr } = ep {
                                                if let Ok(counters) = fetch_xray_counters(&http_client, fb_addr).await {
                                                    let dt = last_xray_tick.elapsed().as_secs_f64();
                                                    last_xray_tick = Instant::now();
                                                    let sample = xray_tracker.update(counters, dt);
                                                    ctx.active_endpoint = Some(ep.clone());
                                                    ctx.apply_sample(sample);
                                                    let _ = snapshot_tx.send(ctx.build_snapshot(CollectorState::Connected, "ok", None));
                                                    connected_fallback = true;
                                                    break;
                                                }
                                            }
                                        }
                                        if !connected_fallback {
                                            if ctx.stats_disabled {
                                                let _ = snapshot_tx.send(ctx.build_snapshot(CollectorState::StatsDisabled, "stats_disabled", None));
                                            } else {
                                                let _ = snapshot_tx.send(ctx.build_snapshot(CollectorState::WaitingForCore, "waiting_xray", Some(addr)));
                                            }
                                        }
                                    }
                                }
                            }
                            None => {
                                if let Some(handle) = ws_task.take() {
                                    handle.abort();
                                }
                                ws_endpoint = None;
                            }
                        }
                    }
                }
            }
        })
    }
}

fn spawn_clash_ws_worker(
    addr: String,
    secret: Option<String>,
    tx: mpsc::UnboundedSender<Result<SpeedSample, (&'static str, Option<String>)>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let url = format!("ws://{addr}/traffic");
        loop {
            let req = match url.as_str().into_client_request() {
                Ok(mut r) => {
                    if let Some(ref sec) = secret {
                        if let Ok(val) = HeaderValue::from_str(&format!("Bearer {sec}")) {
                            r.headers_mut().insert("Authorization", val);
                        }
                    }
                    r
                }
                Err(e) => {
                    let _ = tx.send(Err(("invalid_clash_addr", Some(e.to_string()))));
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    continue;
                }
            };

            match tokio_tungstenite::connect_async(req).await {
                Ok((mut ws_stream, _)) => {
                    while let Some(msg) = ws_stream.next().await {
                        match msg {
                            Ok(tokio_tungstenite::tungstenite::Message::Text(text)) => {
                                if let Some(sample) = parse_clash_traffic_frame(&text) {
                                    if tx.send(Ok(sample)).is_err() {
                                        return;
                                    }
                                }
                            }
                            Ok(tokio_tungstenite::tungstenite::Message::Close(_)) => break,
                            Err(_) => break,
                            _ => {}
                        }
                    }
                }
                Err(_) => {
                    if tx.send(Err(("waiting_singbox", Some(addr.clone())))).is_err() {
                        return;
                    }
                }
            }

            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    })
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    use std::fs;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use tempfile::tempdir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn create_mock_v2rayn_dir(index_id: &str, remarks: &str, core_config: &str) -> tempfile::TempDir {
        let dir = tempdir().unwrap();
        let gui_dir = dir.path().join("guiConfigs");
        let bin_dir = dir.path().join("binConfigs");
        fs::create_dir_all(&gui_dir).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();

        let gui_cfg = format!(
            r#"{{
                "IndexId": "{index_id}",
                "GuiItem": {{ "EnableStatistics": true, "DisplayRealTimeSpeed": true }},
                "TunModeItem": {{ "EnableTun": false }},
                "Inbound": [{{ "Protocol": "socks", "LocalPort": 10808 }}]
            }}"#
        );
        fs::write(gui_dir.join("guiNConfig.json"), gui_cfg).unwrap();
        fs::write(bin_dir.join("config.json"), core_config).unwrap();

        let today_ticks = today_dotnet_ticks();
        let sql = format!(
            "CREATE TABLE ProfileItem (IndexId TEXT PRIMARY KEY, ConfigType INTEGER, CoreType INTEGER, Remarks TEXT, Address TEXT, Port INTEGER);
             CREATE TABLE ServerStatItem (IndexId TEXT PRIMARY KEY, TotalUp INTEGER, TotalDown INTEGER, TodayUp INTEGER, TodayDown INTEGER, DateNow INTEGER);
             INSERT INTO ProfileItem VALUES ('{index_id}', 5, 2, '{remarks}', 'test.example.com', 443);
             INSERT INTO ServerStatItem VALUES ('{index_id}', 10, 20, 4, 8, {today_ticks});"
        );
        let db_path = gui_dir.join("guiNDB.db");
        let status = Command::new("python3")
            .args([
                "-c",
                "import sqlite3, sys; c=sqlite3.connect(sys.argv[1]); c.executescript(sys.argv[2]); c.commit(); c.close()",
                db_path.to_str().unwrap(),
                &sql,
            ])
            .status()
            .unwrap();
        assert!(status.success());

        dir
    }

    #[tokio::test]
    async fn end_to_end_xray_provider_tracks_proxy_direct_and_total_channels() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let call_count = Arc::new(AtomicU64::new(0));
        let counter_clone = call_count.clone();

        let server_task = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let n = counter_clone.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut buf = [0u8; 512];
                    let _ = sock.read(&mut buf).await;
                    let p_up = 100_000 + n * 4096;
                    let p_down = 500_000 + n * 20480;
                    let d_up = 10_000 + n * 1024;
                    let d_down = 20_000 + n * 8192;
                    let body = format!(
                        r#"{{"stats":{{"outbound":{{"proxy":{{"uplink":{p_up},"downlink":{p_down}}},"direct":{{"uplink":{d_up},"downlink":{d_down}}}}}}}}}"#
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let core_cfg = format!(r#"{{"metrics":{{"listen":"{addr}"}}}}"#);
        let dir = create_mock_v2rayn_dir("node-xray", "US-Xray-01", &core_cfg);

        let (tx, mut rx) = watch::channel(WidgetSnapshot::initial());
        let (_cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let worker = Box::new(V2rayNPassiveProvider::new_in_memory(Some(
            dir.path().to_path_buf(),
        )))
        .start(tx, cmd_rx);

        let mut observed = None;
        let deadline = tokio::time::sleep(Duration::from_secs(6));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => break,
                res = rx.changed() => {
                    if res.is_err() { break; }
                    let snap = rx.borrow().clone();
                    if snap.state == CollectorState::Connected && snap.speed.proxy_down_bps > 0 {
                        observed = Some(snap);
                        break;
                    }
                }
            }
        }

        worker.abort();
        server_task.abort();

        let snap = observed.expect("provider should emit connected dual-channel Xray snapshot");
        let node = snap.node.expect("node info populated from sqlite");
        assert_eq!(node.remarks, "US-Xray-01");
        assert_eq!(node.protocol, "VLESS");
        assert!(snap.direct_supported);

        // Both channels report active rates
        assert!(snap.speed.proxy_up_bps > 0);
        assert!(snap.speed.proxy_down_bps > 0);
        assert!(snap.speed.direct_up_bps > 0);
        assert!(snap.speed.direct_down_bps > 0);

        // Proxy today baseline = 8 KB (8192 B) + >= 20480 B; Direct today = >= 8192 B
        assert!(snap.traffic.today.proxy.down_bytes >= 8192 + 20480);
        assert!(snap.traffic.today.direct.down_bytes >= 8192);
        // Total must equal Proxy + Direct exactly
        assert_eq!(
            snap.traffic.today.total.down_bytes,
            snap.traffic.today.proxy.down_bytes + snap.traffic.today.direct.down_bytes
        );
        assert_eq!(
            snap.traffic.today.total.up_bytes,
            snap.traffic.today.proxy.up_bytes + snap.traffic.today.direct.up_bytes
        );
        assert_eq!(
            snap.traffic.session.total.down_bytes,
            snap.traffic.session.proxy.down_bytes + snap.traffic.session.direct.down_bytes
        );
    }

    #[tokio::test]
    async fn end_to_end_singbox_websocket_provider_streams_speed() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server_task = tokio::spawn(async move {
            use futures_util::SinkExt;
            use tokio_tungstenite::tungstenite::Message;
            if let Ok((stream, _)) = listener.accept().await {
                if let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await {
                    let _ = ws
                        .send(Message::Text(r#"{"up":2048,"down":65536}"#.into()))
                        .await;
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            }
        });

        let core_cfg = format!(
            r#"{{"experimental":{{"clash_api":{{"external_controller":"{addr}"}}}}}}"#
        );
        let dir = create_mock_v2rayn_dir("node-sb", "JP-SingBox", &core_cfg);

        let (tx, mut rx) = watch::channel(WidgetSnapshot::initial());
        let (_cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let worker = Box::new(V2rayNPassiveProvider::new_in_memory(Some(
            dir.path().to_path_buf(),
        )))
        .start(tx, cmd_rx);

        let mut observed = None;
        let deadline = tokio::time::sleep(Duration::from_secs(5));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => break,
                res = rx.changed() => {
                    if res.is_err() { break; }
                    let snap = rx.borrow().clone();
                    if snap.state == CollectorState::Connected && snap.speed.proxy_down_bps == 65536 {
                        observed = Some(snap);
                        break;
                    }
                }
            }
        }

        worker.abort();
        server_task.abort();

        let snap = observed.expect("provider should receive sing-box websocket traffic frame");
        assert_eq!(snap.node.as_ref().unwrap().remarks, "JP-SingBox");
        assert!(!snap.direct_supported);
        assert_eq!(snap.speed.proxy_up_bps, 2048);
        assert_eq!(snap.speed.proxy_down_bps, 65536);
        assert_eq!(snap.traffic.session.proxy.down_bytes, 65536);
        assert_eq!(snap.traffic.today.proxy.down_bytes, 8192 + 65536);
        assert_eq!(snap.traffic.today.total.down_bytes, 8192 + 65536);
    }
}
