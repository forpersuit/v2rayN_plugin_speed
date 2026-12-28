pub mod config;
pub mod core_client;
pub mod discovery;
pub mod sqlite;

use crate::model::{now_ms, CollectorState, NodeInfo, SpeedMetrics, TrafficStats, WidgetSnapshot};
use crate::provider::{DataProvider, ProviderCommand};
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
}

impl V2rayNPassiveProvider {
    pub fn new(configured_dir: Option<PathBuf>) -> Self {
        Self { configured_dir }
    }
}

struct RuntimeContext {
    data_dir: Option<PathBuf>,
    node: Option<NodeInfo>,
    active_index_id: Option<String>,
    endpoints: Vec<MonitorEndpoint>,
    active_endpoint: Option<MonitorEndpoint>,
    stats_disabled: bool,
    baseline: DbTrafficBaseline,
    /// Delta bytes accrued since the current node baseline was loaded.
    node_accrued_up: u64,
    node_accrued_down: u64,
    session_up: u64,
    session_down: u64,
    last_day_ticks: i64,
    last_speed: SpeedMetrics,
}

impl RuntimeContext {
    fn new() -> Self {
        Self {
            data_dir: None,
            node: None,
            active_index_id: None,
            endpoints: Vec::new(),
            active_endpoint: None,
            stats_disabled: false,
            baseline: DbTrafficBaseline::default(),
            node_accrued_up: 0,
            node_accrued_down: 0,
            session_up: 0,
            session_down: 0,
            last_day_ticks: today_dotnet_ticks(),
            last_speed: SpeedMetrics::default(),
        }
    }

    fn rollover_day_if_needed(&mut self) {
        let now_ticks = today_dotnet_ticks();
        if now_ticks != self.last_day_ticks {
            self.last_day_ticks = now_ticks;
            self.baseline.today_up_bytes = 0;
            self.baseline.today_down_bytes = 0;
            // Reset today's accrued offset while preserving lifetime total.
            self.baseline.total_up_bytes = self
                .baseline
                .total_up_bytes
                .saturating_add(self.node_accrued_up);
            self.baseline.total_down_bytes = self
                .baseline
                .total_down_bytes
                .saturating_add(self.node_accrued_down);
            self.node_accrued_up = 0;
            self.node_accrued_down = 0;
        }
    }

    fn apply_sample(&mut self, sample: SpeedSample) {
        self.rollover_day_if_needed();
        self.last_speed = sample.speed;
        self.node_accrued_up = self
            .node_accrued_up
            .saturating_add(sample.delta_proxy_up_bytes);
        self.node_accrued_down = self
            .node_accrued_down
            .saturating_add(sample.delta_proxy_down_bytes);
        self.session_up = self.session_up.saturating_add(sample.delta_proxy_up_bytes);
        self.session_down = self
            .session_down
            .saturating_add(sample.delta_proxy_down_bytes);
    }

    fn build_snapshot(&self, state: CollectorState, message: String) -> WidgetSnapshot {
        let mut node = self.node.clone();
        if let (Some(n), Some(ep)) = (&mut node, &self.active_endpoint) {
            if n.core_type.is_empty() {
                n.core_type = ep.core_label().to_string();
            }
        }
        WidgetSnapshot {
            state,
            message,
            data_dir: self
                .data_dir
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            monitor_endpoint: self.active_endpoint.as_ref().map(|e| e.display_label()),
            node,
            speed: if state == CollectorState::Connected {
                self.last_speed
            } else {
                SpeedMetrics::default()
            },
            traffic: TrafficStats {
                today_up_bytes: self
                    .baseline
                    .today_up_bytes
                    .saturating_add(self.node_accrued_up),
                today_down_bytes: self
                    .baseline
                    .today_down_bytes
                    .saturating_add(self.node_accrued_down),
                total_up_bytes: self
                    .baseline
                    .total_up_bytes
                    .saturating_add(self.node_accrued_up),
                total_down_bytes: self
                    .baseline
                    .total_down_bytes
                    .saturating_add(self.node_accrued_down),
                session_up_bytes: self.session_up,
                session_down_bytes: self.session_down,
            },
            updated_at_ms: now_ms(),
        }
    }

    fn reload_metadata(&mut self, configured_dir: Option<&Path>) -> (CollectorState, String) {
        self.rollover_day_if_needed();
        let Some(dir) = discover_v2rayn_dir(configured_dir) else {
            self.data_dir = None;
            self.node = None;
            self.endpoints.clear();
            self.active_endpoint = None;
            return (
                CollectorState::DataDirNotFound,
                "未找到 v2rayN 数据目录，请在设置中指定".to_string(),
            );
        };

        let dir_changed = self.data_dir.as_deref() != Some(dir.as_path());
        self.data_dir = Some(dir.clone());

        let gui_cfg = match read_gui_config(&dir) {
            Ok(cfg) => cfg,
            Err(err) => {
                self.endpoints.clear();
                self.active_endpoint = None;
                return (CollectorState::Error, err);
            }
        };

        self.endpoints = resolve_monitor_endpoints(&dir, gui_cfg.enable_tun);
        self.stats_disabled = !gui_cfg.enable_statistics && !gui_cfg.display_real_time_speed;

        if let Some(index_id) = gui_cfg.index_id {
            let switched = self.active_index_id.as_deref() != Some(index_id.as_str()) || dir_changed;
            if switched {
                self.active_index_id = Some(index_id.clone());
                self.node_accrued_up = 0;
                self.node_accrued_down = 0;
                match query_node_and_baseline(&dir, &index_id, self.last_day_ticks) {
                    Ok(db_snap) => {
                        self.node = db_snap.node;
                        self.baseline = db_snap.baseline;
                    }
                    Err(_) => {
                        self.node = Some(NodeInfo {
                            index_id,
                            remarks: "当前节点".to_string(),
                            protocol: "Proxy".to_string(),
                            address: String::new(),
                            port: 0,
                            core_type: String::new(),
                        });
                        self.baseline = DbTrafficBaseline::default();
                    }
                }
            } else if let Ok(db_snap) = query_node_and_baseline(&dir, &index_id, self.last_day_ticks) {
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
                return (
                    CollectorState::StatsDisabled,
                    "请在 v2rayN 设置中开启「显示实时网速」或「启用流量统计」".to_string(),
                );
            }
            return (
                CollectorState::WaitingForCore,
                "等待 v2rayN 生成内核配置并启动代理…".to_string(),
            );
        }

        (CollectorState::WaitingForCore, "正在连接代理内核监控口…".to_string())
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
            let mut ctx = RuntimeContext::new();
            let http_client = reqwest::Client::builder()
                .timeout(Duration::from_millis(1200))
                .no_proxy()
                .build()
                .expect("build loopback http client");

            let (fs_tx, mut fs_rx) = mpsc::unbounded_channel::<()>();
            let mut _watcher: Option<RecommendedWatcher> = None;
            let mut watched_dir: Option<PathBuf> = None;

            let (ws_tx, mut ws_rx) = mpsc::unbounded_channel::<Result<SpeedSample, String>>();
            let mut ws_task: Option<tokio::task::JoinHandle<()>> = None;
            let mut ws_endpoint: Option<MonitorEndpoint> = None;

            let mut xray_tracker = XrayCounterTracker::default();
            let mut last_xray_tick = Instant::now();
            let mut last_meta_refresh = Instant::now() - Duration::from_secs(10);

            let mut tick = tokio::time::interval(Duration::from_secs(1));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            let refresh_metadata = |ctx: &mut RuntimeContext,
                                    configured_dir: &Option<PathBuf>,
                                    watched_dir: &mut Option<PathBuf>,
                                    watcher: &mut Option<RecommendedWatcher>,
                                    fs_tx: &mpsc::UnboundedSender<()>|
             -> (CollectorState, String) {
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

            let (init_state, init_msg) = refresh_metadata(
                &mut ctx,
                &configured_dir,
                &mut watched_dir,
                &mut _watcher,
                &fs_tx,
            );
            let _ = snapshot_tx.send(ctx.build_snapshot(init_state, init_msg));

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
                                let (st, msg) = refresh_metadata(&mut ctx, &configured_dir, &mut watched_dir, &mut _watcher, &fs_tx);
                                let _ = snapshot_tx.send(ctx.build_snapshot(st, msg));
                            }
                            ProviderCommand::ResetSessionTraffic => {
                                ctx.session_up = 0;
                                ctx.session_down = 0;
                                let cur = snapshot_tx.borrow().clone();
                                let _ = snapshot_tx.send(ctx.build_snapshot(cur.state, cur.message));
                            }
                            ProviderCommand::RefreshNow => {
                                let (st, msg) = refresh_metadata(&mut ctx, &configured_dir, &mut watched_dir, &mut _watcher, &fs_tx);
                                let _ = snapshot_tx.send(ctx.build_snapshot(st, msg));
                            }
                        }
                    }

                    Some(_) = fs_rx.recv() => {
                        // Drain burst filesystem events before reloading.
                        while fs_rx.try_recv().is_ok() {}
                        let (st, msg) = refresh_metadata(&mut ctx, &configured_dir, &mut watched_dir, &mut _watcher, &fs_tx);
                        last_meta_refresh = Instant::now();
                        if ctx.endpoints.is_empty() {
                            if let Some(handle) = ws_task.take() {
                                handle.abort();
                            }
                            ws_endpoint = None;
                            let _ = snapshot_tx.send(ctx.build_snapshot(st, msg));
                        }
                    }

                    Some(ws_res) = ws_rx.recv() => {
                        match ws_res {
                            Ok(sample) => {
                                ctx.apply_sample(sample);
                                let _ = snapshot_tx.send(ctx.build_snapshot(CollectorState::Connected, String::new()));
                            }
                            Err(err) => {
                                let _ = snapshot_tx.send(ctx.build_snapshot(CollectorState::WaitingForCore, err));
                            }
                        }
                    }

                    _ = tick.tick() => {
                        // Periodic metadata reconciliation (handles delayed writes or missed FS events).
                        if last_meta_refresh.elapsed() >= Duration::from_secs(5) || ctx.data_dir.is_none() {
                            let (st, msg) = refresh_metadata(&mut ctx, &configured_dir, &mut watched_dir, &mut _watcher, &fs_tx);
                            last_meta_refresh = Instant::now();
                            if ctx.data_dir.is_none() || ctx.endpoints.is_empty() {
                                if let Some(handle) = ws_task.take() {
                                    handle.abort();
                                }
                                ws_endpoint = None;
                                let _ = snapshot_tx.send(ctx.build_snapshot(st, msg));
                                continue;
                            }
                        }

                        // Select primary endpoint from discovered binConfigs.
                        let desired = ctx.endpoints.first().cloned();
                        match desired {
                            Some(MonitorEndpoint::ClashApi { addr, secret }) => {
                                let target = MonitorEndpoint::ClashApi { addr: addr.clone(), secret: secret.clone() };
                                ctx.active_endpoint = Some(target.clone());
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

                                match fetch_xray_counters(&http_client, &addr).await {
                                    Ok(counters) => {
                                        let dt = last_xray_tick.elapsed().as_secs_f64();
                                        last_xray_tick = Instant::now();
                                        let sample = xray_tracker.update(counters, dt);
                                        ctx.apply_sample(sample);
                                        let _ = snapshot_tx.send(ctx.build_snapshot(CollectorState::Connected, String::new()));
                                    }
                                    Err(_) => {
                                        // Fallback: try secondary endpoint if present (e.g. TUN switched).
                                        let mut connected_fallback = false;
                                        for ep in ctx.endpoints.iter().skip(1) {
                                            if let MonitorEndpoint::XrayMetrics { addr: fb_addr } = ep {
                                                if let Ok(counters) = fetch_xray_counters(&http_client, fb_addr).await {
                                                    let dt = last_xray_tick.elapsed().as_secs_f64();
                                                    last_xray_tick = Instant::now();
                                                    let sample = xray_tracker.update(counters, dt);
                                                    ctx.active_endpoint = Some(ep.clone());
                                                    ctx.apply_sample(sample);
                                                    let _ = snapshot_tx.send(ctx.build_snapshot(CollectorState::Connected, String::new()));
                                                    connected_fallback = true;
                                                    break;
                                                }
                                            }
                                        }
                                        if !connected_fallback {
                                            let msg = if ctx.stats_disabled {
                                                "请在 v2rayN 设置中开启「显示实时网速」".to_string()
                                            } else {
                                                format!("等待 Xray 代理运行 ({addr})…")
                                            };
                                            let st = if ctx.stats_disabled {
                                                CollectorState::StatsDisabled
                                            } else {
                                                CollectorState::WaitingForCore
                                            };
                                            let _ = snapshot_tx.send(ctx.build_snapshot(st, msg));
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
    tx: mpsc::UnboundedSender<Result<SpeedSample, String>>,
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
                    let _ = tx.send(Err(format!("无效的 Clash API 地址: {e}")));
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
                    if tx
                        .send(Err(format!("等待 sing-box / mihomo 运行 ({addr})…")))
                        .is_err()
                    {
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
    async fn end_to_end_xray_provider_reads_node_speed_and_accrues_traffic() {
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
                    let up = 100_000 + n * 4096;
                    let down = 500_000 + n * 20480;
                    let body = format!(
                        r#"{{"stats":{{"outbound":{{"proxy":{{"uplink":{up},"downlink":{down}}},"direct":{{"uplink":0,"downlink":0}}}}}}}}"#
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
        let worker = Box::new(V2rayNPassiveProvider::new(Some(dir.path().to_path_buf())))
            .start(tx, cmd_rx);

        // Wait until we observe a non-zero speed sample (requires >= 2 ticks).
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

        let snap = observed.expect("provider should emit connected Xray speed snapshot");
        let node = snap.node.expect("node info populated from sqlite");
        assert_eq!(node.remarks, "US-Xray-01");
        assert_eq!(node.protocol, "VLESS");
        assert!(snap.speed.proxy_up_bps > 0);
        assert!(snap.speed.proxy_down_bps > 0);
        // Baseline was TodayDown=8 KB (8192 B), plus >= 20480 B delta
        assert!(snap.traffic.today_down_bytes >= 8192 + 20480);
        assert!(snap.traffic.total_down_bytes >= 20 * 1024 + 20480);
        assert!(snap.traffic.session_down_bytes >= 20480);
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
        let worker = Box::new(V2rayNPassiveProvider::new(Some(dir.path().to_path_buf())))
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
        assert_eq!(snap.speed.proxy_up_bps, 2048);
        assert_eq!(snap.speed.proxy_down_bps, 65536);
        assert_eq!(snap.traffic.session_down_bytes, 65536);
        assert_eq!(snap.traffic.today_down_bytes, 8192 + 65536);
    }
}
