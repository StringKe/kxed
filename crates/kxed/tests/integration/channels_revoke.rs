//! 带身份的 channels 连接与 `Sse::from_topic` 流按 `Identity::uid` 登记：撤销全部凭据后不等任何检查就被关闭，
//! 其他用户的连接不受影响；订阅多个频道的连接从信封的 `topic` 分辨 Event 来自哪一个。

use futures_util::{SinkExt, StreamExt};
use kxed::app::Running;
use kxed::http::sse::{Sse, UNAUTHORIZED_EVENT};
use kxed::net::channels;
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

#[event]
pub struct OrderShipped {
    pub order: u64,
}

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

async fn start() -> Running {
    start_with(crate::ephemeral::config()).await
}

async fn start_with(config: ConfigLoader) -> Running {
    App::new()
        .config(config)
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), Active))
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

async fn token(running: &Running, subject: &str) -> String {
    let guards = running.require_state::<AuthGuards>().unwrap();
    let issued = guards
        .get("user")
        .expect("default guard")
        .issue_token(AuthPrincipal::new(subject), LoginOptions::default())
        .await
        .unwrap();
    issued.token.expose_secret().to_owned()
}

async fn revoke_all(running: &Running, subject: &str) {
    let guards = running.require_state::<AuthGuards>().unwrap();
    let sessions = guards.get("user").expect("default guard").clone();
    sessions.revoke(subject, RevokeScope::All).await.unwrap();
}

async fn connect(running: &Running, bearer: &str) -> Socket {
    let mut request = format!("ws://{}/ws", running.http_addr())
        .into_client_request()
        .unwrap();
    let value = format!("Bearer {bearer}").parse().unwrap();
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
            .expect("a frame in time")?
            .expect("WebSocket read");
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
async fn revoking_every_credential_closes_the_channels_connection_with_4001() {
    let running = start().await;
    let bearer = token(&running, "7").await;
    let mut member = connect(&running, &bearer).await;
    let mut bystander = connect(&running, &token(&running, "8").await).await;
    subscribe(&mut member, "orders.42").await;
    subscribe(&mut bystander, "orders.42").await;

    revoke_all(&running, "7").await;

    match next(&mut member).await {
        Some(Message::Close(Some(frame))) => assert_eq!(u16::from(frame.code), 4001),
        other => panic!("expected a 4001 close frame, got {other:?}"),
    }
    running
        .app()
        .broadcast("orders.42", OrderShipped { order: 42 })
        .await
        .expect("broadcast");
    assert_eq!(
        next_json(&mut bystander).await,
        json!({"kind": "OrderShipped", "body": {"order": 42}, "topic": "orders.42"})
    );
    assert!(
        next(&mut member).await.is_none(),
        "the revoked connection must not receive the broadcast"
    );
    running.shutdown().await.expect("shutdown");
}

/// 单登录下 channels 连接也按 uid 绑定：同一用户的新连接顶掉旧连接，旧连接收到 1008，遵守 close code 的客户端不会重连回来再顶掉新连接。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn single_connection_closes_the_superseded_channels_connection_with_1008() {
    let config = crate::ephemeral::config()
        .with_override("presence.single_connection", true)
        .expect("override");
    let running = start_with(config).await;
    let bearer = token(&running, "7").await;
    let mut first = connect(&running, &bearer).await;
    subscribe(&mut first, "orders.42").await;

    let mut second = connect(&running, &bearer).await;
    subscribe(&mut second, "orders.42").await;

    match next(&mut first).await {
        Some(Message::Close(Some(frame))) => assert_eq!(u16::from(frame.code), 1008),
        other => panic!("expected a 1008 close frame, got {other:?}"),
    }
    running
        .app()
        .broadcast("orders.42", OrderShipped { order: 42 })
        .await
        .expect("broadcast");
    assert_eq!(next_json(&mut second).await["topic"], "orders.42");
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_envelope_names_the_topic_an_event_was_broadcast_to() {
    let running = start().await;
    let mut socket = connect(&running, &token(&running, "7").await).await;
    subscribe(&mut socket, "orders.42").await;
    subscribe(&mut socket, "orders.43").await;

    for order in [43, 42] {
        running
            .app()
            .broadcast(&format!("orders.{order}"), OrderShipped { order })
            .await
            .expect("broadcast");
        assert_eq!(
            next_json(&mut socket).await,
            json!({"kind": "OrderShipped", "body": {"order": order}, "topic": format!("orders.{order}")})
        );
    }
    running.shutdown().await.expect("shutdown");
}

/// 撤销之后没有任何广播：流不靠下一次事件的身份复查，而是被按 uid 的断开直接结束。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoking_every_credential_ends_an_idle_topic_stream_with_an_unauthorized_frame() {
    let running = start().await;
    let bearer = token(&running, "7").await;
    let mut response = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .get(format!("http://{}/orders", running.http_addr()))
        .bearer_auth(&bearer)
        .send()
        .await
        .expect("connect");
    assert_eq!(response.status(), 200);

    revoke_all(&running, "7").await;

    let text = tokio::time::timeout(EVENT_LIMIT, async {
        let mut text = String::new();
        while let Some(chunk) = response.chunk().await.expect("read chunk") {
            text.push_str(&String::from_utf8_lossy(&chunk));
        }
        text
    })
    .await
    .expect("the stream ends after the credentials are revoked");
    assert!(
        text.contains(&format!("event: {UNAUTHORIZED_EVENT}\n")),
        "{text}"
    );
    assert!(!text.contains("OrderShipped"), "{text}");
    running.shutdown().await.expect("shutdown");
}
