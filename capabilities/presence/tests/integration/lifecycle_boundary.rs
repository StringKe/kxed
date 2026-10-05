use bytes::Bytes;
use futures_util::{poll, FutureExt};
use kxed_fabric::{CountingHandler, FabricHandle, Reject, Uid};
use kxed_presence::{ClientFrame, PresenceRuntime, PresenceShutdownError, PresenceStartError};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

async fn oversized_window(shutdown: bool) {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let uid = Uid(Bytes::from_static(b"cleanup-window"));
    let (sender, receiver) = mpsc::channel::<ClientFrame>(1);
    presence
        .bind_user(uid.clone(), presence.conns.alloc(), sender)
        .unwrap();

    let outcome = AssertUnwindSafe(async {
        if shutdown {
            presence.shutdown_with_timeout(Duration::MAX).await
        } else {
            presence.drain_with_timeout(Duration::MAX).await
        }
    })
    .catch_unwind()
    .await;
    let released = receiver.is_closed()
        && presence.conns.uid_count() == 0
        && fabric.presence().owners(&uid).is_empty();
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;

    assert!(
        matches!(outcome, Ok(Ok(()))),
        "shutdown={shutdown}, result={outcome:?}, released={released}"
    );
    assert!(released, "the requested cleanup left a bound route or sink");
}

#[tokio::test]
async fn an_oversized_drain_window_still_releases_routes_and_sinks() {
    oversized_window(false).await;
}

#[tokio::test]
async fn an_oversized_shutdown_window_still_releases_routes_and_sinks() {
    oversized_window(true).await;
}

#[tokio::test]
async fn shutdown_after_cancellation_waits_for_the_owned_future_to_drop() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let observation = Arc::downgrade(&presence);
    {
        let mut first = Box::pin(presence.shutdown());
        assert!(poll!(&mut first).is_pending());
    }
    presence.shutdown().await.unwrap();
    drop(presence);
    let released = observation.upgrade().is_none();
    tokio::task::yield_now().await;
    fabric.shutdown().await;
    assert!(
        released,
        "shutdown returned before its owned future dropped"
    );
}

#[tokio::test]
async fn a_concurrent_shutdown_cannot_skip_the_in_progress_join() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let mut first = Box::pin(presence.shutdown());
    assert!(poll!(&mut first).is_pending());
    let early = {
        let mut second = Box::pin(presence.shutdown());
        poll!(&mut second)
    };
    first.await.unwrap();
    fabric.shutdown().await;
    assert!(early.is_pending(), "concurrent shutdown returned {early:?}");
}

#[tokio::test]
async fn a_second_runtime_on_the_same_fabric_is_refused_and_leaves_the_live_one_serving() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let uid = Uid(Bytes::from_static(b"live-owner"));
    let (sender, mut receiver) = mpsc::channel::<ClientFrame>(1);
    presence
        .bind_user(uid.clone(), presence.conns.alloc(), sender)
        .unwrap();

    let managed = PresenceRuntime::managed(fabric.clone()).map(|_| ());
    let standalone = PresenceRuntime::new(fabric.clone()).map(|_| ());
    let frame = ClientFrame::Bytes(Bytes::from_static(b"still-served"));
    let pushed = presence.push_bytes(&uid, frame.encode().unwrap()).await;
    let delivered = receiver.try_recv().ok();
    let owned = !fabric.presence().owners(&uid).is_empty();
    presence.shutdown().await.unwrap();
    let after_shutdown = PresenceRuntime::managed(fabric.clone()).map(|_| ());
    fabric.shutdown().await;

    assert_eq!(managed, Err(PresenceStartError::FabricInUse));
    assert_eq!(standalone, Err(PresenceStartError::FabricInUse));
    assert_eq!(after_shutdown, Err(PresenceStartError::FabricInUse));
    assert!(owned, "the refused runtime evicted the live owner route");
    assert_eq!(pushed, Ok(()));
    assert!(
        matches!(&delivered, Some(ClientFrame::Bytes(body)) if body == "still-served"),
        "{delivered:?}"
    );
}

async fn closed_runtime_refuses_connection_mutations(abort: bool) {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let held = Uid(Bytes::from_static(b"bound-before-close"));
    let held_id = presence.conns.alloc();
    let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
    presence.bind_user(held.clone(), held_id, sender).unwrap();
    if abort {
        presence.abort();
    } else {
        presence.shutdown().await.unwrap();
    }

    let late = Uid(Bytes::from_static(b"bound-after-close"));
    let (late_sender, late_receiver) = mpsc::channel::<ClientFrame>(1);
    let bound = presence.bind_user(late.clone(), presence.conns.alloc(), late_sender);
    let unbound = presence.unbind_user(&held, held_id);
    let delivered = presence.deliver_local(&late, ClientFrame::Bytes(Bytes::from_static(b"late")));
    let validated = presence.validate_local_delivery(&late);
    let state = (presence.conns.uid_count(), fabric.presence().len());
    drop(presence);
    fabric.shutdown().await;

    assert_eq!(bound, Err(Reject::Closed), "abort={abort}");
    assert_eq!(unbound, Err(Reject::Closed), "abort={abort}");
    assert_eq!(delivered, Err(Reject::Closed), "abort={abort}");
    assert_eq!(validated, Err(Reject::Closed), "abort={abort}");
    assert_eq!(
        state,
        (0, 0),
        "abort={abort}: a closed runtime kept or gained routes"
    );
    assert!(
        late_receiver.is_closed(),
        "abort={abort}: the refused sink was retained"
    );
}

#[tokio::test]
async fn a_shut_down_runtime_refuses_every_connection_mutation() {
    closed_runtime_refuses_connection_mutations(false).await;
}

#[tokio::test]
async fn an_aborted_runtime_refuses_every_connection_mutation() {
    closed_runtime_refuses_connection_mutations(true).await;
}

async fn concurrent_window(shutdown: bool) {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
    presence
        .bind_user(
            Uid(Bytes::from_static(b"concurrent-window")),
            presence.conns.alloc(),
            sender,
        )
        .unwrap();
    let mut first = Box::pin(async {
        if shutdown {
            presence.shutdown_with_timeout(Duration::from_secs(5)).await
        } else {
            presence.drain_with_timeout(Duration::from_secs(5)).await
        }
    });
    assert!(poll!(&mut first).is_pending());
    let outcome = tokio::time::timeout(Duration::from_millis(25), async {
        if shutdown {
            presence
                .shutdown_with_timeout(Duration::from_millis(1))
                .await
        } else {
            presence.drain_with_timeout(Duration::from_millis(1)).await
        }
    })
    .await;
    first.await.unwrap();
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
    assert!(
        matches!(outcome, Ok(Err(PresenceShutdownError::Timeout))),
        "shutdown={shutdown}, result={outcome:?}"
    );
}

#[tokio::test]
async fn a_concurrent_drain_obeys_its_own_window() {
    concurrent_window(false).await;
}

#[tokio::test]
async fn a_concurrent_shutdown_obeys_its_own_window() {
    concurrent_window(true).await;
}
