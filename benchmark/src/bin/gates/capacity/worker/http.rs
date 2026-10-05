use kxed::axum::routing::get;
use kxed::{App, Running, RuntimeConfig};
use std::net::SocketAddr;

pub(super) use kxed_bench::http::run;

pub(super) async fn start() -> Result<Running, String> {
    let bind = SocketAddr::new(kxed_bench::launch::bind_host()?, 0);
    let repository = kxed_bench::launch::bare_kxed_loader()?
        .load()
        .map_err(|error| error.to_string())?;
    let config = RuntimeConfig::from_repository(repository).map_err(|error| error.to_string())?;
    App::new()
        .runtime_config(config)
        .http_bind(bind)
        .tcp_bind(bind)
        .udp_bind(bind)
        .routes(|router| {
            router.route("/capacity", get(|| async { "ok" }));
        })
        .start()
        .await
        .map_err(|error| error.to_string())
}
