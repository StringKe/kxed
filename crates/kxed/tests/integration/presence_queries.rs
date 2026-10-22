//! handler 侧的在线查询读同一张 Presence 表：bind 与 join 之后可见，连接离开后归零，停机后按无人在线返回；
//! topic 连接数按连接计，同一 uid 的两条连接计 2。

use kxed::app::Running;
use kxed::net::{Tcp, TcpService, Uid};
use kxed::prelude::*;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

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
    assert_eq!(app.topic_connection_count_local("another-room"), 0);

    // 同一 uid 的第二条连接：连接数是 2，在线 uid 与 topic 成员仍是 1。
    let second = connect(&running).await;
    assert_eq!(app.topic_connection_count_local(ROOM), 2);
    assert_eq!(app.online_count_local(), 1);
    let members = app.topic_members(ROOM, 16).await.expect("member query");
    assert_eq!(members.uids, std::slice::from_ref(&user));

    for mut client in [client, second] {
        client.shutdown().await.expect("shutdown client");
    }
    until(|| !app.is_online(&user) && app.topic_connection_count_local(ROOM) == 0).await;
    assert_eq!(app.online_count(), 0);
    assert_eq!(app.online_count_local(), 0);

    running.shutdown().await.expect("shutdown");
    assert!(!app.is_online(&user));
    assert_eq!(app.online_count(), 0);
    assert_eq!(app.online_count_local(), 0);
}
