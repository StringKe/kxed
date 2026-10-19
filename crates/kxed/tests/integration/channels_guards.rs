//! 两个 guard 下的同名 subject 是两个人：框架按 `Identity::uid` 登记 channels 连接，
//! 推送、频道规则与撤销断连都只作用于各自 guard 的那一个。

use futures_util::{SinkExt, StreamExt};
use kxed::app::Running;
use kxed::identity::GuardName;
use kxed::net::{channels, Uid};
use kxed::plugins::auth::{
    AuthError, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator,
    LoginOptions, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

#[event]
pub struct GuardOrderShipped {
    pub order: u64,
}

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

fn guard(name: &str) -> GuardName {
    GuardName::new(name).unwrap()
}

async fn start() -> Running {
    let staff = AuthGuard::new("staff")
        .unwrap()
        .with_store(MemoryAuthStore::new(16).unwrap(), Active);
    let config = crate::ephemeral::config()
        .with_override(
            "auth.guard_paths",
            json!([{ "prefix": "/staff", "guard": "staff" }]),
        )
        .expect("override");
    App::new()
        .config(config)
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(16).unwrap(), Active)
                .guard(staff),
        )
        .channel("news", |_, _| async { Ok(true) })
        .channel(
            "orders.{id}",
            |ctx: ChannelCtx, params: ChannelParams| async move {
                let id: i64 = params.get("id")?;
                let identity = ctx.require_identity().await?;
                Ok(identity.guard() == "user" && identity.subject() == id.to_string())
            },
        )
        .ws("/ws", channels())
        .ws("/staff/ws", channels())
        .start()
        .await
        .expect("start")
}

async fn token(running: &Running, guard: &str, subject: &str) -> String {
    let guards = running.require_state::<AuthGuards>().unwrap();
    let issued = guards
        .get(guard)
        .expect("declared guard")
        .issue_token(AuthPrincipal::new(subject), LoginOptions::default())
        .await
        .unwrap();
    issued.token.expose_secret().to_owned()
}

async fn connect(running: &Running, path: &str, bearer: &str) -> Socket {
    let mut request = format!("ws://{}{path}", running.http_addr())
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

async fn subscribe(socket: &mut Socket, topic: &str) -> Value {
    let frame = json!({"type": "subscribe", "topic": topic}).to_string();
    socket
        .send(Message::Text(frame.into()))
        .await
        .expect("send");
    next_json(socket).await
}

/// 订阅回执到达时连接已经登记了 uid，之后的推送不会落在登记之前。
async fn signed_in(running: &Running, path: &str, guard: &str) -> Socket {
    let mut socket = connect(running, path, &token(running, guard, "7").await).await;
    assert_eq!(subscribe(&mut socket, "news").await["type"], "subscribed");
    socket
}

async fn push(running: &Running, guard_name: &str, order: u64) -> bool {
    running
        .app()
        .push(Uid::of(guard(guard_name), "7"), GuardOrderShipped { order })
        .await
        .expect("push")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_push_to_one_guards_subject_skips_the_same_subject_under_another_guard() {
    let running = start().await;
    let mut user = signed_in(&running, "/ws", "user").await;
    let mut staff = signed_in(&running, "/staff/ws", "staff").await;

    assert!(push(&running, "user", 1).await);
    assert!(push(&running, "staff", 2).await);
    assert_eq!(next_json(&mut user).await["body"], json!({"order": 1}));
    assert_eq!(
        next_json(&mut staff).await["body"],
        json!({"order": 2}),
        "the staff connection never sees the push addressed to user:7"
    );
    let bare = running
        .app()
        .push(Uid::from("7"), GuardOrderShipped { order: 3 })
        .await
        .expect("push");
    assert!(!bare, "no connection is bound to the bare subject");
    let misspelled = running
        .app()
        .push(Uid::of("User", "7"), GuardOrderShipped { order: 5 })
        .await;
    assert_eq!(
        misspelled,
        Err(kxed::presence::PushError::InvalidGuard),
        "a misspelled guard name is an error, not an offline user"
    );
    assert_eq!(
        running
            .app()
            .disconnect_user(Uid::of("User", "7"), CloseReason::Unauthorized),
        Err(kxed::presence::PushError::InvalidGuard),
        "disconnecting under a misspelled guard closes nothing and says why"
    );
    assert!(!running.app().is_online(Uid::of("User", "7")));
    assert!(running.app().is_online(Uid::of(guard("user"), "7")));
    assert!(push(&running, "user", 6).await, "user:7 is still connected");
    assert_eq!(next_json(&mut user).await["body"], json!({"order": 6}));
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_channel_rule_that_checks_the_guard_keeps_the_other_guards_subject_out() {
    let running = start().await;
    let mut user = signed_in(&running, "/ws", "user").await;
    let mut staff = signed_in(&running, "/staff/ws", "staff").await;

    assert_eq!(
        subscribe(&mut staff, "orders.7").await,
        json!({"type": "denied", "topic": "orders.7", "status": 403, "error": "channel_denied"})
    );
    assert_eq!(
        subscribe(&mut user, "orders.7").await,
        json!({"type": "subscribed", "topic": "orders.7"})
    );
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoking_one_guards_subject_closes_only_that_guards_connection() {
    let running = start().await;
    let mut user = signed_in(&running, "/ws", "user").await;
    let mut staff = signed_in(&running, "/staff/ws", "staff").await;

    let guards = running.require_state::<AuthGuards>().unwrap();
    let sessions = guards.get("staff").expect("staff guard").clone();
    sessions.revoke("7", RevokeScope::All).await.unwrap();

    match next(&mut staff).await {
        Some(Message::Close(Some(frame))) => assert_eq!(u16::from(frame.code), 4001),
        other => panic!("expected a 4001 close frame, got {other:?}"),
    }
    assert!(push(&running, "user", 4).await, "user:7 stays connected");
    assert_eq!(next_json(&mut user).await["body"], json!({"order": 4}));
    running.shutdown().await.expect("shutdown");
}
