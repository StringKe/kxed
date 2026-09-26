#![cfg(all(
    feature = "livecell",
    feature = "auth-session",
    feature = "session-memory"
))]

use axum::{extract::Path, routing::get, Router};
use futures_util::{SinkExt, StreamExt};
use kxed::audit::{current_actor, Actor};
use kxed::plugins::auth::{
    AuthFuture, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator,
    LoginOptions, MemoryAuthStore, StoredAuthSession,
};
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellPlugin,
    RenderContext,
};
use kxed::plugins::session::{Session, SessionPlugin};
use kxed::{App, ConfigLoader, RequestContext, RuntimeConfig};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// WebSocket 升级请求落在 `/_livecell`，primary guard 是 user；admin 页的回调必须以 admin 身份执行。
struct Probe(Arc<Mutex<Vec<Actor>>>);

impl LiveComponent for Probe {
    fn event<'a>(
        &'a mut self,
        _: ComponentEvent,
        _: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        self.0.lock().unwrap().push(current_actor());
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _: RenderContext<'_>) -> Html {
        Html::text("probe")
    }
}

async fn login(
    Path((guard, subject)): Path<(String, String)>,
    context: RequestContext,
    session: Session,
) -> &'static str {
    let sessions = context
        .state::<AuthGuards>()
        .unwrap()
        .get(&guard)
        .unwrap()
        .clone();
    sessions
        .login(
            &session,
            AuthPrincipal::new(subject),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    "ok"
}

struct Browser {
    address: SocketAddr,
    cookies: BTreeMap<String, String>,
}

impl Browser {
    fn cookie(&self) -> String {
        self.cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    async fn get(&mut self, path: &str) -> String {
        let mut stream = tokio::net::TcpStream::connect(self.address).await.unwrap();
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nCookie: {}\r\n\r\n",
            self.address,
            self.cookie()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).await.unwrap();
        let text = String::from_utf8(bytes).unwrap();
        let (headers, body) = text.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("HTTP/1.1 200"), "{headers}");
        for line in headers
            .lines()
            .filter(|line| line.to_ascii_lowercase().starts_with("set-cookie:"))
        {
            let pair = line
                .split_once(':')
                .unwrap()
                .1
                .trim()
                .split(';')
                .next()
                .unwrap();
            let (name, value) = pair.split_once('=').unwrap();
            self.cookies.insert(name.to_string(), value.to_string());
        }
        body.to_string()
    }

    /// 打开页面并用首帧建立 WebSocket 连接；返回首帧的回复，被拒时为 `None`。
    async fn connect(&mut self, path: &str, guard: Option<&str>) -> (Socket, Value, Option<Value>) {
        let page = self.get(path).await;
        let attribute = |name: &str| {
            page.split_once(&format!("{name}=\""))
                .unwrap()
                .1
                .split_once('"')
                .unwrap()
                .0
                .to_string()
        };
        let mut request = format!("ws://{}/_livecell", self.address)
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("Cookie", self.cookie().parse().unwrap());
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        let mut frame = json!({
            "version": 1, "kind": "connect", "event_id": "connect", "target": "connect", "revision": 0,
            "page": attribute("data-livecell-page"), "connection": attribute("data-livecell-connection"), "csrf": attribute("data-livecell-csrf"),
        });
        assert_eq!(
            attribute("data-livecell-guard"),
            if path.starts_with("/admin") {
                "admin"
            } else {
                "user"
            }
        );
        if let Some(guard) = guard {
            frame["guard"] = json!(guard);
        }
        socket
            .send(Message::Text(frame.to_string().into()))
            .await
            .unwrap();
        let reply = next(&mut socket).await;
        frame["kind"] = json!("event");
        frame["event_id"] = json!("probe");
        frame["target"] = json!("probe");
        frame["calls"] = json!([{"method": "probe"}]);
        (socket, frame, reply)
    }
}

async fn next(socket: &mut Socket) -> Option<Value> {
    match tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .expect("frame or close")
    {
        Some(Ok(Message::Text(text))) => Some(serde_json::from_str(&text).unwrap()),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn websocket_pages_act_as_the_identity_of_their_guard() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let plugin = LivecellPlugin::new();
    for path in ["/admin", "/desk"] {
        let seen = seen.clone();
        plugin
            .runtime()
            .page(path, move || Probe(seen.clone()))
            .unwrap();
    }
    let repository = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.tcp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.udp.bind", "127.0.0.1:0")
        .unwrap()
        .with_override(
            "auth.guard_paths",
            json!([{"prefix": "/admin", "guard": "admin"}]),
        )
        .unwrap()
        .load()
        .unwrap();
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(Arc::new(MemoryAuthStore::new(16).unwrap()))
        .with_sessions();
    let running = App::new()
        .runtime_config(RuntimeConfig::from_repository(repository).unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .axum_router(Router::new().route("/login/{guard}/{subject}", get(login)))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(Arc::new(MemoryAuthStore::new(16).unwrap()))
                .with_sessions()
                .guard(admin),
        )
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let mut browser = Browser {
        address: running.http,
        cookies: BTreeMap::new(),
    };
    browser.get("/login/user/7").await;
    browser.get("/login/admin/1").await;

    for guard in [None, Some("user")] {
        let (_, _, reply) = browser.connect("/admin", guard).await;
        assert_eq!(reply, None, "{guard:?} must not connect to an admin page");
    }
    let (mut admin, probe, reply) = browser.connect("/admin", Some("admin")).await;
    assert_eq!(reply.unwrap()["event_id"], "connect");
    admin
        .send(Message::Text(probe.to_string().into()))
        .await
        .unwrap();
    assert_eq!(next(&mut admin).await.unwrap()["event_id"], "probe");

    let (mut desk, probe, reply) = browser.connect("/desk", Some("user")).await;
    assert_eq!(reply.unwrap()["event_id"], "connect");
    desk.send(Message::Text(probe.to_string().into()))
        .await
        .unwrap();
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

struct CountingValidator(Arc<AtomicUsize>);

impl AuthSessionValidator for CountingValidator {
    fn valid<'a>(&'a self, _: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(true) })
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
        .page("/desk", move || Probe(seen.clone()))
        .unwrap();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .axum_router(Router::new().route("/login/{guard}/{subject}", get(login)))
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(Arc::new(MemoryAuthStore::new(16).unwrap()))
                .with_validator(Arc::new(CountingValidator(checks.clone())))
                .with_sessions(),
        )
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let mut browser = Browser {
        address: running.http,
        cookies: BTreeMap::new(),
    };
    browser.get("/login/user/7").await;
    let (mut desk, probe, reply) = browser.connect("/desk", Some("user")).await;
    assert_eq!(reply.unwrap()["event_id"], "connect");
    let before = checks.load(Ordering::SeqCst);
    desk.send(Message::Text(probe.to_string().into()))
        .await
        .unwrap();
    assert_eq!(next(&mut desk).await.unwrap()["event_id"], "probe");
    assert_eq!(checks.load(Ordering::SeqCst) - before, 1);
    running.shutdown().await.unwrap();
}
