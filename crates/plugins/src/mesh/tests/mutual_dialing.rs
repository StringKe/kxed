//! 双向互拨：两端的 worker 都要靠自己的 `peers` 拨出时不告警，确有一端多余时每个对端只告警一次；让步的一侧不再定时重拨。

use super::PSK_PRIMARY;
use super::wan::make_test_session;
use crate::mesh::AppCtxMesh;
use crate::mesh::config::{MeshConfig, MeshPeerConfig};
use crate::mesh::plugin::MeshPlugin;
use crate::mesh::registry::MeshRegistry;
use crate::mesh::session::wait_duplicate_direction;
use crate::mesh::types::MeshDirection;
use kxed_core::testing::{CapturedLogs, EVENT_LIMIT, PluginHarness, RunningPluginHarness};
use kxed_core::{ProcessRole, SecretString};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const LANES: usize = 3;
const REDUNDANT: &str = "mutual dialing detected";
const EXPECTED: &str = "both applications dial each other for their workers";

fn free_address() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().to_string()
}

async fn boot(
    role: ProcessRole,
    slug: &str,
    bind: &str,
    peer: (&str, &str),
) -> RunningPluginHarness {
    let mut entry = MeshPeerConfig::new(vec![format!("ws://{}/_mesh/v1", peer.1)]);
    entry.connections = LANES;
    let config = MeshConfig {
        enabled: true,
        bind: Some(bind.into()),
        psk: Some(SecretString::from(PSK_PRIMARY)),
        reconnect_backoff: Duration::from_millis(20),
        peers: [(peer.0.into(), entry)].into(),
        ..MeshConfig::default()
    };
    PluginHarness::new()
        .state(role)
        .config_override("app.slug", slug)
        .plugin(MeshPlugin::new().with_config(config))
        .boot()
        .await
        .unwrap()
}

/// 两端互相配了对方；等到出现互拨让步、并且只剩一个方向的连接后，返回期间的日志。
async fn dial_each_other(left: ProcessRole, right: ProcessRole, settled_by: &str) -> CapturedLogs {
    let (logs, _subscriber) = CapturedLogs::install();
    let (left_addr, right_addr) = (free_address(), free_address());
    let mut left = boot(left, "alpha", &left_addr, ("beta", &right_addr)).await;
    let mut right = boot(right, "beta", &right_addr, ("alpha", &left_addr)).await;
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let peers = left.app().mesh().peers();
            let one_way = peers.len() == LANES
                && peers
                    .iter()
                    .all(|peer| peer.direction == peers[0].direction);
            if one_way && !logs.containing(settled_by).is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("one direction wins and the other yields");
    left.shutdown().await.unwrap();
    right.shutdown().await.unwrap();
    logs
}

#[tokio::test]
async fn web_instances_whose_workers_share_the_peers_do_not_warn() {
    let logs = dial_each_other(ProcessRole::Web, ProcessRole::Web, EXPECTED).await;
    let warned = logs.containing(REDUNDANT);
    assert!(warned.is_empty(), "{warned:?}");
    assert!(
        logs.containing(EXPECTED)
            .iter()
            .all(|event| event["level"] == "DEBUG")
    );
}

/// 有一端没有拆出 worker，它的条目删掉也不影响任何连接：三条连接各自让步，每端对同一个对端只告警一次。
#[tokio::test]
async fn a_redundant_peers_entry_is_reported_once_per_peer() {
    let logs = dial_each_other(ProcessRole::All, ProcessRole::Web, REDUNDANT).await;
    let warned = logs.containing(REDUNDANT);
    for peer in ["alpha", "beta"] {
        let count = warned.iter().filter(|event| event["peer"] == peer).count();
        assert!(count <= 1, "{warned:?}");
    }
    assert!(warned.iter().all(|event| event["level"] == "WARN"));
    assert!(logs.containing(EXPECTED).is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_yielding_dialer_waits_until_that_instance_disconnects() {
    let registry = Arc::new(MeshRegistry::new());
    let session = |id, instance| {
        let mut session = make_test_session(&registry, id, "beta", instance, 0, 0, false);
        let shared = Arc::get_mut(&mut session.shared).unwrap();
        shared.direction = MeshDirection::Inbound;
        session
    };
    registry.register(session(1, "beta-1"));
    registry.register(session(2, "beta-2"));
    let stop = CancellationToken::new();
    assert!(!wait_duplicate_direction(&registry, "beta", "beta-3", &stop).await);

    let waiting = tokio::spawn({
        let (registry, stop) = (registry.clone(), stop.clone());
        async move { wait_duplicate_direction(&registry, "beta", "beta-1", &stop).await }
    });
    tokio::time::sleep(Duration::from_secs(3_600)).await;
    assert!(
        !waiting.is_finished(),
        "a healthy inbound session keeps the dialer waiting"
    );
    registry.unregister(2);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        !waiting.is_finished(),
        "another instance leaving does not trigger a redial"
    );
    registry.unregister(1);
    assert!(waiting.await.unwrap());
}
