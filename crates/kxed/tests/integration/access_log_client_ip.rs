//! 访问日志的 `client_ip` 在准入层按 Security 生效的 `trusted_proxy` 还原：plugin 经 `merge_main` 合入的路由与 Security 自己返回的拒绝同样带上，与 handler 的 `ClientIp` 同一结论。
//! subscriber 只装在本用例的线程上，同进程并行用例的访问日志收不到，`cargo test` 与 nextest 一致。

use super::transport_limits::{split_response, transport_config};
use kxed::http::router::get;
use kxed::logging::tracing_subscriber::Registry;
use kxed::logging::tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use kxed::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::tracing::field::{Field, Visit};
use kxed_core::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

type Lines = Arc<Mutex<Vec<Vec<(String, String)>>>>;

#[derive(Clone, Default)]
struct AccessLines(Lines);

struct Fields<'a>(&'a mut Vec<(String, String)>);

impl Visit for Fields<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.push((field.name().to_owned(), format!("{value:?}")));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.push((field.name().to_owned(), value.to_owned()));
    }
}

impl<S: kxed::tracing::Subscriber> Layer<S> for AccessLines {
    fn on_event(&self, event: &kxed::tracing::Event<'_>, _: Context<'_, S>) {
        if event.metadata().target() == "kxed::access" {
            let mut fields = Vec::new();
            event.record(&mut Fields(&mut fields));
            self.0.lock().unwrap().push(fields);
        }
    }
}

struct MainRoute;

impl Plugin for MainRoute {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
            graphs.merge_main(
                kxed::http::CoreRouter::new()
                    .route("/plugin-only", get(|| async { "plugin-main" })),
            )
        })
    }
}

async fn get_from(addr: SocketAddr, path: &str, host: &str, client: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nX-Forwarded-For: {client}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.expect("request");
    let mut response = Vec::new();
    let _ = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut response)).await;
    String::from_utf8_lossy(&response).into_owned()
}

fn field<'a>(line: &'a [(String, String)], name: &str) -> Option<&'a str> {
    line.iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

#[tokio::test]
async fn access_log_client_ip_covers_merged_routes_and_security_rejections() {
    let lines = AccessLines::default();
    let _scoped = kxed::tracing::subscriber::set_default(Registry::default().with(lines.clone()));
    kxed_core::testing::pin_callsite_interest();
    let running = App::new()
        .config(transport_config(&[
            ("security.trusted_proxy.policy", json!("forwarded_headers")),
            ("security.trusted_proxy.cidrs", json!(["127.0.0.0/8"])),
            ("security.trusted_hosts", json!(["app.example.com"])),
        ]))
        .plugin(SecurityPlugin::new())
        .plugin(MainRoute)
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();
    let merged = get_from(addr, "/plugin-only", "app.example.com", "203.0.113.7").await;
    assert_eq!(split_response(&merged).0, 200, "{merged}");
    let denied = get_from(addr, "/plugin-only", "evil.example", "198.51.100.4").await;
    assert_eq!(split_response(&denied).0, 400, "{denied}");
    running.shutdown().await.expect("shutdown");

    let lines = lines.0.lock().unwrap().clone();
    let seen: Vec<_> = lines
        .iter()
        .map(|line| (field(line, "status"), field(line, "client_ip")))
        .collect();
    assert_eq!(
        seen,
        [
            (Some("200"), Some("203.0.113.7")),
            (Some("400"), Some("198.51.100.4"))
        ],
        "{lines:?}"
    );
    assert_eq!(field(&lines[0], "route"), Some("/plugin-only"), "{lines:?}");
}
