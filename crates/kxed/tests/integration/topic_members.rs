//! 集群级 topic 成员查询经 facade 接线：handler 的 `topic_members` 合并本进程与对端的成员，对端发来的成员查询由 App 的 mailbox 路由作答。进程内只能起一个 `App`，对端用真实 Fabric 节点。

use bytes::Bytes;
use kxed::app::Running;
use kxed::net::{Tcp, TcpService, Uid};
use kxed::prelude::*;
use kxed::presence::TopicMembersError;
use kxed_runtime::fabric::{
    AskHandlerError, Dest, Envelope, FabricHandle, FabricSettings, MailboxHandler, NodeId,
    ProcessCapabilities, KIND_PRESENCE_SYNC,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const ROOM: &str = "topic-members-room";
/// 匿名连接数超过成员查询每批的候选数，一次查询要分多批持锁取候选。
const ANONYMOUS: usize = 160;

type Reply = Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;

/// 对端本机有 bob 与 carol 两个成员；应答是 postcard 编码的 `{uids, truncated: false}`。
struct MemberPeer;

impl MailboxHandler for MemberPeer {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, envelope: Envelope) -> Reply {
        let reply = if envelope.kind == KIND_PRESENCE_SYNC {
            Ok(Bytes::from_static(b"\x02\x03bob\x05carol\x00"))
        } else {
            Err(AskHandlerError::Handler(Bytes::from_static(b"no route")))
        };
        Box::pin(async move { reply })
    }
}

async fn boot_peer() -> FabricHandle {
    let addr = "127.0.0.1:0".parse().unwrap();
    let config = FabricSettings {
        node_id: NodeId(0x70C1),
        generation: 1,
        cluster_id: crate::support::cluster_id(),
        capabilities: ProcessCapabilities::PUBLIC_CONNECTIONS,
        cluster_bind: addr,
        gossip_bind: addr,
        cluster_advertise: addr,
        gossip_advertise: addr,
        seeds: vec![],
        placement_quorum: 1,
        retire_timeout: Duration::from_secs(3),
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
        ..FabricSettings::standalone_default()
    };
    FabricHandle::boot(config, Arc::new(MemberPeer))
        .await
        .expect("peer boot")
}

async fn member(mut socket: Tcp) -> Result<(), AppErr> {
    let Some(uid) = socket.recv().await? else {
        return Ok(());
    };
    if !uid.is_empty() {
        socket.bind(Uid(uid))?;
    }
    socket.join(ROOM)?;
    socket.send_bytes(Bytes::from_static(b"ready"))?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

fn app_config(seed: String) -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("fabric.cluster.id", crate::support::cluster_id())
        .and_then(|loader| loader.with_override("fabric.cluster.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("fabric.seeds", [seed]))
        .and_then(|loader| loader.with_override("fabric.placement.quorum", 2))
        .and_then(|loader| loader.with_override("fabric.allow_process_local", ["task_storage"]))
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .expect("app config")
}

async fn join_as(running: &Running, uid: &'static [u8]) -> tokio::net::TcpStream {
    let mut client = tokio::net::TcpStream::connect(running.tcp_addr("main").unwrap())
        .await
        .expect("connect");
    let mut frame = (uid.len() as u32).to_le_bytes().to_vec();
    frame.extend_from_slice(uid);
    client.write_all(&frame).await.expect("send uid");
    let mut length = [0_u8; 4];
    client.read_exact(&mut length).await.expect("ready frame");
    let mut body = vec![0_u8; u32::from_le_bytes(length) as usize];
    client.read_exact(&mut body).await.expect("ready body");
    client
}

/// handler 查到本进程与对端的去重全集，limit 截断时标记 truncated；对端问 App 时拿到 App 本机的成员。
/// topic 里另有大量没有绑定 uid 的连接，它们不计入成员，也不让查询漏掉已登录用户。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn topic_members_merge_this_process_and_every_live_peer() {
    let peer = boot_peer().await;
    let seed = peer.gossip_advertise().expect("gossip bound").to_string();
    let running = App::new()
        .config(app_config(seed))
        .tcp("main", TcpService::new(member))
        .start()
        .await
        .expect("start app");
    let mut anonymous = Vec::with_capacity(ANONYMOUS);
    for _ in 0..ANONYMOUS {
        anonymous.push(join_as(&running, b"").await);
    }
    let _alice = join_as(&running, b"alice").await;
    let _bob = join_as(&running, b"bob").await;
    let app = running.app().clone();

    let expected: Vec<Uid> = [&b"alice"[..], b"bob", b"carol"]
        .into_iter()
        .map(|uid| Uid(Bytes::copy_from_slice(uid)))
        .collect();
    let mut last = None;
    let converged = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let members = app.topic_members(ROOM, 16).await.expect("query");
            if members.uids == expected && members.is_complete() {
                break;
            }
            last = Some(members);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(converged.is_ok(), "app never saw every member: {last:?}");
    let limited = app.topic_members(ROOM, 1).await.expect("query");
    assert_eq!(limited.uids.len(), 1);
    assert!(limited.truncated);
    assert_eq!(
        app.topic_members("", 1).await,
        Err(TopicMembersError::InvalidTopic)
    );

    let _alice_again = join_as(&running, b"alice").await;
    let deduplicated = app.topic_members(ROOM, 2).await.expect("query");
    assert_eq!(deduplicated.uids.len(), 2, "{deduplicated:?}");
    assert!(deduplicated.truncated, "{deduplicated:?}");
    let app_node = *peer
        .live_nodes()
        .iter()
        .find(|node| **node != peer.local_id())
        .expect("app node visible from peer");
    let mut query = vec![ROOM.len() as u8];
    query.extend_from_slice(ROOM.as_bytes());
    query.push(16);
    let reply = peer
        .ask(
            Dest::Node(app_node),
            KIND_PRESENCE_SYNC,
            Bytes::from(query),
            kxed_runtime::presence::TOPIC_MEMBERS_DEADLINE,
        )
        .await
        .expect("app answers the member query");
    assert!(
        [
            &b"\x02\x05alice\x03bob\x00"[..],
            &b"\x02\x03bob\x05alice\x00"[..]
        ]
        .contains(&reply.as_ref()),
        "{reply:?}"
    );

    running.shutdown().await.expect("shutdown app");
    peer.shutdown().await;
}
