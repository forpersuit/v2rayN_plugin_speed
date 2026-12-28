use crate::model::WidgetSnapshot;
use std::path::PathBuf;
use tokio::sync::watch;

/// Controls sent from UI/tray commands to the active data provider.
#[derive(Debug, Clone)]
pub enum ProviderCommand {
    SetDataDir(Option<PathBuf>),
    ResetSessionTraffic,
    RefreshNow,
}

/// Extensible abstraction for v2rayN telemetry providers.
/// Current implementation: passive zero-modification observer (`V2rayNPassiveProvider`).
/// Future implementations can plug in a local IPC/HTTP bridge if v2rayN adds one.
pub trait DataProvider: Send + Sync {
    fn start(
        self: Box<Self>,
        snapshot_tx: watch::Sender<WidgetSnapshot>,
        cmd_rx: tokio::sync::mpsc::UnboundedReceiver<ProviderCommand>,
    ) -> tokio::task::JoinHandle<()>;
}
