use crate::session::{MemorySessionStore, SessionBackend, SessionKey};
use kxed_core::testing::{STORAGE_SETTLE, UNTESTED_LEASE};
use std::time::Duration;
use tower_sessions_core::session::Id;

async fn until_async(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(STORAGE_SETTLE, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} did not settle within STORAGE_SETTLE"));
}

/// 内置后端共用的租约合同：同一 key 只有一个持有者，只有持有者能释放，租约到期后别人能接手。
/// 到期用 1ms 租约在存储端立即触发，再在 `STORAGE_SETTLE` 内轮询接手结果。
pub(super) async fn lease_contract(backend: &impl SessionBackend) {
    assert!(backend.supports_lease());
    let key = SessionKey::of(&Id::default());
    assert!(backend.try_lease(key, 1, UNTESTED_LEASE).await.unwrap());
    assert!(!backend.try_lease(key, 2, UNTESTED_LEASE).await.unwrap());
    backend.release_lease(key, 2).await.unwrap();
    assert!(
        !backend.try_lease(key, 2, UNTESTED_LEASE).await.unwrap(),
        "only the owner releases a lease"
    );
    backend.release_lease(key, 1).await.unwrap();
    assert!(backend.try_lease(key, 2, UNTESTED_LEASE).await.unwrap());
    backend.release_lease(key, 2).await.unwrap();

    let expiring = SessionKey::of(&Id::default());
    let other = SessionKey::of(&Id::default());
    assert!(
        backend
            .try_lease(expiring, 1, Duration::from_millis(1))
            .await
            .unwrap()
    );
    assert!(backend.try_lease(other, 1, UNTESTED_LEASE).await.unwrap());
    until_async("an expired lease", async || {
        backend
            .try_lease(expiring, 2, UNTESTED_LEASE)
            .await
            .unwrap()
    })
    .await;
    assert!(
        !backend.try_lease(other, 2, UNTESTED_LEASE).await.unwrap(),
        "a lease that has not expired stays with its owner"
    );
    backend.release_lease(expiring, 2).await.unwrap();
    backend.release_lease(other, 1).await.unwrap();
}

#[tokio::test]
async fn memory_store_session_block_lease_contract() {
    lease_contract(&MemorySessionStore::new(16, 16)).await;
}
