use crate::{
    AuthAudit, AuthConfig, AuthError, AuthFuture, AuthPlugin, AuthStore, LoginPolicy,
    MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// `down` 让存储整体不可用；`prune_fails` 只让清理失败，健康探测照常成功。
#[derive(Default)]
struct FlakyStore {
    inner: Option<MemoryAuthStore>,
    down: AtomicBool,
    prune_fails: AtomicBool,
    cleanups: AtomicUsize,
    failed: AtomicUsize,
}

impl FlakyStore {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Some(MemoryAuthStore::new(16).unwrap()),
            ..Self::default()
        })
    }

    fn inner(&self) -> &MemoryAuthStore {
        self.inner.as_ref().unwrap()
    }

    fn outcome(&self, failing: bool) -> Result<(), AuthError> {
        if failing {
            self.failed.fetch_add(1, Ordering::SeqCst);
            Err(AuthError::Unavailable)
        } else {
            Ok(())
        }
    }
}

impl AuthStore for FlakyStore {
    fn health(&self) -> AuthFuture<'_, ()> {
        Box::pin(async move { self.outcome(self.down.load(Ordering::SeqCst)) })
    }
    fn issue<'a>(
        &'a self,
        record: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, ()> {
        self.inner().issue(record, policy, limit, audit)
    }
    fn replace<'a>(
        &'a self,
        current: &'a str,
        record: StoredAuthSession,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, bool> {
        self.inner().replace(current, record, audit)
    }
    fn rebind<'a>(
        &'a self,
        id: &'a str,
        from: &'a str,
        to: &'a str,
        now: i64,
    ) -> AuthFuture<'a, bool> {
        self.inner().rebind(id, from, to, now)
    }
    fn load<'a>(
        &'a self,
        id: &'a str,
        now: i64,
        touch: bool,
    ) -> AuthFuture<'a, Option<StoredAuthSession>> {
        self.inner().load(id, now, touch)
    }
    fn list<'a>(&'a self, subject: &'a str, now: i64) -> AuthFuture<'a, Vec<StoredAuthSession>> {
        self.inner().list(subject, now)
    }
    fn revoke<'a>(
        &'a self,
        subject: &'a str,
        scope: RevokeScope,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, u64> {
        self.inner().revoke(subject, scope, audit)
    }
    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
        Box::pin(async move {
            self.cleanups.fetch_add(1, Ordering::SeqCst);
            let failing =
                self.down.load(Ordering::SeqCst) || self.prune_fails.load(Ordering::SeqCst);
            self.outcome(failing)?;
            self.inner().prune(now, limit).await
        })
    }
}

/// 存储健康时偶发的清理失败由随后的健康探测抵消，readiness 不转红。
#[tokio::test]
async fn isolated_cleanup_failures_do_not_degrade_readiness() {
    let store = FlakyStore::new();
    store.prune_fails.store(true, Ordering::SeqCst);
    let mut running = PluginHarness::new()
        .config_override("auth.stateful.cleanup_interval", "3s")
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot()
        .await
        .unwrap();
    for _ in 0..500 {
        assert!(
            running.status::<AuthPlugin>().unwrap().ready,
            "a cleanup failure answered by a healthy probe must not degrade readiness"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(store.cleanups.load(Ordering::SeqCst) >= 2);
    running.shutdown().await.unwrap();
}

/// 若恢复也要连续成功达到阈值，按 1s 间隔要约 3s，上界必须短于它。
const BEFORE_THREE_INTERVALS: Duration = Duration::from_millis(2_500);

/// 存储整体不可用时，清理与探测连续失败达到 `health_failure_threshold` 才降级，一次成功即恢复。
#[tokio::test]
async fn consecutive_store_failures_reach_the_threshold_before_degrading() {
    let store = FlakyStore::new();
    let mut running = PluginHarness::new()
        .config_override("auth.stateful.cleanup_interval", "1s")
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot()
        .await
        .unwrap();
    store.down.store(true, Ordering::SeqCst);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while running.status::<AuthPlugin>().unwrap().ready {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let failed = store.failed.load(Ordering::SeqCst);
    assert!(failed >= 3, "degraded after {failed} failures");

    store.down.store(false, Ordering::SeqCst);
    tokio::time::timeout(BEFORE_THREE_INTERVALS, async {
        while !running.status::<AuthPlugin>().unwrap().ready {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("one successful probe restores readiness");
    running.shutdown().await.unwrap();
}

#[test]
fn health_failure_threshold_is_typed_and_bounded() {
    let load = |value: u32| {
        ConfigLoader::testing()
            .with_override("auth.guards.admin.stateful.health_failure_threshold", value)
            .unwrap()
            .load()
            .unwrap()
            .section::<AuthConfig>()
    };
    let defaults = ConfigLoader::testing().load().unwrap();
    let config = defaults.section::<AuthConfig>().unwrap();
    assert_eq!(config.stateful.health_failure_threshold, 3);
    assert_eq!(
        load(7)
            .unwrap()
            .stateful_for("admin")
            .health_failure_threshold,
        7
    );
    for rejected in [0, 101] {
        assert!(load(rejected).is_err(), "{rejected}");
    }
}
