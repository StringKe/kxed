pub(super) mod event;
pub(super) mod presence;
pub(super) mod resident;

use crate::run::{Outcome, Report};
use kxed::{App, ConfigLoader, Running, RuntimeConfig};

const EPHEMERAL: &str = "127.0.0.1:0";

/// 单进程 App：没有 seeds 就不入集群，Event 与 Resident 走生产装配而不是 crate 内部构造。
async fn start_app(overrides: &[(&str, kxed::serde_json::Value)]) -> Result<Running, String> {
    let mut loader = ConfigLoader::testing();
    for key in [
        "fabric.cluster.bind",
        "fabric.gossip.bind",
        "server.http.bind",
        "server.tcp.bind",
        "server.udp.bind",
    ] {
        loader = loader
            .with_override(key, EPHEMERAL)
            .map_err(|error| error.to_string())?;
    }
    loader = loader
        .with_override("server.public.enabled", false)
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .map_err(|error| error.to_string())?;
    for (key, value) in overrides {
        loader = loader
            .with_override(key, value)
            .map_err(|error| error.to_string())?;
    }
    let repository = loader.load().map_err(|error| error.to_string())?;
    let runtime = RuntimeConfig::from_repository(repository).map_err(|error| error.to_string())?;
    App::new()
        .runtime_config(runtime)
        .start()
        .await
        .map_err(|error| error.to_string())
}

async fn finish(running: Running, report: Result<Report, String>) -> Result<Report, String> {
    let shutdown = running
        .shutdown()
        .await
        .map_err(|error| format!("app shutdown: {error}"));
    match (report, shutdown) {
        (Ok(report), Ok(())) => Ok(report),
        (Err(report), Err(shutdown)) => Err(format!("{report}; {shutdown}")),
        (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
    }
}

/// 拒绝路径是同步返回的，不让出执行权会在 Busy 上自旋，消费者得不到时间片。
async fn yielded(outcome: Result<Outcome, String>) -> Result<Outcome, String> {
    if matches!(outcome, Ok(Outcome::Rejected)) {
        tokio::task::yield_now().await;
    }
    outcome
}
