use super::support::{IO_LIMIT, SECURED_OVERRIDES, config, text};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use bytes::Bytes;
use kxed::App;
use kxed::http::{MethodRoute, Router, StatusCode, get, post};
use kxed::plugins::security::SecurityPlugin;
use kxed_bench::http::{CAPACITY_REQUEST, KeepAlive};
use std::net::SocketAddr;
use std::sync::Arc;

/// S25 的请求体长度：常见 JSON 写接口的量级，跨过 1KiB 计量粒度，每个请求都要按 1KiB 单位在全局在途请求体预算上原子记入与归还。
const BODY_BYTES: usize = 4096;

/// kxed 模式经完整 HTTP pipeline 返回 2 字节；secured 模式另装 `SecurityPlugin`，axum 模式是同一 Router 的裸 `axum::serve`，差值是框架中间件与生命周期的开销。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let (addr, stop) = serve("S3", &mode, "/capacity", get(|| async { "ok" })).await?;
    Ok(fixed_request(addr, stop, Arc::from(CAPACITY_REQUEST)))
}

/// 与 S3 同一对照方式，请求换成带 4KiB JSON 请求体的 POST，差值含全局在途请求体预算的逐帧原子记入与归还。
pub(super) async fn setup_body(mode: String) -> Result<Target, String> {
    let (addr, stop) = serve("S25", &mode, "/ingest", post(ingest)).await?;
    Ok(fixed_request(addr, stop, Arc::from(body_request())))
}

async fn ingest(body: Bytes) -> Result<&'static str, StatusCode> {
    if body.len() == BODY_BYTES {
        Ok("ok")
    } else {
        Err(StatusCode::UNPROCESSABLE_ENTITY)
    }
}

fn body_request() -> Vec<u8> {
    let prefix = br#"{"payload":""#;
    let suffix = br#""}"#;
    let mut body = Vec::with_capacity(BODY_BYTES);
    body.extend_from_slice(prefix);
    body.resize(BODY_BYTES - suffix.len(), b'x');
    body.extend_from_slice(suffix);
    let mut request = format!("POST /ingest HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\nContent-Type: application/json\r\nContent-Length: {BODY_BYTES}\r\n\r\n").into_bytes();
    request.extend_from_slice(&body);
    request
}

async fn serve(
    surface: &str,
    mode: &str,
    path: &'static str,
    route: MethodRoute,
) -> Result<(SocketAddr, StopFuture), String> {
    match mode {
        "kxed" | "secured" => {
            let mut app = App::new();
            let overrides: &[(&str, &str)] = if mode == "secured" {
                app = app.plugin(SecurityPlugin::new());
                SECURED_OVERRIDES
            } else {
                &[]
            };
            let running = app
                .config(config(overrides)?)
                .routes(move |routes| {
                    routes.route(path, route);
                })
                .start()
                .await
                .map_err(text)?;
            let addr = running.http_addr();
            Ok((
                addr,
                Box::pin(async move { running.shutdown().await.map_err(text) }),
            ))
        }
        "axum" => {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .map_err(text)?;
            let addr = listener.local_addr().map_err(text)?;
            let mut router = Router::new();
            router.route(path, route);
            let router = router.into_http()?;
            let server = tokio::spawn(async move { kxed::http::serve(listener, router).await });
            Ok((
                addr,
                Box::pin(async move {
                    server.abort();
                    Ok(())
                }),
            ))
        }
        other => Err(format!("{surface} has no mode {other}")),
    }
}

fn fixed_request(addr: SocketAddr, stop: StopFuture, request: Arc<[u8]>) -> Target {
    Target::new(
        move || {
            let request = request.clone();
            Box::pin(async move {
                Ok(Box::new(Request {
                    connection: KeepAlive::connect(addr).await?,
                    request,
                }) as Box<dyn Client>)
            })
        },
        stop,
    )
}

struct Request {
    connection: KeepAlive,
    request: Arc<[u8]>,
}

impl Client for Request {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            tokio::time::timeout(IO_LIMIT, self.connection.round_trip(&self.request))
                .await
                .map_err(|_| "HTTP request timed out".to_string())??;
            Ok(Outcome::Accepted)
        })
    }
}
