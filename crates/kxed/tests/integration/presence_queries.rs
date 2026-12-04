//! handler 侧的在线查询读同一张 Presence 表：bind 与 join 之后可见，连接离开后归零，停机后按无人在线返回；
//! topic 连接数按连接计，同一 uid 的两条连接计 2。

use futures_util::StreamExt;
use kxed::app::Running;
use kxed::net::{CloseReason, Tcp, TcpService, Uid, Ws, WsFrame};
use kxed::prelude::*;
use kxed::presence::TopicMembersError;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;

const USER: &[u8] = b"presence-query-user";
const ROOM: &str = "presence-query-room";

async fn tcp(mut socket: Tcp) -> Result<(), AppErr> {
    socket.bind(Uid(Bytes::from_static(USER)))?;
    socket.join(ROOM)?;
    socket.send_bytes(Bytes::from_static(b"ready"))?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn until(mut done: impl FnMut() -> bool) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("presence query converges");
}

/// 连上并读到 handler 的 ready 帧，此时 bind 与 join 都已完成。
async fn connect(running: &Running) -> tokio::net::TcpStream {
    let mut client = tokio::net::TcpStream::connect(running.tcp_addr("main").unwrap())
        .await
        .expect("connect");
    let mut length = [0_u8; 4];
    client.read_exact(&mut length).await.expect("ready frame");
    let mut body = vec![0_u8; u32::from_le_bytes(length) as usize];
    client.read_exact(&mut body).await.expect("ready body");
    client
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn online_queries_follow_bind_join_and_disconnect() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp("main", TcpService::new(tcp))
        .start()
        .await
        .expect("start");
    let app = running.app().clone();
    let user = Uid(Bytes::from_static(USER));
    assert!(!app.is_online(&user));
    assert_eq!(app.online_count(), 0);
    assert_eq!(app.online_count_local(), 0);

    let client = connect(&running).await;
    assert!(app.is_online(&user) && app.is_online_local(&user));
    let name = std::str::from_utf8(USER).expect("utf-8 uid");
    assert!(app.is_online(name) && app.is_online(name.to_owned()));
    assert!(app.is_online_local(name));
    assert_eq!(app.online_count(), 1);
    assert_eq!(app.online_count_local(), 1);
    assert_eq!(app.topic_connection_count_local(ROOM), 1);
    assert!(app.has_topic_subscribers_local(ROOM));
    assert_eq!(app.topic_connection_count_local("another-room"), 0);
    assert!(!app.has_topic_subscribers_local("another-room"));

    // 同一 uid 的第二条连接：连接数是 2，在线 uid 与 topic 成员仍是 1。
    let second = connect(&running).await;
    assert_eq!(app.topic_connection_count_local(ROOM), 2);
    assert!(app.has_topic_subscribers_local(ROOM));
    assert_eq!(app.online_count_local(), 1);
    let members = app.topic_members(ROOM, 16).await.expect("member query");
    assert_eq!(members.uids, std::slice::from_ref(&user));

    for mut client in [client, second] {
        client.shutdown().await.expect("shutdown client");
    }
    until(|| !app.is_online(&user) && app.topic_connection_count_local(ROOM) == 0).await;
    assert!(!app.has_topic_subscribers_local(ROOM));
    assert_eq!(app.online_count(), 0);
    assert_eq!(app.online_count_local(), 0);

    running.shutdown().await.expect("shutdown");
    assert!(!app.is_online(&user));
    assert!(!app.has_topic_subscribers_local(ROOM));
    assert_eq!(app.online_count(), 0);
    assert_eq!(app.online_count_local(), 0);
}

async fn ws_presence_room(mut socket: Ws) -> Result<(), AppErr> {
    let Some(WsFrame::Text(uid)) = socket.recv().await? else {
        return Ok(());
    };
    socket.bind(Uid::from(uid.as_str()))?;
    socket.join_with(ROOM, &serde_json::json!({"role": "viewer"}))?;
    socket.send_text("joined")?;
    while let Some(frame) = socket.recv().await? {
        if matches!(frame, WsFrame::Text(ref text) if text.as_str() == "leave") {
            socket.leave(ROOM)?;
            socket.send_text("left")?;
        }
    }
    Ok(())
}

async fn connect_ws(
    addr: std::net::SocketAddr,
    path: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let (socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}{path}"))
        .await
        .expect("ws connect");
    socket
}

async fn read_close_frame(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> tokio_tungstenite::tungstenite::protocol::CloseFrame {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Close(Some(frame)))) => return frame,
                Some(Ok(_)) => continue,
                other => panic!("expected close frame, got {other:?}"),
            }
        }
    })
    .await
    .expect("close frame in time")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn presence_helpers_track_join_with_leave_and_server_subscriptions() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .ws("/ws", ws_presence_room)
        .start()
        .await
        .expect("start");
    let app = running.app().clone();
    let addr = running.http_addr();

    assert!(!app.has_topic_subscribers_local(ROOM));
    assert!(!app.has_topic_presence(ROOM).unwrap());
    assert_eq!(app.topic_presence_count(ROOM).unwrap(), 0);
    assert_eq!(
        app.has_topic_presence(""),
        Err(TopicMembersError::InvalidTopic)
    );
    assert_eq!(
        app.topic_presence_count(""),
        Err(TopicMembersError::InvalidTopic)
    );

    // 服务端 TopicSubscription 也计入本进程订阅者判定，不计入 topic_presence 成员。
    let sub = app.subscribe_topic("server-only").expect("subscribe");
    assert!(app.has_topic_subscribers_local("server-only"));
    assert!(!app.has_topic_presence("server-only").unwrap());
    drop(sub);
    until(|| !app.has_topic_subscribers_local("server-only")).await;

    let mut alice_one = connect_ws(addr, "/ws").await;
    futures_util::SinkExt::send(&mut alice_one, Message::Text("alice".into()))
        .await
        .unwrap();
    assert_eq!(
        alice_one.next().await.unwrap().unwrap(),
        Message::Text("joined".into())
    );
    assert!(app.has_topic_subscribers_local(ROOM));
    assert!(app.has_topic_presence(ROOM).unwrap());
    assert_eq!(app.topic_presence_count(ROOM).unwrap(), 1);

    // 同一用户第二条连接：本机连接数为 2，去重 presence 人数仍为 1。
    let mut alice_two = connect_ws(addr, "/ws").await;
    futures_util::SinkExt::send(&mut alice_two, Message::Text("alice".into()))
        .await
        .unwrap();
    assert_eq!(
        alice_two.next().await.unwrap().unwrap(),
        Message::Text("joined".into())
    );
    assert_eq!(app.topic_connection_count_local(ROOM), 2);
    assert_eq!(app.topic_presence_count(ROOM).unwrap(), 1);

    // 第二名不同用户加入：去重人数变为 2。
    let mut bob = connect_ws(addr, "/ws").await;
    futures_util::SinkExt::send(&mut bob, Message::Text("bob".into()))
        .await
        .unwrap();
    assert_eq!(
        bob.next().await.unwrap().unwrap(),
        Message::Text("joined".into())
    );
    assert_eq!(app.topic_presence_count(ROOM).unwrap(), 2);

    // bob 主动 leave 后去重人数降回 1；alice 两条连接都 leave 后归零。
    futures_util::SinkExt::send(&mut bob, Message::Text("leave".into()))
        .await
        .unwrap();
    assert_eq!(
        bob.next().await.unwrap().unwrap(),
        Message::Text("left".into())
    );
    assert_eq!(app.topic_presence_count(ROOM).unwrap(), 1);
    assert!(app.has_topic_presence(ROOM).unwrap());

    for socket in [&mut alice_one, &mut alice_two] {
        futures_util::SinkExt::send(socket, Message::Text("leave".into()))
            .await
            .unwrap();
        assert_eq!(
            socket.next().await.unwrap().unwrap(),
            Message::Text("left".into())
        );
    }
    assert!(!app.has_topic_subscribers_local(ROOM));
    assert!(!app.has_topic_presence(ROOM).unwrap());
    assert_eq!(app.topic_presence_count(ROOM).unwrap(), 0);

    running.shutdown().await.expect("shutdown");
    assert!(!app.has_topic_presence(ROOM).unwrap());
    assert_eq!(app.topic_presence_count(ROOM).unwrap(), 0);
}

async fn ws_bind_only(mut socket: Ws) -> Result<(), AppErr> {
    let Some(WsFrame::Text(uid)) = socket.recv().await? else {
        return Ok(());
    };
    socket.bind(Uid::from(uid.as_str()))?;
    socket.send_text("bound")?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn single_connection_and_disconnect_replaced_send_session_replaced_close_frame() {
    let config = crate::ephemeral::config()
        .with_override("presence.single_connection", true)
        .expect("single_connection override");
    let running = App::new()
        .config(config)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .ws("/ws", ws_bind_only)
        .start()
        .await
        .expect("start");
    let app = running.app().clone();
    let addr = running.http_addr();

    let mut first = connect_ws(addr, "/ws").await;
    futures_util::SinkExt::send(&mut first, Message::Text("user:42".into()))
        .await
        .unwrap();
    assert_eq!(
        first.next().await.unwrap().unwrap(),
        Message::Text("bound".into())
    );

    // 第二条连接绑定同一 uid，触发 single_connection 顶号：旧连接收到 4002 session_replaced。
    let mut second = connect_ws(addr, "/ws").await;
    futures_util::SinkExt::send(&mut second, Message::Text("user:42".into()))
        .await
        .unwrap();
    assert_eq!(
        second.next().await.unwrap().unwrap(),
        Message::Text("bound".into())
    );
    let preempted_frame = read_close_frame(&mut first).await;
    assert_eq!(u16::from(preempted_frame.code), 4002);
    assert_eq!(preempted_frame.reason.as_str(), "session_replaced");

    // 主动调用 disconnect_user(..., CloseReason::Replaced) 同样发送 4002 session_replaced。
    let closed = app
        .disconnect_user("user:42", CloseReason::Replaced)
        .expect("disconnect replaced");
    assert_eq!(closed, 1);
    let manual_frame = read_close_frame(&mut second).await;
    assert_eq!(u16::from(manual_frame.code), 4002);
    assert_eq!(manual_frame.reason.as_str(), "session_replaced");

    running.shutdown().await.expect("shutdown");
}
