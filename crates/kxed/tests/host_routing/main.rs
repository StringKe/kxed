//! `Router::host` 与 `Router::host_from_config` 的端到端 HTTP/1.1 与 HTTP/2 集成测试。

mod config_and_security;

use kxed::config::ConfigLoader;
use kxed::http::BodyLimit;
use kxed::http::Bytes;
use kxed::http::HeaderValue;
use kxed::http::Request;
use kxed::http::Response;
use kxed::http::middleware::{Next, from_fn};
use kxed::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use kxed::prelude::*;
use kxed::serde_json::{Value, json};
use kxed_core::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(crate) fn test_config(overrides: &[(&str, Value)]) -> ConfigLoader {
    let mut loader = ConfigLoader::testing();
    let base = [
        ("fabric.cluster.bind", json!("127.0.0.1:0")),
        ("fabric.gossip.bind", json!("127.0.0.1:0")),
        ("server.http.bind", json!("127.0.0.1:0")),
        ("tasks.storage.url", json!("sqlite::memory:")),
    ];
    for (key, value) in base.iter().chain(overrides) {
        loader = loader.with_override(key, value).expect("override");
    }
    loader
}

pub(crate) async fn raw_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    hosts: &[&str],
    body: &str,
) -> (u16, String, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let mut request = format!("{method} {path} HTTP/1.1\r\n");
    for host in hosts {
        request.push_str(&format!("Host: {host}\r\n"));
    }
    if !body.is_empty() {
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    request.push_str("Connection: close\r\n\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut bytes = Vec::new();
    let _ = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut bytes)).await;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (head, payload) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("invalid HTTP response: {text:?}"));
    (status, head.to_ascii_lowercase(), payload.to_owned())
}

/// 模拟 Fly / Procedure 等在 `HttpStage::ApplicationHooks` 挂载到默认路由树的插件路由。
struct AdminSurfacePlugin;

impl Plugin for AdminSurfacePlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
            graphs.merge_main(kxed::http::CoreRouter::new().route(
                "/admin/panel",
                kxed::http::router::get(|| async { "plugin-admin" }),
            ))
        })
    }
}

async fn stamp_metrics_scope(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert("x-scope", HeaderValue::from_static("metrics"));
    response
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_routes_isolate_static_configured_and_plugin_routes_end_to_end() {
    let config = test_config(&[
        ("routing.ingest_host", json!("INGEST.EXAMPLE.COM")),
        ("routing.disabled_host", json!("")),
    ]);
    let running = App::new()
        .config(config)
        .plugin(AdminSurfacePlugin)
        .routes(|router| {
            router
                .get("/health", || async { "default" })
                .post("/echo", |body: Bytes| async move { body.len().to_string() })
                .get("/link", |ctx: AppCtx| async move {
                    ctx.route_url("ingest.sa", &[])
                })
                .host("metrics.example.com", |metrics| {
                    metrics
                        .layer(from_fn(stamp_metrics_scope))
                        .get("/health", || async { "metrics" });
                })
                .host("::1", |v6| {
                    v6.get("/v6", || async { "ipv6-ok" });
                })
                .host_from_config("routing.ingest_host", |ingest| {
                    ingest
                        .route("/sa", post(|| async { "ingest-ok" }).name("ingest.sa"))
                        .get("/health", || async { "ingest" })
                        .group("", |limited| {
                            limited
                                .layer(from_fn(|mut req: Request, next: Next| async move {
                                    req.extensions_mut().insert(BodyLimit(16));
                                    next.run(req).await
                                }))
                                .post("/echo", |body: Bytes| async move { body.len().to_string() });
                        });
                })
                .host_from_config("routing.disabled_host", |disabled| {
                    disabled.get("/disabled", || async { "should-not-serve" });
                });
        })
        .start()
        .await
        .expect("app start");
    let addr = running.http_addr();

    assert_eq!(
        raw_http(addr, "POST", "/sa", &["ingest.example.com"], "")
            .await
            .0,
        200
    );
    assert_eq!(
        raw_http(addr, "POST", "/sa", &["INGEST.EXAMPLE.COM:9443"], "")
            .await
            .2,
        "ingest-ok"
    );
    assert_eq!(
        raw_http(addr, "POST", "/sa", &["ingest.example.com."], "")
            .await
            .0,
        200
    );
    assert_eq!(
        raw_http(addr, "POST", "/sa", &["admin.example.com"], "")
            .await
            .0,
        404
    );
    assert_eq!(
        raw_http(addr, "GET", "/admin/panel", &["ingest.example.com"], "")
            .await
            .0,
        404
    );
    assert_eq!(
        raw_http(addr, "GET", "/admin/panel", &["admin.example.com"], "")
            .await
            .2,
        "plugin-admin"
    );

    assert_eq!(
        raw_http(addr, "GET", "/health", &["admin.example.com"], "")
            .await
            .2,
        "default"
    );
    assert_eq!(
        raw_http(addr, "GET", "/health", &["ingest.example.com"], "")
            .await
            .2,
        "ingest"
    );
    let (status, head, body) = raw_http(addr, "GET", "/health", &["metrics.example.com"], "").await;
    assert_eq!((status, body.as_str()), (200, "metrics"));
    assert!(head.contains("x-scope: metrics"), "{head}");

    let payload = "0123456789abcdef0123456789abcdef";
    assert_eq!(
        raw_http(addr, "POST", "/echo", &["ingest.example.com"], payload)
            .await
            .0,
        413
    );
    assert_eq!(
        raw_http(addr, "POST", "/echo", &["admin.example.com"], payload)
            .await
            .2,
        "32"
    );

    assert_eq!(
        raw_http(addr, "GET", "/v6", &["[::1]:8080"], "").await.2,
        "ipv6-ok"
    );
    assert_eq!(
        raw_http(addr, "GET", "/v6", &["admin.example.com"], "")
            .await
            .0,
        404
    );
    assert_eq!(
        raw_http(
            addr,
            "GET",
            "/sa",
            &["ingest.example.com", "admin.example.com"],
            ""
        )
        .await
        .0,
        400
    );
    assert_eq!(
        raw_http(addr, "GET", "/link", &["admin.example.com"], "")
            .await
            .2,
        "/sa"
    );
    assert_eq!(
        raw_http(addr, "GET", "/disabled", &["admin.example.com"], "")
            .await
            .0,
        404
    );

    running.shutdown().await.expect("shutdown");
}

#[cfg(feature = "http2")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_routing_resolves_http2_authority_over_h2c() {
    let config = test_config(&[
        ("server.http.h2.enabled", json!(true)),
        ("server.http.h2.h2c", json!(true)),
    ]);
    let running = App::new()
        .config(config)
        .routes(|router| {
            router
                .get("/admin", || async { "admin-h2" })
                .host("ingest.example.com", |ingest| {
                    ingest.get("/sa", || async { "ingest-h2" });
                });
        })
        .start()
        .await
        .expect("h2c start");
    let addr = running.http_addr();
    let client = reqwest::Client::builder()
        .http2_prior_knowledge()
        .resolve("ingest.example.com", addr)
        .resolve("admin.example.com", addr)
        .build()
        .expect("h2 client");

    let ok = client
        .get(format!("http://ingest.example.com:{}/sa", addr.port()))
        .send()
        .await
        .expect("ingest request");
    assert_eq!(ok.status(), 200);
    assert_eq!(ok.text().await.expect("body"), "ingest-h2");

    let isolated = client
        .get(format!("http://ingest.example.com:{}/admin", addr.port()))
        .send()
        .await
        .expect("isolated request");
    assert_eq!(isolated.status(), 404);

    let admin = client
        .get(format!("http://admin.example.com:{}/admin", addr.port()))
        .send()
        .await
        .expect("admin request");
    assert_eq!(admin.status(), 200);
    assert_eq!(admin.text().await.expect("body"), "admin-h2");

    let cross = client
        .get(format!("http://admin.example.com:{}/sa", addr.port()))
        .send()
        .await
        .expect("cross request");
    assert_eq!(cross.status(), 404);

    running.shutdown().await.expect("shutdown");
}
