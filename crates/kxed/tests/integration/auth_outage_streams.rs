//! 认证存储中断时服务端推送的 SSE 流与 channels WebSocket 连接行为一致：短暂中断保持连接，持续中断直接关闭且不发 `unauthorized`，中断期间显式撤销则发送 `unauthorized`。两条连接各占独立会话以便按会话注入故障。

use futures_util::{stream, SinkExt, StreamExt};
use kxed::app::Running;
use kxed::http::sse::{Event as SseEvent, Sse, UNAUTHORIZED_EVENT};
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, IssuedToken,
    LoginOptions, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// 认证存储连续不可用这么多次才结束连接，与框架的宽限一致。
const GRACE_CHECKS: usize = 3;
const POLL: Duration = Duration::from_millis(10);

#[event]
pub struct OrderBoxed {
    pub order: u64,
}

#[derive(Clone, Copy, Default)]
struct Counts {
    down: bool,
    failures: usize,
    answers: usize,
}

/// 按会话开关的存储故障：每条连接的连续不可用次数各自可控，不受另一条连接复查相位的影响。
#[derive(Default)]
struct Gate(Mutex<HashMap<String, Counts>>);

impl AuthSessionValidator for Gate {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        let mut sessions = self.0.lock().unwrap();
        let counts = sessions.entry(session.info.id.clone()).or_default();
        if counts.down {
            counts.failures += 1;
            return Err(AuthError::Unavailable);
        }
        counts.answers += 1;
        Ok(true)
    }
}

impl Gate {
    fn counts(&self, session: &str) -> Counts {
        self.0
            .lock()
            .unwrap()
            .get(session)
            .copied()
            .unwrap_or_default()
    }

    fn set_down(&self, session: &str, down: bool) {
        self.0
            .lock()
            .unwrap()
            .entry(session.to_owned())
            .or_default()
            .down = down;
    }

    async fn until(&self, session: &str, what: &str, done: impl Fn(Counts) -> bool) {
        tokio::time::timeout(EVENT_LIMIT, async {
            while !done(self.counts(session)) {
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{what} for session {session}"));
    }

    /// 连续不可用 `n` 次后恢复，等到恢复后的一次成功复查，连续计数就此清零。
    async fn brief_outage(&self, session: &str, n: usize) {
        let target = self.counts(session).failures + n;
        self.set_down(session, true);
        self.until(session, "unavailable rechecks", |counts| {
            counts.failures >= target
        })
        .await;
        self.set_down(session, false);
        let answers = self.counts(session).answers;
        self.until(session, "a healthy recheck", |counts| {
            counts.answers > answers
        })
        .await;
    }
}

struct Streams {
    running: Running,
    gate: Arc<Gate>,
    socket: Socket,
    socket_session: IssuedToken,
    sse: reqwest::Response,
    sse_session: IssuedToken,
    sse_text: String,
}

async fn open() -> Streams {
    let gate = Arc::new(Gate::default());
    let running = App::new()
        .config(crate::ephemeral::config())
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), gate.clone()))
        .socket("/ws", kxed::net::Socket::new())
        .routes(|router| {
            router.get(
                "/orders",
                |ctx: AppCtx| async move { Sse::new(&ctx, ticks()) },
            );
        })
        .start()
        .await
        .expect("start");
    let socket_session = login(&running).await;
    let sse_session = login(&running).await;
    let mut request = format!("ws://{}/ws", running.http_addr())
        .into_client_request()
        .unwrap();
    let bearer = format!("Bearer {}", socket_session.token.expose_secret());
    request
        .headers_mut()
        .insert("authorization", bearer.parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("WebSocket upgrade");
    let subscribe = json!({"type": "subscribe", "topic": "orders.42"}).to_string();
    socket.send(Message::Text(subscribe.into())).await.unwrap();
    assert_eq!(
        next_json(&mut socket).await,
        json!({"type": "reply", "topic": "orders.42", "ok": true})
    );
    let sse = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .get(format!("http://{}/orders", running.http_addr()))
        .bearer_auth(sse_session.token.expose_secret())
        .send()
        .await
        .expect("connect");
    assert_eq!(sse.status(), 200);
    Streams {
        running,
        gate,
        socket,
        socket_session,
        sse,
        sse_session,
        sse_text: String::new(),
    }
}

/// 每 50ms 一条的服务端事件：发出前经身份复查。
fn ticks() -> impl futures_util::Stream<Item = Result<SseEvent, Infallible>> {
    stream::unfold((), |_| async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        Some((Ok(SseEvent::default().data("news")), ()))
    })
}

async fn login(running: &Running) -> IssuedToken {
    let guards = running.require_state::<AuthGuards>().unwrap();
    guards
        .get("user")
        .expect("default guard")
        .issue_token(AuthPrincipal::new("7"), LoginOptions::default())
        .await
        .unwrap()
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

impl Streams {
    fn sessions(&self) -> [String; 2] {
        [
            self.socket_session.session.id.clone(),
            self.sse_session.session.id.clone(),
        ]
    }

    /// 两个会话同时进入中断，各自至少被复查到一次不可用。
    async fn store_down(&self) {
        for session in self.sessions() {
            self.gate.set_down(&session, true);
        }
        for session in self.sessions() {
            self.gate
                .until(&session, "an unavailable recheck", |counts| {
                    counts.failures >= 1
                })
                .await;
        }
    }

    async fn broadcast_reaches_both(&mut self) {
        self.running
            .app()
            .broadcast("orders.42", OrderBoxed { order: 42 })
            .await
            .expect("broadcast");
        assert_eq!(
            next_json(&mut self.socket).await,
            json!({"kind": "OrderBoxed", "body": {"order": 42}, "topic": "orders.42"})
        );
        let ended = self
            .read_sse_until(|text| text.contains("data: news"))
            .await;
        assert!(
            !ended,
            "the stream delivers its server-pushed events: {}",
            self.sse_text
        );
        self.sse_text.clear();
    }

    /// 读 SSE 直到 `done` 成立或流结束；返回流是否已结束。
    async fn read_sse_until(&mut self, done: impl Fn(&str) -> bool) -> bool {
        tokio::time::timeout(EVENT_LIMIT, async {
            while !done(&self.sse_text) {
                match self.sse.chunk().await.expect("read chunk") {
                    Some(chunk) => self.sse_text.push_str(&String::from_utf8_lossy(&chunk)),
                    None => return true,
                }
            }
            false
        })
        .await
        .expect("the stream answers in time")
    }

    async fn revoke_both(&self) {
        let guards = self.running.require_state::<AuthGuards>().unwrap();
        let sessions = guards.get("user").expect("default guard").clone();
        for session in self.sessions() {
            let scope = RevokeScope::Session(session);
            assert_eq!(sessions.revoke("7", scope).await.unwrap(), 1);
        }
    }
}

/// 每条连接都经历两段各两次的不可用，中间各有一次成功复查：两条连接都不断开，照常收广播。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn brief_store_outages_keep_both_the_topic_stream_and_the_channels_connection() {
    let mut streams = open().await;
    let [socket_session, sse_session] = streams.sessions();
    let gate = streams.gate.clone();
    tokio::join!(
        async {
            gate.brief_outage(&socket_session, 2).await;
            gate.brief_outage(&socket_session, 2).await;
        },
        async {
            gate.brief_outage(&sse_session, 2).await;
            gate.brief_outage(&sse_session, 2).await;
        },
    );

    streams.broadcast_reaches_both().await;
    streams.running.shutdown().await.expect("shutdown");
}

/// 宽限期内两条连接照常收广播；持续不可用后都关闭且都不发 `unauthorized`，客户端按退避重连。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lasting_store_outage_ends_both_without_unauthorized() {
    let mut streams = open().await;
    streams.store_down().await;
    streams.broadcast_reaches_both().await;

    while let Some(message) = next(&mut streams.socket).await {
        assert!(
            !matches!(message, Message::Text(_) | Message::Binary(_)),
            "an unavailable store closes the connection silently: {message:?}"
        );
    }
    assert!(streams.read_sse_until(|_| false).await);
    assert!(
        !streams.sse_text.contains(UNAUTHORIZED_EVENT),
        "an unavailable store ends the stream silently: {}",
        streams.sse_text
    );
    for session in streams.sessions() {
        let failures = streams.gate.counts(&session).failures;
        assert!(
            failures >= GRACE_CHECKS,
            "{session} closed after {failures} unavailable rechecks"
        );
    }
    streams.running.shutdown().await.expect("shutdown");
}

/// 宽限只针对存储不可用：中断期间撤销，两条连接都在下一次复查发 `unauthorized`。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoking_during_a_store_outage_closes_the_socket_and_farewells_the_stream() {
    let mut streams = open().await;
    streams.store_down().await;
    streams.revoke_both().await;

    // WS 发送 close 帧直接收尾，无后续业务数据帧；SSE 在流尾写出 unauthorized 事件。
    assert!(
        matches!(
            next(&mut streams.socket).await,
            Some(Message::Close(_)) | None
        ),
        "the revoked socket closes instead of carrying data"
    );
    let farewell = format!("event: {UNAUTHORIZED_EVENT}\n");
    streams
        .read_sse_until(|text| text.contains(&farewell))
        .await;
    assert!(streams.sse_text.contains(&farewell), "{}", streams.sse_text);
    streams.running.shutdown().await.expect("shutdown");
}
