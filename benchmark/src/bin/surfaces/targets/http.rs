use super::support::{IO_LIMIT, SECURED_OVERRIDES, config, text};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use bytes::Bytes;
use kxed::App;
use kxed::http::{MethodRoute, StatusCode, get, post};
use kxed::plugins::security::SecurityPlugin;
use kxed_bench::http::{CAPACITY_REQUEST, KeepAlive};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

/// S25 的请求体长度：常见 JSON 写接口的量级，跨过 1KiB 计量粒度，每个请求都要按 1KiB 单位在全局在途请求体预算上原子记入与归还。
const BODY_BYTES: usize = 4096;

/// kxed 模式经完整 HTTP pipeline 返回 2 字节；secured 模式另装 `SecurityPlugin`，raw 模式是固定裸 Tokio HTTP/1.1 keep-alive 对照（不经过 `kxed::http` 层），避免新层回退时两边抵消。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let (addr, stop) = serve("S3", &mode, "/capacity", get(|| async { "ok" }), None).await?;
    Ok(fixed_request(addr, stop, Arc::from(CAPACITY_REQUEST)))
}

/// 与 S3 同一对照方式，请求换成带 4KiB JSON 请求体的 POST，差值含全局在途请求体预算的逐帧原子记入与归还。
pub(super) async fn setup_body(mode: String) -> Result<Target, String> {
    let (addr, stop) = serve("S25", &mode, "/ingest", post(ingest), Some(BODY_BYTES)).await?;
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
    expected_body: Option<usize>,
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
        "raw" => {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .map_err(text)?;
            let addr = listener.local_addr().map_err(text)?;
            let server = tokio::spawn(serve_raw(listener, expected_body));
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

/// 固定裸 Tokio HTTP/1.1 keep-alive 对照：不走 `kxed::http` 路由与驱动层，确保新层任何回退都能在比值与 `--icount` 中暴露。
async fn serve_raw(listener: tokio::net::TcpListener, expected_body: Option<usize>) {
    const OK_REPLY: &[u8] =
        b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: keep-alive\r\n\r\nok";
    const BAD_REPLY: &[u8] =
        b"HTTP/1.1 422 Unprocessable Entity\r\ncontent-length: 0\r\nconnection: keep-alive\r\n\r\n";
    while let Ok((stream, _)) = listener.accept().await {
        let _ = stream.set_nodelay(true);
        tokio::spawn(async move {
            let mut reader = BufReader::new(stream);
            let mut line = String::with_capacity(256);
            let mut body = vec![0u8; expected_body.unwrap_or(0)];
            loop {
                line.clear();
                if matches!(reader.read_line(&mut line).await, Ok(0) | Err(_)) {
                    return;
                }
                let mut content_length = 0usize;
                loop {
                    line.clear();
                    if matches!(reader.read_line(&mut line).await, Ok(0) | Err(_)) {
                        return;
                    }
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                        && let Ok(len) = v.trim().parse::<usize>()
                    {
                        content_length = len;
                    }
                }
                let reply = if let Some(expected) = expected_body {
                    if content_length > body.len() {
                        body.resize(content_length, 0);
                    }
                    if content_length > 0
                        && reader
                            .read_exact(&mut body[..content_length])
                            .await
                            .is_err()
                    {
                        return;
                    }
                    if content_length == expected {
                        OK_REPLY
                    } else {
                        BAD_REPLY
                    }
                } else {
                    OK_REPLY
                };
                if reader.get_mut().write_all(reply).await.is_err() {
                    return;
                }
            }
        });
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
