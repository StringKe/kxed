use super::{node_config, spawn, storage, wait_live_nodes, POLL};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::fabric::FabricHandle;

/// 对端刚被 SIGKILL、membership 还没判死它时立即停机：最终快照对这个不应答、没宣告离开的对端到期放弃，停机成功。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_process_shuts_down_cleanly_right_after_a_peer_is_sigkilled() {
    let directory = tempfile::tempdir().expect("tempdir");
    let crashed = spawn(directory.path(), "crashed", None).await;
    let seed = crashed.addrs.fabric_gossip.expect("gossip address");
    let addr_file = directory.path().join("survivor.addr");
    // 判死阈值取上限，停机窗口内 membership 不会移出被杀的对端，最终快照只能靠到期放弃结束。
    let config = node_config(
        storage(directory.path()),
        &addr_file,
        Some(seed.to_string()),
    )
    .with_override("fabric.detector.phi_threshold", "64")
    .expect("phi override");
    let running = App::new()
        .config(config)
        .start()
        .await
        .expect("survivor start");
    let fabric = running.state::<FabricHandle>().expect("FabricHandle state");
    tokio::time::timeout(EVENT_LIMIT, async {
        while fabric.live_nodes().len() != 2 {
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .expect("the survivor never saw the peer");
    wait_live_nodes(&crashed, 2).await;
    let peer = *fabric
        .live_nodes()
        .iter()
        .find(|node| **node != fabric.local_id())
        .expect("peer id");

    drop(crashed);
    assert!(fabric.live_node_generation(peer).is_some());
    assert!(!fabric.has_peer_departed(peer));
    running
        .shutdown()
        .await
        .expect("shutdown right after a peer crash");
}
