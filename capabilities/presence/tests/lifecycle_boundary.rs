use bytes::Bytes;
use futures_util::{poll, FutureExt};
use kxed_fabric::{CountingHandler, FabricHandle, Uid};
use kxed_presence::{ClientFrame, PresenceRuntime, PresenceShutdownError};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

async fn oversized_window(shutdown: bool) {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone());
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
    let presence = PresenceRuntime::new(fabric.clone());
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
    let presence = PresenceRuntime::new(fabric.clone());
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

async fn concurrent_window(shutdown: bool) {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone());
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
