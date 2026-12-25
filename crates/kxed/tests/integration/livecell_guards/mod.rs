mod cross_site;
mod required_paths;
mod support;

use kxed::App;
use kxed::audit::Actor;
use kxed::http::CoreRouter as Router;
use kxed::plugins::auth::{
    AuthError, AuthGuard, AuthPlugin, AuthSessionValidator, MemoryAuthStore, StoredAuthSession,
};
use kxed::plugins::livecell::LivecellPlugin;
use kxed::plugins::session::SessionPlugin;
use kxed_core::http::get;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use support::{Browser, Probe, config, login, next, send};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn websocket_pages_act_as_the_identity_of_their_guard() {
    for backend in ["memory", "cookie"] {
        check_guard_pages(backend).await;
    }
}

async fn check_guard_pages(backend: &str) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let plugin = LivecellPlugin::new();
    for path in ["/admin", "/desk"] {
        let seen = seen.clone();
        plugin
            .runtime()
            .page(path, move || Probe(seen.clone(), "probe"))
            .unwrap();
    }
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(MemoryAuthStore::new(16).unwrap(), accepting())
        .with_sessions();
    let running = App::new()
        .config(config(&[
            (
                "app.key",
                json!(kxed::crypto::AppKey::generate_base64().unwrap()),
            ),
            ("session.backend", json!(backend)),
            (
                "auth.guard_paths",
                json!([{"prefix": "/admin", "guard": "admin"}]),
            ),
        ]))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .http_router(Router::new().route("/login/{guard}/{subject}", get(login)))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(16).unwrap(), accepting())
                .with_sessions()
                .guard(admin),
        )
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let mut browser = Browser::new(running.http);
    browser.get("/login/user/7").await;
    browser.get("/login/admin/1").await;
    for (path, guard) in [("/admin", "admin"), ("/desk", "user")] {
        let page = browser.open(path).await;
        assert_eq!(page.attribute("data-livecell-guard"), guard, "{path}");
    }

    for guard in [None, Some("user")] {
        let (_, _, reply) = browser.connect("/admin", guard).await;
        assert_eq!(reply, None, "{guard:?} must not connect to an admin page");
    }
    let (mut admin, probe, reply) = browser.connect("/admin", Some("admin")).await;
    assert_eq!(reply.unwrap()["event_id"], "connect");
    send(&mut admin, &probe).await;
    assert_eq!(next(&mut admin).await.unwrap()["event_id"], "probe");

    let (mut desk, probe, reply) = browser.connect("/desk", Some("user")).await;
    assert_eq!(reply.unwrap()["event_id"], "connect");
    send(&mut desk, &probe).await;
    assert_eq!(next(&mut desk).await.unwrap()["event_id"], "probe");
    assert_eq!(
        *seen.lock().unwrap(),
        [
            Actor::new("admin", "1").unwrap(),
            Actor::new("user", "7").unwrap()
        ]
    );
    running.shutdown().await.unwrap();
}

/// 账户状态不是被测对象的用例使用：校验只计数、总是通过。
pub(super) fn accepting() -> Arc<CountingValidator> {
    Arc::new(CountingValidator(Arc::default()))
}

pub(super) struct CountingValidator(Arc<AtomicUsize>);

impl AuthSessionValidator for CountingValidator {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    }
}

/// 每个入站帧只复查一次会话：同一回合的回写再查一次，会让共享认证存储的往返翻倍。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_websocket_frame_checks_the_session_once() {
    let checks = Arc::new(AtomicUsize::new(0));
    let plugin = LivecellPlugin::new();
    let seen = Arc::new(Mutex::new(Vec::new()));
    plugin
        .runtime()
        .page("/desk", move || Probe(seen.clone(), "probe"))
        .unwrap();
    let running = App::new()
        .config(config(&[]))
        .http_router(Router::new().route("/login/{guard}/{subject}", get(login)))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(
                    MemoryAuthStore::new(16).unwrap(),
                    Arc::new(CountingValidator(checks.clone())),
                )
                .with_sessions(),
        )
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let mut browser = Browser::new(running.http);
    browser.get("/login/user/7").await;
    let (mut desk, probe, reply) = browser.connect("/desk", Some("user")).await;
    assert_eq!(reply.unwrap()["event_id"], "connect");
    let before = checks.load(Ordering::SeqCst);
    send(&mut desk, &probe).await;
    assert_eq!(next(&mut desk).await.unwrap()["event_id"], "probe");
    assert_eq!(checks.load(Ordering::SeqCst) - before, 1);
    running.shutdown().await.unwrap();
}
