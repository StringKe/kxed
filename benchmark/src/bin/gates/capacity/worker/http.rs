use kxed::axum::routing::get;
use kxed::{App, Running, RuntimeConfig};
use std::net::SocketAddr;

pub(super) use kxed_bench::http::run;

pub(super) async fn start() -> Result<Running, String> {
    let loopback = SocketAddr::from(([127, 0, 0, 1], 0));
    let config = RuntimeConfig::ephemeral().map_err(|error| error.to_string())?;
    App::new()
        .runtime_config(config)
        .http_bind(loopback)
        .tcp_bind(loopback)
        .udp_bind(loopback)
        .routes(|router| {
            router.route("/capacity", get(|| async { "ok" }));
        })
        .start()
        .await
        .map_err(|error| error.to_string())
}
