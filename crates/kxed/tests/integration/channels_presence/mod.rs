//! presence channel 与 `Ws::join_with`：同一 uid 的多条连接只产生一次加入、全部关闭后一次离开，
//! 匿名订阅者只旁观，handler 用 `topic_presence` 读到带元数据的成员表。

mod resync;

use futures_util::{SinkExt, StreamExt};
use kxed::app::Running;
use kxed::net::channels;
use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, StoredAuthSession,
};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use std::time::Duration;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const ROOM: &str = "presence.room";
/// 只有旁观连接订阅的普通 topic，用来填满它的发送队列。
const FILLER: &str = "filler";
const POLL: Duration = Duration::from_millis(10);

struct Active;

impl AuthSessionValidator for Active {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

async fn track(mut socket: Ws) -> Result<(), AppErr> {
    let identity = socket.identity().expect("bearer identity");
    socket.bind(identity.uid())?;
    socket.join_with(ROOM, &json!({ "name": identity.subject() }))?;
    socket.send_text("tracked")?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn start() -> Running {
    App::new()
        .config(
            crate::ephemeral::config()
                .with_override("auth.anonymous_paths", json!(["/ws", "/members", "/local"]))
                .expect("override"),
        )
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), Active))
        .channel("presence.{name}", |_, _| async { Ok(true) })
        .channel(FILLER, |_, _| async { Ok(true) })
        .presence_info(|ctx: ChannelCtx| async move {
            let identity = ctx.require_identity().await?;
            Ok(json!({ "name": identity.subject() }))
        })
        .ws("/ws", channels())
        .ws("/track", track)
        .routes(|router| {
            router.route(
                "/members",
                get(|ctx: AppCtx| async move {
                    let presence = ctx.topic_presence(ROOM, 16)?;
                    let members: Vec<String> = presence
                        .members
                        .iter()
                        .map(|member| {
                            format!(
                                "{}={}",
                                String::from_utf8_lossy(&member.uid.0),
                                String::from_utf8_lossy(&member.meta)
                            )
                        })
                        .collect();
                    Ok::<_, AppErr>(members.join(";"))
                }),
            );
            router.route(
                "/local",
                get(
                    |ctx: AppCtx| async move { ctx.topic_connection_count_local(ROOM).to_string() },
                ),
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

async fn connect(running: &Running, path: &str, subject: Option<&str>) -> Socket {
    let mut request = format!("ws://{}{path}", running.http_addr())
        .into_client_request()
        .unwrap();
    if let Some(subject) = subject {
        let value = format!("Bearer {}", token(running, subject).await)
            .parse()
            .unwrap();
        request.headers_mut().insert("authorization", value);
    }
    let (socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("WebSocket upgrade");
    socket
}

async fn next_text(socket: &mut Socket) -> String {
    loop {
        let message = tokio::time::timeout(EVENT_LIMIT, socket.next())
            .await
            .expect("a frame in time")
            .expect("open socket")
            .expect("WebSocket read");
        match message {
            Message::Ping(_) | Message::Pong(_) => {}
            Message::Text(text) => return text.as_str().to_owned(),
            other => panic!("expected a text frame, got {other:?}"),
        }
    }
}

async fn next_json(socket: &mut Socket) -> Value {
    serde_json::from_str(&next_text(socket).await).expect("JSON frame")
}

/// 订阅 presence topic，返回全量里的成员 id。自己登记产生的 diff 在跟踪锁外投递，可能落在 `subscribed` 前的任何位置，
/// 全量已包含它，跳过；落在 `subscribed` 之后的由 `next_json_except` 跳过。
async fn join(socket: &mut Socket) -> Vec<String> {
    join_topic(socket, ROOM).await
}

async fn join_topic(socket: &mut Socket, topic: &str) -> Vec<String> {
    let frame = json!({"type": "subscribe", "topic": topic}).to_string();
    socket
        .send(Message::Text(frame.into()))
        .await
        .expect("send");
    let mut state = None;
    loop {
        let frame = next_json(socket).await;
        match frame["type"].as_str() {
            Some("presence_diff") => {}
            Some("presence_state") => state = Some(frame),
            _ => {
                assert_eq!(frame, json!({"type": "subscribed", "topic": topic}));
                break;
            }
        }
    }
    state.expect("presence_state before subscribed")["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["id"].as_str().unwrap().to_owned())
        .collect()
}

async fn next_json_except(socket: &mut Socket, own: &Value) -> Value {
    loop {
        let frame = next_json(socket).await;
        if frame != *own {
            return frame;
        }
    }
}

/// 成员 id 是 `Identity::uid`，即默认 guard `user` 加 subject；元数据里的 name 是 subject。
fn change(kind: &str, subject: &str) -> Value {
    change_in(ROOM, kind, subject)
}

fn change_in(topic: &str, kind: &str, subject: &str) -> Value {
    let member = json!([{"id": format!("user:{subject}"), "info": {"name": subject}}]);
    let (joins, leaves) = match kind {
        "joined" => (member, json!([])),
        _ => (json!([]), member),
    };
    json!({"type": "presence_diff", "topic": topic, "joins": joins, "leaves": leaves})
}

async fn get_text(running: &Running, path: &str) -> String {
    let url = format!("http://{}{path}", running.http_addr());
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    client
        .get(url)
        .send()
        .await
        .expect("get")
        .text()
        .await
        .expect("body")
}

/// 连接关闭由服务端异步清理，等本进程 topic 成员数降到 `count` 后再继续。
async fn settle(running: &Running, count: usize) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while get_text(running, "/local").await != count.to_string() {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("the closed connection leaves the topic");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_uid_on_two_connections_joins_once_and_leaves_once() {
    let running = start().await;
    let mut observer = connect(&running, "/ws", None).await;
    assert!(
        join(&mut observer).await.is_empty(),
        "anonymous subscribers are not tracked"
    );

    let mut first = connect(&running, "/ws", Some("11")).await;
    assert_eq!(join(&mut first).await, ["user:11"]);
    assert_eq!(next_json(&mut observer).await, change("joined", "11"));
    let mut second = connect(&running, "/ws", Some("11")).await;
    assert_eq!(join(&mut second).await, ["user:11"]);

    first.close(None).await.expect("close");
    settle(&running, 2).await;
    let mut bob = connect(&running, "/ws", Some("12")).await;
    assert_eq!(join(&mut bob).await, ["user:11", "user:12"]);
    assert_eq!(
        next_json(&mut observer).await,
        change("joined", "12"),
        "the second connection and the first close change nothing"
    );

    second.close(None).await.expect("close");
    assert_eq!(next_json(&mut observer).await, change("left", "11"));
    assert_eq!(
        next_json_except(&mut bob, &change("joined", "12")).await,
        change("left", "11")
    );
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn join_with_tracks_a_member_that_topic_presence_reads_back() {
    let running = start().await;
    let mut observer = connect(&running, "/ws", None).await;
    join(&mut observer).await;

    // 自己的加入 diff 在跟踪锁外投递，与 handler 随后发出的 tracked 先后不定。
    let mut tracker = connect(&running, "/track", Some("13")).await;
    let mut seen = [next_text(&mut tracker).await, next_text(&mut tracker).await];
    if seen[1] == "tracked" {
        seen.swap(0, 1);
    }
    assert_eq!(seen[0], "tracked");
    let own: Value = serde_json::from_str(&seen[1]).expect("JSON frame");
    assert_eq!(
        own,
        change("joined", "13"),
        "a connection that joined the topic receives its own join"
    );
    assert_eq!(next_json(&mut observer).await, change("joined", "13"));
    assert_eq!(
        get_text(&running, "/members").await,
        r#"user:13={"name":"13"}"#
    );

    tracker.close(None).await.expect("close");
    assert_eq!(next_json(&mut observer).await, change("left", "13"));
    assert_eq!(get_text(&running, "/members").await, "");
    running.shutdown().await.expect("shutdown");
}
