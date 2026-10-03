//! 只装 AuthPlugin 时，`auth.required_paths` 同样约束 Livecell 的导航与重挂：
//! 匿名 viewer 拿不到要求登录的页面内容。

use super::support::{config, login, next, send, Browser, Probe};
use axum::{routing::get, Router};
use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::livecell::LivecellPlugin;
use kxed::plugins::session::SessionPlugin;
use kxed::App;
use serde_json::json;
use std::sync::{Arc, Mutex};

const ADMIN_TEXT: &str = "admin-only-content";

async fn start(recovery: bool) -> kxed::Running {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let plugin = LivecellPlugin::new();
    for (path, text) in [("/start", "start-page"), ("/admin", ADMIN_TEXT)] {
        let seen = seen.clone();
        plugin
            .runtime()
            .page(path, move || Probe(seen.clone(), text))
            .unwrap();
    }
    App::new()
        .runtime_config(config(&[
            ("auth.required_paths", json!(["/admin"])),
            ("livecell.recovery", json!(recovery)),
        ]))
        .http_bind("127.0.0.1:0".parse().unwrap())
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
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn anonymous_navigation_into_a_required_path_reloads_instead_of_rendering() {
    let running = start(false).await;
    let mut browser = Browser::new(running.http);
    let (status, body) = browser.get_status("/admin").await;
    assert_eq!(status, 401);
    assert!(!body.contains(ADMIN_TEXT));

    let page = browser.open("/start").await;
    let mut socket = browser.socket(None).await;
    send(&mut socket, &connect_frame(&page)).await;
    assert_eq!(next(&mut socket).await.unwrap()["event_id"], "connect");
    let mut navigate = page.frame("navigate", "nav-1", "/admin");
    navigate["guard"] = json!("user");
    send(&mut socket, &navigate).await;
    let reply = next(&mut socket).await.expect("navigate reply");
    assert_eq!(
        reply["effects"],
        json!([{"kind": "redirect", "url": "/admin"}]),
        "{reply}"
    );
    assert!(!reply.to_string().contains(ADMIN_TEXT), "{reply}");

    browser.get("/login/user/7").await;
    let page = browser.open("/start").await;
    let mut socket = browser.socket(None).await;
    send(&mut socket, &connect_frame(&page)).await;
    assert_eq!(next(&mut socket).await.unwrap()["event_id"], "connect");
    let mut navigate = page.frame("navigate", "nav-2", "/admin");
    navigate["guard"] = json!("user");
    send(&mut socket, &navigate).await;
    let reply = next(&mut socket).await.expect("navigate reply");
    assert!(reply.to_string().contains(ADMIN_TEXT), "{reply}");
    running.shutdown().await.unwrap();
}

fn connect_frame(page: &super::support::Page) -> serde_json::Value {
    let mut frame = page.frame("connect", "connect", "connect");
    frame["guard"] = json!("user");
    frame
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn anonymous_remount_into_a_required_path_is_forbidden() {
    let running = start(true).await;
    let mut browser = Browser::new(running.http);
    let page = browser.open("/start").await;
    let mut remount = page.frame("remount", "remount-1", "/admin");
    remount["guard"] = json!("user");
    let (status, body) = browser.post("/_livecell", &remount).await;
    assert_eq!(status, 403, "{body}");
    assert!(!body.contains(ADMIN_TEXT), "{body}");
    running.shutdown().await.unwrap();
}
