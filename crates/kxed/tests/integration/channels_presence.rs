//! presence channel 与 `Ws::join_with`：同一 uid 的多条连接只产生一次加入、全部关闭后一次离开，
//! 匿名订阅者只旁观，handler 用 `topic_presence` 读到带元数据的成员表。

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
const POLL: Duration = Duration::from_millis(10);

struct Active;

impl AuthSessionValidator for Active {
    async fn valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

async fn track(mut socket: Ws) -> Result<(), AppErr> {
    let subject = socket
        .identity()
        .expect("bearer identity")
        .subject()
        .to_owned();
    socket.bind(subject.as_str())?;
    socket.join_with(ROOM, &json!({ "name": subject }))?;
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
                get(|ctx: AppCtx| async move { ctx.local_topic_member_count(ROOM).to_string() }),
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

async fn next_json(socket: &mut Socket) -> Value {
    loop {
        let message = tokio::time::timeout(EVENT_LIMIT, socket.next())
            .await
            .expect("a frame in time")
            .expect("open socket")
            .expect("WebSocket read");
        match message {
            Message::Ping(_) | Message::Pong(_) => {}
            Message::Text(text) => return serde_json::from_str(text.as_str()).expect("JSON frame"),
            other => panic!("expected a text frame, got {other:?}"),
        }
    }
}

/// 订阅 presence topic，返回全量里的成员 id。自己登记产生的增量可能先于全量到达，全量已包含它，跳过。
async fn join(socket: &mut Socket) -> Vec<String> {
    let frame = json!({"type": "subscribe", "topic": ROOM}).to_string();
    socket
        .send(Message::Text(frame.into()))
        .await
        .expect("send");
    let mut state = next_json(socket).await;
    while state["type"] == "presence_joined" {
        state = next_json(socket).await;
    }
    assert_eq!(state["type"], "presence_state");
    assert_eq!(
        next_json(socket).await,
        json!({"type": "subscribed", "topic": ROOM})
    );
    state["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["id"].as_str().unwrap().to_owned())
        .collect()
}

fn change(kind: &str, id: &str) -> Value {
    json!({"type": kind, "topic": ROOM, "member": {"id": id, "info": {"name": id}}})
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
    assert_eq!(join(&mut first).await, ["11"]);
    assert_eq!(
        next_json(&mut observer).await,
        change("presence_joined", "11")
    );
    let mut second = connect(&running, "/ws", Some("11")).await;
    assert_eq!(join(&mut second).await, ["11"]);

    first.close(None).await.expect("close");
    settle(&running, 2).await;
    let mut bob = connect(&running, "/ws", Some("12")).await;
    assert_eq!(join(&mut bob).await, ["11", "12"]);
    assert_eq!(
        next_json(&mut observer).await,
        change("presence_joined", "12"),
        "the second connection and the first close change nothing"
    );

    second.close(None).await.expect("close");
    assert_eq!(
        next_json(&mut observer).await,
        change("presence_left", "11")
    );
    assert_eq!(next_json(&mut bob).await, change("presence_left", "11"));
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn join_with_tracks_a_member_that_topic_presence_reads_back() {
    let running = start().await;
    let mut observer = connect(&running, "/ws", None).await;
    join(&mut observer).await;

    let mut tracker = connect(&running, "/track", Some("13")).await;
    assert_eq!(
        next_json(&mut tracker).await,
        change("presence_joined", "13"),
        "a connection that joined the topic receives its own join"
    );
    let tracked = tokio::time::timeout(EVENT_LIMIT, tracker.next()).await;
    match tracked.expect("the tracked text in time") {
        Some(Ok(Message::Text(text))) => assert_eq!(text.as_str(), "tracked"),
        other => panic!("expected the tracked text, got {other:?}"),
    }
    assert_eq!(
        next_json(&mut observer).await,
        change("presence_joined", "13")
    );
    assert_eq!(get_text(&running, "/members").await, r#"13={"name":"13"}"#);

    tracker.close(None).await.expect("close");
    assert_eq!(
        next_json(&mut observer).await,
        change("presence_left", "13")
    );
    assert_eq!(get_text(&running, "/members").await, "");
    running.shutdown().await.expect("shutdown");
}
