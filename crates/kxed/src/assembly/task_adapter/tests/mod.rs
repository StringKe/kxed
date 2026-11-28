use super::*;
use kxed_runtime::fabric::{EchoHandler, FabricSettings};
use std::sync::Arc;

mod routing;

#[test]
fn failures_before_send_allow_the_next_candidate() {
    for error in [
        AskError::Busy,
        AskError::Overloaded,
        AskError::PeerDead,
        AskError::NoRoute,
    ] {
        assert!(
            matches!(super::classify(Err(error.clone())), Attempt::NextCandidate),
            "{error:?} must allow the next candidate"
        );
    }
}

#[test]
fn closed_withdraws_the_target() {
    assert!(matches!(
        super::classify(Err(AskError::Closed)),
        Attempt::Withdrawn
    ));
}

#[test]
fn uncertain_results_finish_without_trying_another_candidate() {
    for error in [
        AskError::Timeout,
        AskError::Interrupted,
        AskError::TooLarge,
        AskError::Handler(Bytes::new()),
        AskError::Handler(Bytes::from_static(b"business error")),
        AskError::Handler(Bytes::from_static(b"handler panic: details")),
    ] {
        assert!(
            matches!(
                super::classify(Err(error.clone())),
                Attempt::Done(Err(RemoteExecuteError::Indeterminate))
            ),
            "{error:?} must finish as indeterminate"
        );
    }
}

#[test]
fn handler_panic_finishes_with_the_panic_classification() {
    assert!(matches!(
        super::classify(Err(AskError::Handler(Bytes::from_static(
            HANDLER_PANIC_PAYLOAD
        )))),
        Attempt::Done(Err(RemoteExecuteError::Panic))
    ));
}

#[test]
fn successful_replies_preserve_the_bytes() {
    for expected in [Bytes::new(), Bytes::from_static(b"\0task reply\xff")] {
        let Attempt::Done(Ok(actual)) = super::classify(Ok(expected.clone())) else {
            panic!("successful reply must finish successfully");
        };
        assert_eq!(actual, expected);
    }
}

fn config(seeds: Vec<String>) -> FabricSettings {
    let mut config = FabricSettings::with_ephemeral_ports().expect("ephemeral config");
    config.capabilities = ProcessCapabilities::ALL;
    config.seeds = seeds;
    config.placement_quorum = 2;
    config.detector.gossip_interval = Duration::from_millis(100);
    config
}

async fn wait_until(mut predicate: impl FnMut() -> bool, what: &str) {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while !predicate() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what} did not happen in time"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// 亲和目标崩溃后，在 membership 判死之前它只以 PeerDead 拒收；退避后的重算看到它离开视图、HRW 落在本机，就在本机执行，而不是对同一个已离开的目标耗尽三轮再多消耗一次 attempt。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_affine_retry_recomputes_the_owner_once_the_dead_target_leaves_the_view() {
    let local = FabricHandle::boot(config(Vec::new()), Arc::new(EchoHandler))
        .await
        .expect("boot local");
    let seeds = vec![local.gossip_advertise().unwrap().to_string()];
    let survivor = FabricHandle::boot(config(seeds.clone()), Arc::new(EchoHandler))
        .await
        .expect("boot survivor");
    let crashing = FabricHandle::boot(config(seeds), Arc::new(EchoHandler))
        .await
        .expect("boot crashing peer");
    for fabric in [&local, &survivor, &crashing] {
        fabric.set_resident_hosting(true);
    }
    let adapter = FabricTaskAdapter::new(local.clone());
    let dead = crashing.local_id();
    wait_until(
        || {
            let hosts = local.resident_hosts();
            hosts.len() == 3 && !hosts.is_degraded() && local.session_count() == 2
        },
        "three resident hosts agreeing on one placement view",
    )
    .await;
    // quorum 2 在两个存活成员上仍成立；选一个三人时归崩溃者、剔除它后归本机的 key。
    let affinity = (0..1024)
        .map(|index| {
            TaskAffinity::new("kxed.test.room", format!("room-{index}")).expect("affinity")
        })
        .find(|affinity| {
            adapter.affine_owner(affinity, &[]) == Some(dead)
                && adapter.affine_owner(affinity, &[dead]) == Some(local.local_id())
        })
        .expect("some key hashes to the crashing peer and then to this process");

    crashing.emergency_stop();
    wait_until(
        || local.session_count() == 1,
        "the crashed session being torn down",
    )
    .await;
    assert_eq!(
        adapter.affine_owner(&affinity, &[]),
        Some(dead),
        "membership must still list the crashed peer when the attempt starts"
    );
    let outcome = adapter
        .execute_remote(
            Bytes::from_static(b"task"),
            Duration::from_secs(30),
            Some(affinity),
        )
        .await;
    survivor.shutdown().await;
    local.shutdown().await;

    assert_eq!(outcome, Err(RemoteExecuteError::LocalOwner));
}
