use kxed::app::Running;
use kxed::axum::routing::get;
use kxed::App;
use std::net::SocketAddr;

pub(super) use kxed_bench::http::run;

pub(super) async fn start() -> Result<Running, String> {
    let bind = SocketAddr::new(kxed_bench::launch::bind_host()?, 0);
    App::new()
        .config(kxed_bench::launch::bare_kxed_loader()?)
        .http_bind(bind)
        .routes(|router| {
            router.route("/capacity", get(|| async { "ok" }));
        })
        .start()
        .await
        .map_err(|error| error.to_string())
}
