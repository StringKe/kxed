use crate::auth::{
    AuthAudit, AuthError, AuthGuard, AuthPlugin, AuthSessions, AuthStore, LoginPolicy,
    MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness, UNTESTED_DEADLINE, geometric_midpoint};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

struct MonitoredStore {
    inner: MemoryAuthStore,
    fail: AtomicBool,
    /// 只让清理失败、健康探测照常成功，区分 readiness 由哪一路恢复。
    fail_prune: AtomicBool,
    stall: AtomicBool,
    cleanups: AtomicUsize,
    full_batches: AtomicUsize,
}

impl MonitoredStore {
    fn new() -> Self {
        Self {
            inner: MemoryAuthStore::new(16).unwrap(),
            fail: AtomicBool::new(false),
            fail_prune: AtomicBool::new(false),
            stall: AtomicBool::new(false),
            cleanups: AtomicUsize::new(0),
            full_batches: AtomicUsize::new(0),
        }
    }
}

impl AuthStore for MonitoredStore {
    async fn health(&self) -> Result<(), AuthError> {
        if self.fail.load(Ordering::SeqCst) {
            Err(AuthError::Unavailable)
        } else {
            self.inner.health().await
        }
    }
    async fn issue(
        &self,
        record: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        self.inner.issue(record, policy, limit, audit).await
    }
    async fn replace(
        &self,
        current: &str,
        record: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        self.inner.replace(current, record, audit).await
    }
    async fn rebind(&self, id: &str, from: &str, to: &str, now: i64) -> Result<bool, AuthError> {
        self.inner.rebind(id, from, to, now).await
    }
    async fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        self.inner.load(id, now, touch).await
    }
    async fn list(&self, subject: &str, now: i64) -> Result<Vec<StoredAuthSession>, AuthError> {
        self.inner.list(subject, now).await
    }
    async fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        self.inner.revoke(subject, scope, audit).await
    }
    async fn prune(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        self.cleanups.fetch_add(1, Ordering::SeqCst);
        if self.stall.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        if self.fail_prune.load(Ordering::SeqCst) {
            return Err(AuthError::Unavailable);
        }
        self.health().await?;
        let mut left = self.full_batches.load(Ordering::SeqCst);
        let backlog = loop {
            let Some(next) = left.checked_sub(1) else {
                break false;
            };
            match self.full_batches.compare_exchange_weak(
                left,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break true,
                Err(observed) => left = observed,
            }
        };
        if backlog {
            return Ok(limit as u64);
        }
        self.inner.prune(now, limit).await
    }
}

#[tokio::test]
async fn store_failure_prevents_startup_and_cleanup_is_owned_until_shutdown() {
    let store = Arc::new(MonitoredStore::new());
    store.fail.store(true, Ordering::SeqCst);
    assert!(
        PluginHarness::new()
            .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
            .boot()
            .await
            .is_err()
    );
    store.fail.store(false, Ordering::SeqCst);
    let mut running = PluginHarness::new()
        .config_override("auth.stateful.cleanup_interval", "1s")
        .config_override("auth.stateful.health_check_failure_threshold", 1)
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot()
        .await
        .unwrap();
    assert!(running.state::<AuthSessions>().is_some());
    assert!(running.status::<AuthPlugin>().unwrap().ready);
    store.fail.store(true, Ordering::SeqCst);
    tokio::time::timeout(EVENT_LIMIT, async {
        while running.status::<AuthPlugin>().unwrap().ready {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    store.fail.store(false, Ordering::SeqCst);
    tokio::time::timeout(EVENT_LIMIT, async {
        while !running.status::<AuthPlugin>().unwrap().ready {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    running.shutdown().await.unwrap();
    drop(running);
    // 清理 task 经 guard 持有存储；shutdown 返回时它若还活着，同步的 drop 之后仍有这份引用，停机后就可能再清理。
    assert_eq!(
        Arc::strong_count(&store),
        1,
        "the cleanup task still held the store when shutdown returned"
    );
}

/// 卡住的存储清理在 stop 时立即放弃：drain 逐 plugin 等 managed task，等满期限会让其后的 Resident deactivate 拿不到预算。
#[tokio::test]
async fn a_stalled_cleanup_stops_with_the_plugin() {
    let store = Arc::new(MonitoredStore::new());
    store.stall.store(true, Ordering::SeqCst);
    let mut running = PluginHarness::new()
        .config_override("auth.stateful.cleanup_interval", "1s")
        .config_override("auth.stateful.operation_timeout", "60s")
        .shutdown_timeout(UNTESTED_DEADLINE)
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot()
        .await
        .unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        while store.cleanups.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    // 等满预算的 drain 会以 TaskTimeout 结束，停机成功即说明清理在 stop 时放弃。
    running
        .shutdown()
        .await
        .expect("the stalled cleanup held drain until the shutdown budget");
}

/// 清理失败后按短退避重试，存储恢复后 readiness 在远小于间隔的时间内回到 Ready。
#[tokio::test]
async fn failed_cleanup_retries_before_the_next_interval() {
    let store = Arc::new(MonitoredStore::new());
    let mut running = PluginHarness::new()
        .config_override("auth.stateful.cleanup_interval", "5s")
        .config_override("auth.stateful.health_check_failure_threshold", 1)
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot()
        .await
        .unwrap();
    store.fail.store(true, Ordering::SeqCst);
    tokio::time::timeout(EVENT_LIMIT, async {
        while running.status::<AuthPlugin>().unwrap().ready {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    store.fail.store(false, Ordering::SeqCst);
    let retry_or_interval = geometric_midpoint(Duration::from_secs(1), Duration::from_secs(5));
    tokio::time::timeout(retry_or_interval, async {
        while !running.status::<AuthPlugin>().unwrap().ready {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("恢复不应等满 5 秒间隔");
    running.shutdown().await.unwrap();
}

/// 降级后存储恢复由每秒一次的健康探测发现：清理仍在失败时 readiness 也回到 Ready，不靠下一次清理成功。
#[tokio::test]
async fn readiness_recovers_by_health_probe_while_cleanup_keeps_failing() {
    let store = Arc::new(MonitoredStore::new());
    let mut running = PluginHarness::new()
        .config_override("auth.stateful.cleanup_interval", "3s")
        .config_override("auth.stateful.health_check_failure_threshold", 1)
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot()
        .await
        .unwrap();
    store.fail.store(true, Ordering::SeqCst);
    tokio::time::timeout(EVENT_LIMIT, async {
        while running.status::<AuthPlugin>().unwrap().ready {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    // 清理失败从不计为健康，readiness 只能由健康探测的成功恢复。
    store.fail_prune.store(true, Ordering::SeqCst);
    store.fail.store(false, Ordering::SeqCst);
    tokio::time::timeout(EVENT_LIMIT, async {
        while !running.status::<AuthPlugin>().unwrap().ready {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    running.shutdown().await.unwrap();
}

/// 按 1s 间隔逐批消化 9 批要约 9s，上界必须明显短于它。
const BEFORE_NINE_INTERVALS: Duration = Duration::from_secs(3);

/// 删满一批时立即清理下一批，积压不按每个间隔一批消化。
#[tokio::test]
async fn full_cleanup_batches_continue_without_waiting_for_the_interval() {
    let store = Arc::new(MonitoredStore::new());
    store.full_batches.store(8, Ordering::SeqCst);
    let mut running = PluginHarness::new()
        .config_override("auth.stateful.cleanup_interval", "1s")
        .config_override("auth.stateful.cleanup_batch_size", 1)
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot()
        .await
        .unwrap();
    tokio::time::timeout(BEFORE_NINE_INTERVALS, async {
        while store.cleanups.load(Ordering::SeqCst) < 9 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(store.full_batches.load(Ordering::SeqCst), 0);
    running.shutdown().await.unwrap();
}

/// 追加 guard 的 `cleanup_interval` 独立生效，不随其他 guard 更短的间隔一起清理。
#[tokio::test]
async fn each_guard_cleans_up_on_its_own_interval() {
    let user = Arc::new(MonitoredStore::new());
    let admin = Arc::new(MonitoredStore::new());
    let auth = AuthPlugin::new()
        .with_store(user.clone(), super::accepting())
        .guard(
            AuthGuard::new("admin")
                .unwrap()
                .with_store(admin.clone(), super::accepting()),
        );
    let mut running = PluginHarness::new()
        .config_override("auth.stateful.cleanup_interval", "1s")
        .config_override("auth.stateful.health_check_failure_threshold", 1)
        .config_override("auth.guards.admin.stateful.cleanup_interval", "1h")
        .plugin(auth)
        .boot()
        .await
        .unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        while user.cleanups.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(admin.cleanups.load(Ordering::SeqCst), 0);

    user.fail.store(true, Ordering::SeqCst);
    tokio::time::timeout(EVENT_LIMIT, async {
        while running.status::<AuthPlugin>().unwrap().ready {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(admin.cleanups.load(Ordering::SeqCst), 0);
    running.shutdown().await.unwrap();
}
