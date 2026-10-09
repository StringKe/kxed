mod departed;
mod disconnect;
mod peer;
mod proxy;

use bytes::Bytes;
use kxed_fabric::{NodeId, Uid};
use kxed_presence::ClientFrame;
use peer::{Fault, Peer};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::mpsc;

async fn wait_for(mut condition: impl FnMut() -> bool) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("Fabric peers did not reach the required state");
}

fn owns(peer: &Peer, uid: &Uid, owner: NodeId) -> bool {
    peer.fabric.presence().get_owner(uid, owner).is_some()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rejecting_peer_cannot_cancel_cleanup_on_a_recovering_peer() {
    let source = Peer::boot(None).await;
    let seed = source.fabric.gossip_advertise().unwrap().to_string();
    let healthy = Peer::boot(Some(seed.clone())).await;
    let broken = Peer::boot(Some(seed)).await;
    let peers = [&source, &healthy, &broken];
    wait_for(|| {
        peers
            .iter()
            .all(|peer| peer.fabric.live_nodes().len() == 3 && peer.fabric.session_count() == 2)
    })
    .await;

    let uid = Uid(Bytes::from_static(b"retained-healthy-connection"));
    let (healthy_sender, mut healthy_receiver) = mpsc::channel::<ClientFrame>(2);
    healthy
        .presence
        .bind_user(uid.clone(), healthy.presence.conns.alloc(), healthy_sender)
        .unwrap();
    wait_for(|| {
        peers
            .iter()
            .all(|peer| owns(peer, &uid, healthy.fabric.local_id()))
    })
    .await;
    let (source_sender, mut source_receiver) = mpsc::channel::<ClientFrame>(2);
    source
        .presence
        .bind_user(uid.clone(), source.presence.conns.alloc(), source_sender)
        .unwrap();
    let owner = source.fabric.local_id();
    wait_for(|| peers.iter().all(|peer| owns(peer, &uid, owner))).await;

    let before = ClientFrame::Bytes(Bytes::from_static(b"before shutdown"));
    healthy
        .presence
        .push_bytes(&uid, before.encode().unwrap())
        .await
        .unwrap();
    assert_eq!(
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, source_receiver.recv())
            .await
            .unwrap(),
        Some(before)
    );
    assert!(healthy_receiver.try_recv().is_err());

    broken.mailbox.fault(owner, Fault::Reject);
    healthy.mailbox.fault(owner, Fault::Busy);
    let mut shutdown = Box::pin(
        source
            .presence
            .shutdown_with_timeout(Duration::from_secs(2)),
    );
    let early = tokio::time::timeout(Duration::from_millis(100), &mut shutdown).await;
    let waited_for_healthy = early.is_err();
    healthy.mailbox.fault(owner, Fault::Open);
    let outcome = match early {
        Ok(result) => result,
        Err(_) => shutdown.await,
    };
    let refused = broken.mailbox.refused.load(Ordering::Relaxed);
    let converged = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while owns(&healthy, &uid, owner) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    let stale_owner = owns(&healthy, &uid, owner);
    let after = ClientFrame::Bytes(Bytes::from_static(b"after shutdown"));
    let push = healthy
        .presence
        .push_bytes(&uid, after.encode().unwrap())
        .await;
    let delivered = tokio::time::timeout(Duration::from_millis(200), healthy_receiver.recv()).await;

    broken.mailbox.fault(owner, Fault::Open);
    for peer in peers {
        peer.presence.shutdown().await.unwrap();
    }
    for peer in peers {
        peer.fabric.shutdown().await;
    }
    assert!(
        refused > 0 && outcome.is_err(),
        "the rejecting peer was not observed: {outcome:?}"
    );
    assert!(
        waited_for_healthy && converged.is_ok() && !stale_owner,
        "shutdown={outcome:?}, waited_for_healthy={waited_for_healthy}, converged={converged:?}, stale_owner={stale_owner}, push={push:?}, delivered={delivered:?}"
    );
    assert!(push.is_ok());
    assert_eq!(delivered.unwrap(), Some(after));
}
