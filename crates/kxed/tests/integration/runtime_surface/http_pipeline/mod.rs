mod tests;

use super::*;
use kxed::http::Request;
use kxed::http::Response;
use kxed::http::middleware::Next;
use kxed::http::response::IntoResponse;
use kxed::http::router::get;
use kxed::identity::{GuardName, Identity};
use kxed::plugin::{HttpStage, Plugin, PluginHealth, PluginResult, PluginRun, PublicHttpGraphs};
use std::sync::{Arc, Mutex};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

type PipelineLog = Arc<Mutex<Vec<&'static str>>>;

struct AuthPipeline(PipelineLog);

fn recorded_layer(
    graphs: PublicHttpGraphs,
    incoming: &'static str,
    outgoing: &'static str,
    log: PipelineLog,
    authenticate: bool,
) -> PublicHttpGraphs {
    graphs.layer_all(kxed::http::middleware::from_fn(
        move |request: Request, next: Next| {
            let log = log.clone();
            async move {
                log.lock().unwrap().push(incoming);
                let context = request
                    .extensions()
                    .get::<RequestContext>()
                    .cloned()
                    .expect("framework request context");
                if authenticate {
                    context
                        .set_identity(Arc::new(
                            Identity::new(GuardName::new("user").unwrap(), "user-7", "test")
                                .unwrap(),
                        ))
                        .expect("identity is unset");
                }
                let response: Response = next.run(request).await;
                log.lock().unwrap().push(outgoing);
                response
            }
        },
    ))
}

impl Plugin for AuthPipeline {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let log = self.0.clone();
        ctx.http_transform(HttpStage::Security, move |graphs| {
            graphs.layer_all(kxed::http::middleware::from_fn(
                move |request: Request, next: Next| {
                    let log = log.clone();
                    async move {
                        log.lock().unwrap().push("security.in");
                        let response = if request.headers().get("x-allow").is_some() {
                            next.run(request).await
                        } else {
                            (kxed::http::StatusCode::UNAUTHORIZED, "blocked").into_response()
                        };
                        log.lock().unwrap().push("security.out");
                        response
                    }
                },
            ))
        })?;
        let log = self.0.clone();
        ctx.http_transform(HttpStage::Authentication, move |graphs| {
            recorded_layer(graphs, "auth.in", "auth.out", log, true)
        })?;
        let log = self.0.clone();
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            recorded_layer(graphs, "hook.in", "hook.out", log, false)
        })
    }
}

struct MainRoutePlugin;

impl Plugin for MainRoutePlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
            graphs.merge_main(
                kxed::http::CoreRouter::new()
                    .route("/plugin-only", get(|| async { "plugin-main" })),
            )
        })
    }
}

struct HealthControl(Arc<Mutex<Option<PluginHealth>>>);

impl Plugin for HealthControl {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        *self.0.lock().unwrap() = Some(ctx.health());
        Ok(())
    }
}

struct RawHttp {
    status: u16,
    headers: String,
    body: String,
}

impl RawHttp {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.lines().find_map(|line| {
            let (current, value) = line.split_once(':')?;
            current.eq_ignore_ascii_case(name).then_some(value.trim())
        })
    }
}

async fn http_with_allow(addr: std::net::SocketAddr, path: &str, allow: bool) -> RawHttp {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let allow = if allow { "X-Allow: yes\r\n" } else { "" };
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n{allow}Connection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let response = String::from_utf8(response).unwrap();
    let (headers, body) = response.split_once("\r\n\r\n").unwrap();
    let status = headers
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    RawHttp {
        status,
        headers: headers.to_owned(),
        body: body.to_owned(),
    }
}
