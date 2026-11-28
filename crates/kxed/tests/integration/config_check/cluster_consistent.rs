//! 运行期集群一致键比对：同一进程里只能运行一个 App，另一份 residents 配置由一个裸 Fabric 节点发布它的摘要。

use super::config;
use kxed::app::{AppCtxAccess as _, Running};
use kxed::config::ConfigLoader;
use kxed::App;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::fabric::{EchoHandler, FabricHandle, FabricSettings, NodeId};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

const PEER: NodeId = NodeId(0xC0C0);

fn cluster(overrides: &[(&str, serde_json::Value)]) -> ConfigLoader {
    let mut all = vec![
        (
            "fabric.cluster.id",
            serde_json::json!(crate::support::cluster_id()),
        ),
        ("fabric.cluster.bind", serde_json::json!("127.0.0.1:0")),
        ("fabric.gossip.bind", serde_json::json!("127.0.0.1:0")),
        ("server.http.bind", serde_json::json!("127.0.0.1:0")),
        ("server.public.enabled", serde_json::json!(false)),
    ];
    all.extend(overrides.iter().cloned());
    config(&all)
}

fn digest(loader: ConfigLoader) -> u64 {
    let repository = loader.load().expect("configuration loads");
    kxed_runtime::fabric::cluster_consistent_digest(
        &kxed_runtime::fabric::cluster_consistent_fingerprints(&repository),
    )
}

fn mismatches(fabric: &FabricHandle) -> u64 {
    let metrics = fabric.render_metrics();
    metrics
        .lines()
        .find_map(|line| line.strip_prefix("kxed_fabric_cluster_consistent_mismatch_total "))
        .unwrap_or_else(|| panic!("counter missing from {metrics}"))
        .parse()
        .expect("counter value")
}

async fn join_as_peer(seed: String, digest: u64) -> FabricHandle {
    let ephemeral: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let config = FabricSettings {
        node_id: PEER,
        generation: 1,
        cluster_id: crate::support::cluster_id(),
        capabilities: Default::default(),
        cluster_bind: ephemeral,
        gossip_bind: ephemeral,
        cluster_advertise: ephemeral,
        gossip_advertise: ephemeral,
        placement_quorum: 2,
        retire_timeout: Duration::from_secs(3),
        seeds: vec![seed],
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
        ..FabricSettings::standalone_default()
    };
    let peer = FabricHandle::boot(config, Arc::new(EchoHandler))
        .await
        .expect("peer Fabric boot");
    peer.publish_cluster_consistent(digest);
    peer
}

/// 省略与显式写出缺省值得到同一摘要；对端按另一份 `residents.placement.lease_duration` 运行时，两侧的计数都增长。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_with_other_resident_settings_raises_the_cluster_consistent_mismatch() {
    let ours = digest(cluster(&[]));
    let explicit = digest(cluster(&[(
        "residents.placement.lease_duration",
        serde_json::json!("3s"),
    )]));
    assert_eq!(ours, explicit);
    let theirs = digest(cluster(&[(
        "residents.placement.lease_duration",
        serde_json::json!("4s"),
    )]));
    assert_ne!(ours, theirs);

    let app = App::new()
        .config(cluster(&[]))
        .start()
        .await
        .expect("app start");
    let fabric = app.state::<FabricHandle>().expect("FabricHandle state");
    let seed = fabric
        .gossip_advertise()
        .expect("app gossip bound")
        .to_string();
    let peer = join_as_peer(seed, theirs).await;

    let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
    while mismatches(&fabric) == 0 || mismatches(&peer) == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the app counted {} and the peer {} mismatches",
            mismatches(&fabric),
            mismatches(&peer)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    leave(app, &fabric, peer).await;
}

/// Departing 只有 50ms 发送预算，负载下可能丢失；等 app 判定对端离开再停，Presence 的最终快照才不会重试到停机期限。
async fn leave(app: Running, fabric: &FabricHandle, peer: FabricHandle) {
    peer.shutdown().await;
    let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
    while fabric.live_node_generation(PEER).is_some() && !fabric.has_peer_departed(PEER) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the stopped peer never left the membership view"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    app.shutdown().await.expect("app shutdown");
}
