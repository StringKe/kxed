//! 客户端订阅协议、频道规则、广播排除发送者与按 uid 强制断开，全部经真实 WebSocket 连接验证。

use futures_util::{SinkExt, StreamExt};
use kxed::app::Running;
use kxed::net::{channels, CloseReason};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

#[event]
pub struct ChatLine {
    pub text: String,
}

async fn chat(mut socket: Ws) -> Result<(), AppErr> {
    socket.subscribe("room").await?;
    socket.send_text_wait("joined").await?;
    while let Some(frame) = socket.recv().await? {
        if let WsFrame::Text(text) = frame {
            let line = ChatLine {
                text: text.as_str().to_owned(),
            };
            socket
                .broadcast("room", line)
                .except(socket.connection_id())
                .await?;
        }
    }
    Ok(())
}

/// 第一帧是要绑定的 uid，之后只回显、不做任何身份检查：撤销后只有强制断开能关掉它。
async fn bound(mut socket: Ws) -> Result<(), AppErr> {
    let Some(WsFrame::Text(uid)) = socket.recv().await? else {
        return Ok(());
    };
    socket.bind(uid.as_str())?;
    socket.send_text_wait("bound").await?;
    while let Some(frame) = socket.recv().await? {
        if let WsFrame::Text(text) = frame {
            socket.send_text_wait(text).await?;
        }
    }
    Ok(())
}

fn app() -> App {
    App::new()
        .config(crate::ephemeral::config())
        .channel("news", |_, _| async { Ok(true) })
        .channel("room", |_, _| async { Ok(true) })
        .channel("bulk.{n}", |_, _| async { Ok(true) })
        .channel("orders.{id}", |_, params: ChannelParams| async move {
            Ok(params.get::<i64>("id")? == 42)
        })
        .channel("reports.{day}", |_, _| async {
            Err(AppErr::internal("report store is down"))
        })
        .ws("/ws", channels())
        .routes(|router| {
            router.ws("/chat", chat);
            router.ws("/bound", bound);
        })
}

async fn connect(running: &Running, path: &str) -> Socket {
    let (socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{}{path}", running.http_addr()))
            .await
            .expect("WebSocket connect");
    socket
}

async fn next(socket: &mut Socket) -> Message {
    loop {
        let message = tokio::time::timeout(EVENT_LIMIT, socket.next())
            .await
            .expect("a frame in time")
            .expect("the socket stays open")
            .expect("WebSocket read");
        if !matches!(message, Message::Ping(_) | Message::Pong(_)) {
            return message;
        }
    }
}

async fn next_text(socket: &mut Socket) -> String {
    match next(socket).await {
        Message::Text(text) => text.as_str().to_owned(),
        other => panic!("expected a text frame, got {other:?}"),
    }
}

async fn say(socket: &mut Socket, text: &str) {
    socket
        .send(Message::Text(text.to_owned().into()))
        .await
        .expect("send");
}

async fn next_json(socket: &mut Socket) -> Value {
    serde_json::from_str(&next_text(socket).await).expect("JSON frame")
}

async fn request(socket: &mut Socket, frame: Value) -> Value {
    say(socket, &frame.to_string()).await;
    next_json(socket).await
}

async fn bind(running: &Running, uid: &str) -> Socket {
    let mut socket = connect(running, "/bound").await;
    say(&mut socket, uid).await;
    assert_eq!(next_text(&mut socket).await, "bound");
    socket
}

fn subscribe(topic: &str) -> Value {
    json!({"type": "subscribe", "topic": topic})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn subscriptions_follow_the_channel_rules() {
    let running = app().start().await.expect("start");
    let mut socket = connect(&running, "/ws").await;

    let allowed = json!({"type": "subscribed", "topic": "orders.42"});
    assert_eq!(request(&mut socket, subscribe("orders.42")).await, allowed);
    let denied =
        json!({"type": "denied", "topic": "orders.7", "status": 403, "error": "channel_denied"});
    assert_eq!(request(&mut socket, subscribe("orders.7")).await, denied);
    let unmatched =
        json!({"type": "denied", "topic": "invoices.1", "status": 403, "error": "channel_denied"});
    assert_eq!(
        request(&mut socket, subscribe("invoices.1")).await,
        unmatched
    );
    let failing = json!({"type": "denied", "topic": "reports.monday", "status": 503, "error": "channel_unavailable"});
    assert_eq!(
        request(&mut socket, subscribe("reports.monday")).await,
        failing
    );
    let resumed = request(
        &mut socket,
        json!({"type": "subscribe", "topic": "news", "resume": true}),
    )
    .await;
    assert_eq!(
        resumed,
        json!({"type": "resumed", "topic": "news", "lagged": true})
    );
    let malformed = request(&mut socket, json!({"type": "publish"})).await;
    assert_eq!(malformed, json!({"type": "error", "error": "bad_frame"}));

    for topic in ["orders.7", "orders.42"] {
        let line = ChatLine {
            text: topic.to_owned(),
        };
        running.app().broadcast(topic, line).await.ok();
    }
    let delivered = next_json(&mut socket).await;
    assert_eq!(
        delivered,
        json!({"kind": "ChatLine", "body": {"text": "orders.42"}, "topic": "orders.42"})
    );
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_connection_beyond_its_topic_limit_is_denied() {
    let running = app().start().await.expect("start");
    let mut socket = connect(&running, "/ws").await;
    let mut last = Value::Null;
    for n in 0..=256 {
        last = request(&mut socket, subscribe(&format!("bulk.{n}"))).await;
    }
    assert_eq!(
        last,
        json!({"type": "denied", "topic": "bulk.256", "status": 429, "error": "topic_limit_exceeded"})
    );
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_broadcast_except_the_sender_reaches_only_the_others() {
    let running = app().start().await.expect("start");
    let mut sockets = Vec::new();
    for _ in 0..3 {
        let mut socket = connect(&running, "/chat").await;
        assert_eq!(next_text(&mut socket).await, "joined");
        sockets.push(socket);
    }
    let said = |text: &str| json!({"kind": "ChatLine", "body": {"text": text}, "topic": "room"});

    say(&mut sockets[0], "first").await;
    for socket in &mut sockets[1..] {
        assert_eq!(next_json(socket).await, said("first"));
    }
    // 发送者若收到了自己的 first，它读到的第一帧就不会是 second。
    say(&mut sockets[1], "second").await;
    assert_eq!(next_json(&mut sockets[0]).await, said("second"));
    assert_eq!(next_json(&mut sockets[2]).await, said("second"));
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disconnecting_a_user_closes_its_connections_with_the_reason_code() {
    let running = app().start().await.expect("start");
    let mut phone = bind(&running, "alice").await;
    let mut laptop = bind(&running, "alice").await;
    let mut bystander = bind(&running, "bob").await;

    let closed = running
        .app()
        .disconnect_user("alice", CloseReason::Unauthorized)
        .expect("disconnect");
    assert_eq!(closed, 2);
    for socket in [&mut phone, &mut laptop] {
        match next(socket).await {
            Message::Close(Some(frame)) => assert_eq!(u16::from(frame.code), 4001),
            other => panic!("expected a 4001 close frame, got {other:?}"),
        }
    }
    say(&mut bystander, "still here").await;
    assert_eq!(next_text(&mut bystander).await, "still here");
    running.shutdown().await.expect("shutdown");
}
