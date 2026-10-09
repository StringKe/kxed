//! 已打开页面上的 event 按页面路径复查 AuthorizationPlugin 的策略：去掉角色之后，
//! 下一条 event 被拒，组件不再执行。

use super::support::{config, login, next, send, Browser, Probe};
use axum::{routing::get, Router};
use kxed::access::{AccessFuture, Grants, GuardAccess};
use kxed::identity::Identity;
use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::authz::AuthorizationPlugin;
use kxed::plugins::livecell::LivecellPlugin;
use kxed::plugins::session::SessionPlugin;
use kxed::App;
use serde_json::json;
use std::sync::{Arc, Mutex};

struct SharedGrants(Arc<Mutex<Grants>>);

impl GuardAccess for SharedGrants {
    fn grants<'a>(&'a self, _: &'a Identity) -> AccessFuture<'a> {
        let grants = self.0.lock().unwrap().clone();
        Box::pin(async move { Ok(grants) })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoking_the_role_stops_events_on_an_open_page() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let plugin = LivecellPlugin::new();
    let probe = seen.clone();
    plugin
        .runtime()
        .page("/desk", move || Probe(probe.clone(), "desk"))
        .unwrap();
    let grants = Arc::new(Mutex::new(
        Grants::new(["staff"], Vec::<&str>::new()).unwrap(),
    ));
    let policy = json!({"principal": {"kind": "role", "name": "staff"}, "domain": "*",
        "object": "/desk", "object_match": "prefix", "action": "GET", "effect": "allow"});
    let running = App::new()
        .config(config(&[
            ("authorization.policies", json!([policy])),
            (
                "authorization.public_paths",
                json!(["/login", "/_livecell"]),
            ),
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
                .with_access(Arc::new(SharedGrants(grants.clone())))
                .with_sessions(),
        )
        .plugin(AuthorizationPlugin::new())
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let mut browser = Browser::new(running.http);
    browser.get("/login/user/7").await;
    let (mut desk, mut event, reply) = browser.connect("/desk", Some("user")).await;
    assert_eq!(reply.unwrap()["event_id"], "connect");
    event["guard"] = json!("user");
    send(&mut desk, &event).await;
    let allowed = next(&mut desk).await.unwrap();
    assert_eq!(allowed["event_id"], "probe", "{allowed}");
    assert_eq!(seen.lock().unwrap().len(), 1);

    *grants.lock().unwrap() = Grants::default();
    event["event_id"] = json!("probe-2");
    event["revision"] = allowed["revision"].clone();
    send(&mut desk, &event).await;
    // 页面已无权访问：event 的 Forbidden 按连接级拒绝关闭 socket，或回 forbidden 命令错误。
    let denied = next(&mut desk).await;
    assert!(
        denied
            .as_ref()
            .is_none_or(|reply| reply["error"]["code"] == "forbidden"),
        "{denied:?}"
    );
    assert_eq!(seen.lock().unwrap().len(), 1);
    running.shutdown().await.unwrap();
}
