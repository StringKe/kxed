use crate::support::running;
use kxed_core::Uid;
use kxed_core::testing::STORAGE_SETTLE;
use kxed_plugins::session::lease::{DeviceLease, DeviceLeaseError};
use std::time::Duration;

fn uid(name: &'static str) -> Uid {
    Uid(bytes::Bytes::from_static(name.as_bytes()))
}

const TTL: Duration = Duration::from_secs(60);

#[tokio::test]
async fn acquire_grants_the_free_lease_and_reports_the_holder_to_others() {
    let mut running = running().await;
    let lease = running.require_state::<DeviceLease>().unwrap();
    let user = uid("user-one");

    let held = lease.acquire(&user, "phone", TTL).await.unwrap();
    assert_eq!(held.device(), "phone");
    assert_eq!(lease.holder(&user).await.unwrap().as_deref(), Some("phone"));

    match lease.acquire(&user, "tablet", TTL).await {
        Err(DeviceLeaseError::Taken { holder }) => assert_eq!(holder, "phone"),
        other => panic!("expected Taken, got {other:?}"),
    }
    assert_eq!(
        lease.acquire(&user, "phone", TTL).await.unwrap().device(),
        "phone",
        "the holder renews through acquire"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn renew_keeps_the_lease_and_a_takeover_makes_the_old_device_lose_it() {
    let mut running = running().await;
    let lease = running.require_state::<DeviceLease>().unwrap();
    let user = uid("user-two");

    let held = lease.acquire(&user, "phone", TTL).await.unwrap();
    lease.renew(&held, TTL).await.unwrap();
    assert_eq!(lease.holder(&user).await.unwrap().as_deref(), Some("phone"));

    let taken = Box::pin(lease.takeover(&user, "tablet", TTL))
        .await
        .unwrap();
    assert_eq!(taken.device(), "tablet");
    assert_eq!(
        lease.holder(&user).await.unwrap().as_deref(),
        Some("tablet")
    );
    assert!(matches!(
        lease.renew(&held, TTL).await,
        Err(DeviceLeaseError::Lost)
    ));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn takeover_without_a_holder_behaves_like_acquire() {
    let mut running = running().await;
    let lease = running.require_state::<DeviceLease>().unwrap();
    let user = uid("user-three");

    let taken = Box::pin(lease.takeover(&user, "phone", TTL)).await.unwrap();
    assert_eq!(taken.device(), "phone");
    assert_eq!(lease.holder(&user).await.unwrap().as_deref(), Some("phone"));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_expired_lease_lets_another_device_acquire() {
    let mut running = running().await;
    let lease = running.require_state::<DeviceLease>().unwrap();
    let user = uid("user-four");

    lease
        .acquire(&user, "phone", Duration::from_millis(1))
        .await
        .unwrap();
    let deadline = std::time::Instant::now() + STORAGE_SETTLE;
    while lease.holder(&user).await.unwrap().is_some() {
        assert!(
            std::time::Instant::now() < deadline,
            "the 1ms lease never expired"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(
        lease.acquire(&user, "tablet", TTL).await.unwrap().device(),
        "tablet"
    );
    running.shutdown().await.unwrap();
}
