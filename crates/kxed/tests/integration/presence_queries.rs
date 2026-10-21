//! handler 侧的在线查询读同一张 Presence 表：bind 与 join 之后可见，连接离开后归零，停机后按无人在线返回。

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

    let mut client = tokio::net::TcpStream::connect(running.tcp_addr("main").unwrap())
        .await
        .expect("connect");
    let mut length = [0_u8; 4];
    client.read_exact(&mut length).await.expect("ready frame");
    let mut body = vec![0_u8; u32::from_le_bytes(length) as usize];
    client.read_exact(&mut body).await.expect("ready body");
    assert!(app.is_online(&user) && app.is_online_local(&user));
    let name = std::str::from_utf8(USER).expect("utf-8 uid");
    assert!(app.is_online(name) && app.is_online(name.to_owned()));
    assert!(app.is_online_local(name));
    assert_eq!(app.online_count(), 1);
    assert_eq!(app.online_count_local(), 1);
    assert_eq!(app.topic_member_count_local(ROOM), 1);
    assert_eq!(app.topic_member_count_local("another-room"), 0);

    client.shutdown().await.expect("shutdown client");
    drop(client);
    until(|| !app.is_online(&user) && app.topic_member_count_local(ROOM) == 0).await;
    assert_eq!(app.online_count(), 0);
    assert_eq!(app.online_count_local(), 0);

    running.shutdown().await.expect("shutdown");
    assert!(!app.is_online(&user));
    assert_eq!(app.online_count(), 0);
    assert_eq!(app.online_count_local(), 0);
}
