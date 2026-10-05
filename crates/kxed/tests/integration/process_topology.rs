//! 进程内 Cache 与 Session store 的降级判定跟随运行期 membership：seeds 为空却被别的
//! 进程当 seed 的节点同样处在 N>1 里，负载均衡把同一客户端打到两边时会拿到不同的数据。

use bytes::Bytes;
use kxed::plugins::cache::{CachePlugin, CacheScope};
use kxed::plugins::session::{SessionPlugin, SessionStoreScope};
use kxed::{App, ConfigLoader, Running, RuntimeConfig};
use kxed_fabric::{AskHandlerError, Envelope, FabricConfig, FabricHandle, MailboxHandler, NodeId};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Silent;

impl MailboxHandler for Silent {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Err(AskHandlerError::from(Bytes::from_static(b"unused"))) })
    }
}

fn seedless_config() -> RuntimeConfig {
    let repository = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.public.enabled", false)
        .unwrap()
        .load()
        .unwrap();
    RuntimeConfig::from_repository(repository).unwrap()
}

async fn join_as_peer(seed: String) -> FabricHandle {
    let ephemeral: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let config = FabricConfig {
        node_id: NodeId(0x70B0),
        generation: 1,
        cluster_id: "kxed".to_string(),
        capabilities: Default::default(),
        cluster_bind: ephemeral,
        gossip_bind: ephemeral,
        cluster_advertise: ephemeral,
        gossip_advertise: ephemeral,
        placement_quorum: 2,
        retire_deadline: Duration::from_secs(3),
        seeds: vec![seed],
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
    };
    FabricHandle::boot(config, Arc::new(Silent))
        .await
        .expect("peer Fabric boot")
}

async fn metrics(app: &Running) -> String {
    let mut stream = tokio::net::TcpStream::connect(app.http)
        .await
        .expect("HTTP connect");
    let request = format!(
        "GET /metrics HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        app.http
    );
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .await
        .expect("HTTP response");
    response
}

/// 启动时已带 seeds 的进程：未承认的进程内 Cache 或 Session store 让启动失败，而不是静默按进程分裂。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_process_that_starts_clustered_refuses_process_local_stores() {
    for (cache_ack, session_ack, expected) in [
        (false, true, "CachePlugin::redis()"),
        (true, false, "SessionPlugin::redis()"),
    ] {
        let repository = ConfigLoader::testing()
            .with_override("tasks.storage.url", "sqlite::memory:")
            .unwrap()
            .with_override("tasks.storage.allow_process_local_in_cluster", true)
            .unwrap()
            .with_override("fabric.cluster.bind", "127.0.0.1:0")
            .unwrap()
            .with_override("fabric.gossip.bind", "127.0.0.1:0")
            .unwrap()
            .with_override("fabric.seeds", vec!["127.0.0.1:9"])
            .unwrap()
            .with_override("fabric.placement.expected_nodes", 2)
            .unwrap()
            .with_override("server.http.bind", "127.0.0.1:0")
            .unwrap()
            .with_override("server.public.enabled", false)
            .unwrap()
            .with_override("cache.allow_process_local_in_cluster", cache_ack)
            .unwrap()
            .with_override("session.allow_process_local_in_cluster", session_ack)
            .unwrap()
            .load()
            .unwrap();
        let error = App::new()
            .runtime_config(RuntimeConfig::from_repository(repository).unwrap())
            .plugin(CachePlugin::new())
            .plugin(SessionPlugin::new())
            .start()
            .await
            .err()
            .expect("a clustered start with an unacknowledged process-local store must fail")
            .to_string();
        assert!(error.contains(expected), "{error}");
    }
}

fn degraded(app: &Running) -> (bool, bool) {
    let cache = app.state::<CacheScope>().expect("CacheScope state");
    let session = app
        .state::<SessionStoreScope>()
        .expect("SessionStoreScope state");
    (cache.is_degraded(), session.is_degraded())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_seedless_process_turns_degraded_once_a_peer_joins_it() {
    let app = App::new()
        .runtime_config(seedless_config())
        .plugin(CachePlugin::new())
        .plugin(SessionPlugin::new())
        .start()
        .await
        .expect("app start");
    assert_eq!(degraded(&app), (false, false), "N=1 不是降级");
    let before = metrics(&app).await;
    assert!(
        before.contains("\nkxed_cache_degraded 0\n")
            && before.contains("\nkxed_session_store_degraded 0\n"),
        "{before}"
    );

    let seed = app
        .state::<FabricHandle>()
        .expect("FabricHandle state")
        .gossip_advertise()
        .expect("app gossip bound")
        .to_string();
    let peer = join_as_peer(seed).await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while degraded(&app) != (true, true) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "a remote member joined but the process-local scopes still report {:?}",
            degraded(&app)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let after = metrics(&app).await;
    assert!(
        after.contains("\nkxed_cache_degraded 1\n")
            && after.contains("\nkxed_session_store_degraded 1\n"),
        "{after}"
    );
    assert!(
        after.starts_with("HTTP/1.1 200"),
        "运行期加入不摘 readiness，也不关掉进程"
    );

    peer.shutdown().await;
    // Departing 只有 50ms 发送预算，负载下可能丢失；此时 app 要等 membership 判死对端，
    // 否则 Presence 的最终快照会一直重试到 shutdown deadline。
    let fabric = app.state::<FabricHandle>().expect("FabricHandle state");
    let gone = tokio::time::Instant::now() + Duration::from_secs(30);
    while fabric.live_node_generation(NodeId(0x70B0)).is_some()
        && !fabric.peer_departed(NodeId(0x70B0))
    {
        assert!(
            tokio::time::Instant::now() < gone,
            "the stopped peer never left the membership view"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(degraded(&app), (true, true), "对端离开后不得退回单进程判定");
    app.shutdown().await.expect("app shutdown");
}
