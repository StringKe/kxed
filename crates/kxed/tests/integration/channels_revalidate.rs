//! 按会话撤销分不出是哪条连接，不触发按 subject 的断开：channels 连接与 `Sse::from_topic` 流靠每个间隔一次的身份复查发现，
//! 撤销之后不等任何广播就退出 topic 并告别，同一用户其他会话的连接照常收广播；认证存储短暂不可用不断开连接。

use futures_util::{SinkExt, StreamExt};
use kxed::app::Running;
use kxed::http::sse::{Sse, UNAUTHORIZED_EVENT};
use kxed::net::channels;
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, IssuedToken,
    LoginOptions, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::time::Duration;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

#[event]
pub struct OrderPacked {
    pub order: u64,
}

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

/// 账户 validator 按开关模拟认证存储故障，并分别记下不可用与成功的应答次数。
#[derive(Default)]
struct Outage {
    down: AtomicBool,
    failures: AtomicUsize,
    answers: AtomicUsize,
}

impl AuthSessionValidator for Outage {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        if self.down.load(SeqCst) {
            self.failures.fetch_add(1, SeqCst);
            return Err(AuthError::Unavailable);
        }
        self.answers.fetch_add(1, SeqCst);
        Ok(true)
    }
}

async fn start() -> Running {
    start_with(Active).await
}

async fn start_with(validator: impl AuthSessionValidator) -> Running {
    App::new()
        .config(crate::ephemeral::config())
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), validator))
        .channel("orders.{id}", |_, _| async { Ok(true) })
        .ws("/ws", channels())
        .routes(|router| {
            router.route(
                "/orders",
                get(|ctx: AppCtx| async move { Sse::from_topic(&ctx, "orders.42").await }),
            );
        })
        .start()
        .await
        .expect("start")
}

async fn login(running: &Running, subject: &str) -> IssuedToken {
    let guards = running.require_state::<AuthGuards>().unwrap();
    guards
        .get("user")
        .expect("default guard")
        .issue_token(AuthPrincipal::new(subject), LoginOptions::default())
        .await
        .unwrap()
}

async fn revoke_session(running: &Running, subject: &str, issued: &IssuedToken) {
    let guards = running.require_state::<AuthGuards>().unwrap();
    let sessions = guards.get("user").expect("default guard").clone();
    let scope = RevokeScope::Session(issued.session.id.clone());
    assert_eq!(sessions.revoke(subject, scope).await.unwrap(), 1);
}

async fn connect(running: &Running, issued: &IssuedToken) -> Socket {
    let mut request = format!("ws://{}/ws", running.http_addr())
        .into_client_request()
        .unwrap();
    let value = format!("Bearer {}", issued.token.expose_secret())
        .parse()
        .unwrap();
    request.headers_mut().insert("authorization", value);
    let (socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("WebSocket upgrade");
    socket
}

async fn next(socket: &mut Socket) -> Option<Message> {
    loop {
        let message = tokio::time::timeout(EVENT_LIMIT, socket.next())
            .await
            .expect("a frame in time")?;
        let Ok(message) = message else {
            return None;
        };
        if !matches!(message, Message::Ping(_) | Message::Pong(_)) {
            return Some(message);
        }
    }
}

async fn next_json(socket: &mut Socket) -> Value {
    match next(socket).await {
        Some(Message::Text(text)) => serde_json::from_str(text.as_str()).expect("JSON frame"),
        other => panic!("expected a text frame, got {other:?}"),
    }
}

async fn subscribe(socket: &mut Socket, topic: &str) {
    let frame = json!({"type": "subscribe", "topic": topic}).to_string();
    socket
        .send(Message::Text(frame.into()))
        .await
        .expect("send");
    assert_eq!(
        next_json(socket).await,
        json!({"type": "subscribed", "topic": topic})
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoking_one_session_says_unauthorized_on_its_idle_channels_connection_only() {
    let running = start().await;
    let phone = login(&running, "7").await;
    let laptop = login(&running, "7").await;
    let mut revoked = connect(&running, &phone).await;
    let mut kept = connect(&running, &laptop).await;
    subscribe(&mut revoked, "orders.42").await;
    subscribe(&mut kept, "orders.42").await;

    revoke_session(&running, "7", &phone).await;

    assert_eq!(
        next_json(&mut revoked).await,
        json!({"type": "unauthorized"})
    );
    running
        .app()
        .broadcast("orders.42", OrderPacked { order: 42 })
        .await
        .expect("broadcast");
    assert_eq!(
        next_json(&mut kept).await,
        json!({"kind": "OrderPacked","body": {"order": 42}, "topic": "orders.42"})
    );
    while let Some(message) = next(&mut revoked).await {
        assert!(
            !matches!(message, Message::Text(_) | Message::Binary(_)),
            "the revoked connection must not receive the broadcast: {message:?}"
        );
    }
    running.shutdown().await.expect("shutdown");
}

/// 撤销之后没有任何广播：流靠空闲期间的复查结束，不等下一个事件。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoking_the_session_ends_an_idle_topic_stream_with_an_unauthorized_frame() {
    let running = start().await;
    let issued = login(&running, "7").await;
    let mut response = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .get(format!("http://{}/orders", running.http_addr()))
        .bearer_auth(issued.token.expose_secret())
        .send()
        .await
        .expect("connect");
    assert_eq!(response.status(), 200);

    revoke_session(&running, "7", &issued).await;

    let text = tokio::time::timeout(EVENT_LIMIT, async {
        let mut text = String::new();
        while let Some(chunk) = response.chunk().await.expect("read chunk") {
            text.push_str(&String::from_utf8_lossy(&chunk));
        }
        text
    })
    .await
    .expect("the stream ends after the session is revoked");
    assert!(
        text.contains(&format!("event: {UNAUTHORIZED_EVENT}\n")),
        "{text}"
    );
    running.shutdown().await.expect("shutdown");
}

async fn until(what: &str, done: impl Fn() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

/// 存储连续不可用 `n` 次后恢复，等到恢复后的一次成功复查。
async fn outage(validator: &Outage, n: usize) {
    let target = validator.failures.load(SeqCst) + n;
    validator.down.store(true, SeqCst);
    until("the store is reported unavailable", || {
        validator.failures.load(SeqCst) >= target
    })
    .await;
    validator.down.store(false, SeqCst);
    let answers = validator.answers.load(SeqCst);
    until("a healthy recheck after the outage", || {
        validator.answers.load(SeqCst) > answers
    })
    .await;
}

async fn assert_receives_broadcast(running: &Running, socket: &mut Socket) {
    running
        .app()
        .broadcast("orders.42", OrderPacked { order: 42 })
        .await
        .expect("broadcast");
    assert_eq!(
        next_json(socket).await,
        json!({"kind": "OrderPacked","body": {"order": 42}, "topic": "orders.42"})
    );
}

/// 两段各两次的不可用之间有一次成功复查：计数清零，连接一直收广播。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn brief_store_outages_keep_the_channels_connection_open() {
    let validator = Arc::new(Outage::default());
    let running = start_with(validator.clone()).await;
    let issued = login(&running, "7").await;
    let mut socket = connect(&running, &issued).await;
    subscribe(&mut socket, "orders.42").await;

    outage(&validator, 2).await;
    outage(&validator, 2).await;

    assert_receives_broadcast(&running, &mut socket).await;
    running.shutdown().await.expect("shutdown");
}

/// 宽限期内照常收广播；持续不可用最终关闭连接，不发 `unauthorized`，客户端按退避重连。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lasting_store_outage_closes_the_channels_connection_without_unauthorized() {
    let validator = Arc::new(Outage::default());
    let running = start_with(validator.clone()).await;
    let issued = login(&running, "7").await;
    let mut socket = connect(&running, &issued).await;
    subscribe(&mut socket, "orders.42").await;

    validator.down.store(true, SeqCst);
    until("the store is reported unavailable", || {
        validator.failures.load(SeqCst) >= 1
    })
    .await;
    assert_receives_broadcast(&running, &mut socket).await;

    while let Some(message) = next(&mut socket).await {
        assert!(
            !matches!(message, Message::Text(_) | Message::Binary(_)),
            "an unavailable store closes the connection silently: {message:?}"
        );
    }
    assert!(
        validator.failures.load(SeqCst) >= 2,
        "the connection outlives a single unavailable recheck"
    );
    running.shutdown().await.expect("shutdown");
}

/// 宽限只针对存储不可用：宽限期内明确撤销仍在下一次复查发 `unauthorized`。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoking_during_a_store_outage_still_says_unauthorized() {
    let validator = Arc::new(Outage::default());
    let running = start_with(validator.clone()).await;
    let issued = login(&running, "7").await;
    let mut socket = connect(&running, &issued).await;
    subscribe(&mut socket, "orders.42").await;

    validator.down.store(true, SeqCst);
    until("the store is reported unavailable", || {
        validator.failures.load(SeqCst) >= 1
    })
    .await;
    revoke_session(&running, "7", &issued).await;

    assert_eq!(
        next_json(&mut socket).await,
        json!({"type": "unauthorized"})
    );
    running.shutdown().await.expect("shutdown");
}
