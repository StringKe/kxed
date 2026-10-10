use crate::{
    AuthAudit, AuthError, AuthFuture, AuthGuard, AuthPlugin, AuthSessions, AuthStore, LoginPolicy,
    MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed_core::testing::{geometric_midpoint, PluginHarness, EVENT_LIMIT, UNTESTED_DEADLINE};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

struct MonitoredStore {
    inner: MemoryAuthStore,
    fail: AtomicBool,
    stall: AtomicBool,
    cleanups: AtomicUsize,
    full_batches: AtomicUsize,
}

impl MonitoredStore {
    fn new() -> Self {
        Self {
            inner: MemoryAuthStore::new(16).unwrap(),
            fail: AtomicBool::new(false),
            stall: AtomicBool::new(false),
            cleanups: AtomicUsize::new(0),
            full_batches: AtomicUsize::new(0),
        }
    }
}

impl AuthStore for MonitoredStore {
    fn health(&self) -> AuthFuture<'_, ()> {
        Box::pin(async {
            if self.fail.load(Ordering::SeqCst) {
                Err(AuthError::Unavailable)
            } else {
                self.inner.health().await
            }
        })
    }
    fn issue<'a>(
        &'a self,
        record: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, ()> {
        self.inner.issue(record, policy, limit, audit)
    }
    fn replace<'a>(
        &'a self,
        current: &'a str,
        record: StoredAuthSession,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, bool> {
        self.inner.replace(current, record, audit)
    }
    fn rebind<'a>(
        &'a self,
        id: &'a str,
        from: &'a str,
        to: &'a str,
        now: i64,
    ) -> AuthFuture<'a, bool> {
        self.inner.rebind(id, from, to, now)
    }
    fn load<'a>(
        &'a self,
        id: &'a str,
        now: i64,
        touch: bool,
    ) -> AuthFuture<'a, Option<StoredAuthSession>> {
        self.inner.load(id, now, touch)
    }
    fn list<'a>(&'a self, subject: &'a str, now: i64) -> AuthFuture<'a, Vec<StoredAuthSession>> {
        self.inner.list(subject, now)
    }
    fn revoke<'a>(
        &'a self,
        subject: &'a str,
        scope: RevokeScope,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, u64> {
        self.inner.revoke(subject, scope, audit)
    }
    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
        Box::pin(async move {
            self.cleanups.fetch_add(1, Ordering::SeqCst);
            if self.stall.load(Ordering::SeqCst) {
                std::future::pending::<()>().await;
            }
            self.health().await?;
            let backlog =
                self.full_batches
                    .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                        left.checked_sub(1)
                    });
            if backlog.is_ok() {
                return Ok(limit as u64);
            }
            self.inner.prune(now, limit).await
        })
    }
}

#[tokio::test]
async fn store_failure_prevents_startup_and_cleanup_is_owned_until_shutdown() {
    let store = Arc::new(MonitoredStore::new());
    store.fail.store(true, Ordering::SeqCst);
    assert!(PluginHarness::new()
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot()
        .await
        .is_err());
    store.fail.store(false, Ordering::SeqCst);
    let mut running = PluginHarness::new()
        .config_override("auth.stateful.cleanup_interval", "1s")
        .config_override("auth.stateful.health_failure_threshold", 1)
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
    let count = store.cleanups.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    assert_eq!(store.cleanups.load(Ordering::SeqCst), count);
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

    let started = std::time::Instant::now();
    let result = running.shutdown().await;
    let elapsed = started.elapsed();
    // 立即放弃没有声明期限，上界取停机预算的五分之一，与等满预算区分。
    assert!(
        elapsed < UNTESTED_DEADLINE / 5,
        "the stalled cleanup held drain for {elapsed:?}; {result:?}"
    );
    result.unwrap();
}

/// 清理失败后按短退避重试，存储恢复后 readiness 在远小于间隔的时间内回到 Ready。
#[tokio::test]
async fn failed_cleanup_retries_before_the_next_interval() {
    let store = Arc::new(MonitoredStore::new());
    let mut running = PluginHarness::new()
        .config_override("auth.stateful.cleanup_interval", "5s")
        .config_override("auth.stateful.health_failure_threshold", 1)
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

/// 清理退避已涨到间隔后，存储恢复由每秒一次的健康探测发现，不等下一次清理重试。
#[tokio::test]
async fn readiness_recovers_by_health_probe_after_backoff_reaches_the_interval() {
    let store = Arc::new(MonitoredStore::new());
    let mut running = PluginHarness::new()
        .config_override("auth.stateful.cleanup_interval", "3s")
        .config_override("auth.stateful.health_failure_threshold", 1)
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
    // 清理在失败后 1 秒、3 秒重试，之后按 3 秒间隔；降级发生在第一次重试时，此刻下一次清理还在约 2.5 秒之后。
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    // 恢复前后清理计数不变，证明恢复来自健康探测而不是下一次清理。
    let cleanups = store.cleanups.load(Ordering::SeqCst);
    store.fail.store(false, Ordering::SeqCst);
    tokio::time::timeout(EVENT_LIMIT, async {
        while !running.status::<AuthPlugin>().unwrap().ready {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(store.cleanups.load(Ordering::SeqCst), cleanups);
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
        .config_override("auth.stateful.health_failure_threshold", 1)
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
