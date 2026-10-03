//! `/readyz` 503 时正文逐行给出原因，运维不必再翻日志判断是哪个依赖或阶段挡住了流量。

use crate::transport_limits::{http_get, transport_config};
use kxed::plugin::{Plugin, PluginDrain, PluginFuture, PluginHealth, PluginStart};
use kxed::prelude::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Clone, Default)]
struct Probe {
    health: Arc<Mutex<Option<PluginHealth>>>,
    draining: Arc<Notify>,
    release: Arc<Notify>,
}

struct ReasonProbe(Probe);

impl Plugin for ReasonProbe {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            *self.0.health.lock().unwrap() = Some(ctx.health());
            Ok(())
        })
    }

    fn begin_drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            self.0.draining.notify_one();
            self.0.release.notified().await;
            Ok(())
        })
    }
}

fn body(response: &str) -> &str {
    response.split_once("\r\n\r\n").map_or("", |(_, body)| body)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn readyz_lists_why_the_process_is_not_ready() {
    let probe = Probe::default();
    let running = App::new()
        .runtime_config(transport_config(&[]))
        .plugin(ReasonProbe(probe.clone()))
        .start()
        .await
        .expect("start");
    let health = probe.health.lock().unwrap().clone().expect("health");

    let ready = http_get(running.http, "/readyz", "").await;
    assert!(ready.starts_with("HTTP/1.1 200"), "{ready}");
    assert_eq!(body(&ready), "ready");

    health.not_ready("dependency unavailable");
    let blocked = http_get(running.http, "/readyz", "").await;
    assert!(blocked.starts_with("HTTP/1.1 503"), "{blocked}");
    let reasons = body(&blocked);
    assert!(reasons.starts_with("not ready\n"), "{reasons}");
    assert!(
        reasons
            .lines()
            .any(|line| line.starts_with("reason: plugin ") && line.contains("ReasonProbe")),
        "{reasons}"
    );
    assert!(
        !reasons.contains("dependency unavailable"),
        "transient reasons can carry dependency addresses and stay out of the body"
    );

    health.ready();
    assert_eq!(body(&http_get(running.http, "/readyz", "").await), "ready");

    let http = running.http;
    let shutdown = tokio::spawn(running.shutdown());
    tokio::time::timeout(Duration::from_secs(5), probe.draining.notified())
        .await
        .expect("begin_drain started");
    let draining = http_get(http, "/readyz", "").await;
    probe.release.notify_one();
    shutdown.await.expect("shutdown task").expect("shutdown");
    assert!(draining.starts_with("HTTP/1.1 503"), "{draining}");
    assert!(body(&draining).contains("reason: draining"), "{draining}");
}
