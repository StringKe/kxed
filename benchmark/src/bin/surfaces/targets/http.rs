use super::support::{runtime_config, text, IO_LIMIT};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::axum::{routing::get, Router};
use kxed::App;
use kxed_bench::http::{KeepAlive, CAPACITY_REQUEST};
use std::net::SocketAddr;

/// kxed 模式经完整 HTTP pipeline 返回 2 字节；axum 模式是同一 Router 的裸 `axum::serve`，差值是框架中间件与生命周期的开销。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let (addr, stop): (SocketAddr, StopFuture) = match mode.as_str() {
        "kxed" => {
            let running = App::new()
                .runtime_config(runtime_config(&[])?)
                .routes(|routes| {
                    routes.route("/capacity", get(|| async { "ok" }));
                })
                .start()
                .await
                .map_err(text)?;
            let addr = running.http_addr();
            (
                addr,
                Box::pin(async move { running.shutdown().await.map_err(text) }),
            )
        }
        "axum" => {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .map_err(text)?;
            let addr = listener.local_addr().map_err(text)?;
            let router = Router::new().route("/capacity", get(|| async { "ok" }));
            let server = tokio::spawn(async move { kxed::axum::serve(listener, router).await });
            (
                addr,
                Box::pin(async move {
                    server.abort();
                    Ok(())
                }),
            )
        }
        other => return Err(format!("S3 has no mode {other}")),
    };
    Ok(Target::new(
        move || {
            Box::pin(async move {
                Ok(Box::new(Request {
                    connection: KeepAlive::connect(addr).await?,
                }) as Box<dyn Client>)
            })
        },
        stop,
    ))
}

struct Request {
    connection: KeepAlive,
}

impl Client for Request {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            tokio::time::timeout(IO_LIMIT, self.connection.round_trip(CAPACITY_REQUEST))
                .await
                .map_err(|_| "HTTP request timed out".to_string())??;
            Ok(Outcome::Accepted)
        })
    }
}
