//! 跨站 WebSocket 劫持：攻击页能让浏览器带上 cookie 连到 `/_livecell`，也能猜到或读到
//! page token，但拿不到只在首屏 HTML 里的 connection 与 csrf，首帧因此必须被拒。

use super::support::{config, login, next, send, try_send, Browser, Probe};
use axum::{routing::get, Router};
use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::livecell::LivecellPlugin;
use kxed::plugins::session::SessionPlugin;
use kxed::App;
use serde_json::json;
use std::sync::{Arc, Mutex};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cross_site_socket_without_the_page_credentials_cannot_act() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let plugin = LivecellPlugin::new();
    let probe = seen.clone();
    plugin
        .runtime()
        .page("/desk", move || Probe(probe.clone(), "desk"))
        .unwrap();
    let running = App::new()
        .runtime_config(config(&[]))
        .axum_router(Router::new().route("/login/{guard}/{subject}", get(login)))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(
                    Arc::new(MemoryAuthStore::new(16).unwrap()),
                    super::accepting(),
                )
                .with_sessions(),
        )
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let mut browser = Browser::new(running.http);
    browser.get("/login/user/7").await;
    let page = browser.open("/desk").await;

    let mut forged = page.frame("connect", "connect", "connect");
    forged["guard"] = json!("user");
    forged["connection"] = json!("0".repeat(page.connection.len()));
    forged["csrf"] = json!("0".repeat(page.csrf.len()));
    let mut missing = forged.clone();
    let fields = missing.as_object_mut().unwrap();
    fields.remove("connection");
    fields.remove("csrf");
    for first in [forged, missing] {
        let mut socket = browser.socket(Some("https://evil.example")).await;
        send(&mut socket, &first).await;
        if let Some(reply) = next(&mut socket).await {
            assert!(reply.get("error").is_some(), "{first} -> {reply}");
            let mut event = first.clone();
            event["kind"] = json!("event");
            event["event_id"] = json!("hijack");
            event["target"] = json!("probe");
            event["calls"] = json!([{"method": "probe"}]);
            if try_send(&mut socket, &event).await {
                let after = next(&mut socket).await;
                assert!(
                    after
                        .as_ref()
                        .is_none_or(|reply| reply.get("error").is_some()),
                    "{after:?}"
                );
            }
        }
    }
    assert!(seen.lock().unwrap().is_empty());

    let mut socket = browser.socket(None).await;
    let mut connect = page.frame("connect", "connect", "connect");
    connect["guard"] = json!("user");
    send(&mut socket, &connect).await;
    assert_eq!(next(&mut socket).await.unwrap()["event_id"], "connect");
    let mut event = connect.clone();
    event["kind"] = json!("event");
    event["event_id"] = json!("probe");
    event["target"] = json!("probe");
    event["calls"] = json!([{"method": "probe"}]);
    send(&mut socket, &event).await;
    assert_eq!(next(&mut socket).await.unwrap()["event_id"], "probe");
    assert_eq!(seen.lock().unwrap().len(), 1);
    running.shutdown().await.unwrap();
}
