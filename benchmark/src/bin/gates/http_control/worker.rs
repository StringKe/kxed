use super::Sample;
use futures_util::future::try_join_all;
use kxed::axum::{routing::get, Router};
use kxed::{App, ConfigLoader, RuntimeConfig};
use kxed_bench::{authz, http, resources};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

pub(super) async fn run(mode: &str) -> Result<Sample, String> {
    let connections: usize = std::env::var("KXED_HTTP_CONTROL_CONNECTIONS")
        .map_err(|error| error.to_string())?
        .parse()
        .map_err(|_| "invalid HTTP connection count")?;
    let start: u64 = std::env::var("KXED_HTTP_CONTROL_START")
        .map_err(|error| error.to_string())?
        .parse()
        .map_err(|_| "invalid HTTP barrier")?;
    if ![1, 16].contains(&connections) {
        return Err("unsupported HTTP connection count".into());
    }
    let bind = SocketAddr::new(kxed_bench::launch::bind_host()?, 0);
    match mode {
        "kxed" => {
            let running = App::new()
                .runtime_config(RuntimeConfig::ephemeral().map_err(|error| error.to_string())?)
                .http_bind(bind)
                .tcp_bind(bind)
                .udp_bind(bind)
                .routes(|routes| {
                    routes.route("/capacity", get(|| async { "ok" }));
                })
                .start()
                .await
                .map_err(|error| error.to_string())?;
            let result = measure(
                running.http_addr(),
                connections,
                start,
                http::CAPACITY_REQUEST,
            )
            .await;
            running
                .shutdown()
                .await
                .map_err(|error| error.to_string())?;
            result
        }
        "axum" => {
            let listener = tokio::net::TcpListener::bind(bind)
                .await
                .map_err(|error| error.to_string())?;
            let addr = listener.local_addr().map_err(|error| error.to_string())?;
            let (stop, stopped) = tokio::sync::oneshot::channel();
            let router = Router::new().route("/capacity", get(|| async { "ok" }));
            let server = tokio::spawn(async move {
                kxed::axum::serve(listener, router)
                    .with_graceful_shutdown(async {
                        let _ = stopped.await;
                    })
                    .await
            });
            let result = measure(addr, connections, start, http::CAPACITY_REQUEST).await;
            let _ = stop.send(());
            server
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string())?;
            result
        }
        "kxed-authz" => {
            let running = App::new()
                .runtime_config(authz_runtime_config().map_err(|error| error.to_string())?)
                .http_bind(bind)
                .tcp_bind(bind)
                .udp_bind(bind)
                .routes(|routes| {
                    routes.route("/capacity", get(|| async { "ok" }));
                })
                .plugin(kxed::plugins::auth::AuthPlugin::new())
                .plugin(kxed::plugins::authz::AuthorizationPlugin::new())
                .start()
                .await
                .map_err(|error| error.to_string())?;
            let request = authz::bearer_capacity_request()?;
            let result = measure(running.http_addr(), connections, start, &request).await;
            running
                .shutdown()
                .await
                .map_err(|error| error.to_string())?;
            result
        }
        _ => Err("unsupported HTTP server".into()),
    }
}

/// 与 `kxed` 模式共用基础配置与路由，只多出认证、授权中间件和 Authorization 请求头，同轮两者之差即鉴权开销。
fn authz_runtime_config() -> Result<RuntimeConfig, String> {
    let mut loader = ConfigLoader::testing();
    for key in [
        "fabric.cluster.bind",
        "fabric.gossip.bind",
        "server.http.bind",
        "server.tcp.bind",
        "server.udp.bind",
    ] {
        loader = loader
            .with_override(key, "127.0.0.1:0")
            .map_err(|error| error.to_string())?;
    }
    loader = loader
        .with_override("tasks.storage.url", "sqlite::memory:")
        .map_err(|error| error.to_string())?;
    for (key, value) in authz::overrides(true) {
        loader = loader
            .with_override(key, value)
            .map_err(|error| error.to_string())?;
    }
    let repository = loader.load().map_err(|error| error.to_string())?;
    RuntimeConfig::from_repository(repository).map_err(|error| error.to_string())
}

async fn measure(
    addr: SocketAddr,
    connections: usize,
    start: u64,
    request: &[u8],
) -> Result<Sample, String> {
    http::run_request(addr, Duration::from_millis(100), request).await?;
    if kxed_bench::epoch_ms() >= start {
        return Err("HTTP worker missed its start barrier".into());
    }
    kxed_bench::wait_until_epoch(start).await;
    let before = resources::capture()?;
    let started = Instant::now();
    let results = try_join_all(
        (0..connections).map(|_| http::run_request(addr, Duration::from_secs(1), request)),
    )
    .await?;
    let elapsed_seconds = started.elapsed().as_secs_f64();
    let after = resources::capture()?;
    Ok(Sample {
        pid: after.pid,
        requests: results.into_iter().sum(),
        elapsed_seconds,
        cpu_seconds: (after.cpu_micros - before.cpu_micros) as f64 / 1_000_000.0,
        peak_rss_bytes: after.peak_rss_bytes,
    })
}
