//! 进程里每个正在记录的 `InspectPlugin` 都收到每条请求，别的用例的请求会落进本用例的缓冲：开启记录的用例逐个运行。

use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_plugins::inspect::{InspectPlugin, InspectedRequests};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, MutexGuard};
use tracing::subscriber::DefaultGuard;
use tracing_subscriber::layer::SubscriberExt as _;

static RECORDING: Mutex<()> = Mutex::const_new(());

/// 启动开启记录的 `InspectPlugin` 的用例先拿到它。
pub(crate) async fn serial() -> MutexGuard<'static, ()> {
    RECORDING.lock().await
}

pub(crate) struct Recording {
    pub(crate) running: RunningPluginHarness,
    pub(crate) requests: Arc<InspectedRequests>,
    _subscriber: DefaultGuard,
    _serial: MutexGuard<'static, ()>,
}

impl Recording {
    /// 用例读完记录后显式停机，harness 不在析构里替用例收尾。
    pub(crate) async fn finish(mut self) {
        self.running.shutdown().await.unwrap();
    }
}

/// 当前线程装上只有请求记录层的 subscriber，再启动一个开启记录、保留 `max_entries` 条的 `InspectPlugin`。
pub(crate) async fn recording(max_entries: usize) -> Recording {
    let serial = serial().await;
    let subscriber = tracing::subscriber::set_default(
        tracing_subscriber::registry().with(kxed_plugins::inspect::layer()),
    );
    kxed_core::testing::pin_callsite_interest();
    let running = PluginHarness::new()
        .config_override("inspect.enabled", true)
        .config_override("inspect.max_entries", max_entries)
        .plugin(InspectPlugin::new())
        .boot()
        .await
        .unwrap();
    let requests = running.state::<InspectedRequests>().expect("recording");
    Recording {
        running,
        requests,
        _subscriber: subscriber,
        _serial: serial,
    }
}

/// 照 kxed facade 的写法建一个 `http.request` span，在里面执行 `work`；`status` 为 `Some` 时像业务请求一样写响应事件。
pub(crate) fn request(route: &str, status: Option<u16>, work: impl FnOnce()) {
    let span = tracing::info_span!("http.request", request_id = "req", method = "GET", route);
    let _entered = span.enter();
    work();
    if let Some(status) = status {
        tracing::trace!(
            target: "kxed::protocol::http::trace",
            status,
            elapsed_ms = 1.5,
            "HTTP response produced"
        );
    }
}

/// 照 `kxed-plugins::seaorm` 的写法记一条 PostgreSQL 语句。
pub(crate) fn statement(sql: &str, elapsed: Duration, failed: bool) {
    tracing::trace!(
        target: "kxed_plugins::seaorm::query_metrics",
        sql,
        backend = "postgres",
        elapsed_ms = elapsed.as_secs_f64() * 1000.0,
        failed,
        "SQL statement executed"
    );
}
