use crate::auth::{
    AuthAudit, AuthConfig, AuthError, AuthPlugin, AuthStore, LoginPolicy, MemoryAuthStore,
    RevokeScope, StoredAuthSession,
};
use kxed_core::plugin::PluginReadiness;
use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
use kxed_core::ConfigLoader;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// 开始观察后，每次健康探测记下此刻 readiness 是否为绿，即探测之前最后一轮清理或探测的结论。
#[derive(Default)]
pub(super) struct ProbedReadiness {
    readiness: OnceLock<PluginReadiness>,
    ready: AtomicUsize,
    degraded: AtomicUsize,
}

impl ProbedReadiness {
    pub(super) fn watch(&self, readiness: PluginReadiness) {
        assert!(self.readiness.set(readiness).is_ok());
    }

    pub(super) fn record(&self) {
        if let Some(readiness) = self.readiness.get() {
            let seen = if readiness.is_every_plugin_ready() {
                &self.ready
            } else {
                &self.degraded
            };
            seen.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// 等到观察开始后发生 `probes` 次探测，返回其中读到 readiness 为红的次数。
    pub(super) async fn degraded_within(&self, probes: usize) -> usize {
        let seen = || self.ready.load(Ordering::SeqCst) + self.degraded.load(Ordering::SeqCst);
        tokio::time::timeout(EVENT_LIMIT, async {
            while seen() < probes {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the cleanup failures were not followed by health probes");
        self.degraded.load(Ordering::SeqCst)
    }
}

/// `down` 让存储整体不可用；`prune_fails` 只让清理失败，健康探测照常成功。
#[derive(Default)]
struct FlakyStore {
    inner: Option<MemoryAuthStore>,
    down: AtomicBool,
    prune_fails: AtomicBool,
    cleanups: AtomicUsize,
    failed: AtomicUsize,
    probed: ProbedReadiness,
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
    async fn health(&self) -> Result<(), AuthError> {
        self.probed.record();
        self.outcome(self.down.load(Ordering::SeqCst))
    }
    async fn issue(
        &self,
        record: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        self.inner().issue(record, policy, limit, audit).await
    }
    async fn replace(
        &self,
        current: &str,
        record: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        self.inner().replace(current, record, audit).await
    }
    async fn rebind(&self, id: &str, from: &str, to: &str, now: i64) -> Result<bool, AuthError> {
        self.inner().rebind(id, from, to, now).await
    }
    async fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        self.inner().load(id, now, touch).await
    }
    async fn list(&self, subject: &str, now: i64) -> Result<Vec<StoredAuthSession>, AuthError> {
        self.inner().list(subject, now).await
    }
    async fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        self.inner().revoke(subject, scope, audit).await
    }
    async fn prune(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        self.cleanups.fetch_add(1, Ordering::SeqCst);
        let failing = self.down.load(Ordering::SeqCst) || self.prune_fails.load(Ordering::SeqCst);
        self.outcome(failing)?;
        self.inner().prune(now, limit).await
    }
}

/// 存储健康时偶发的清理失败由随后的健康探测抵消，readiness 不转红。
#[tokio::test]
async fn isolated_cleanup_failures_do_not_degrade_readiness() {
    let store = FlakyStore::new();
    store.prune_fails.store(true, Ordering::SeqCst);
    let mut running = PluginHarness::new()
        .config_override("auth.stateful.cleanup_interval", "1s")
        .config_override("auth.stateful.health_check_failure_threshold", 1)
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot()
        .await
        .unwrap();
    store.probed.watch(running.readiness());
    // 第一次探测读到的是首次清理失败之后的结论；阈值 1 下计入一次清理失败就会转红。
    assert_eq!(
        store.probed.degraded_within(2).await,
        0,
        "a cleanup failure answered by a healthy probe must not degrade readiness"
    );
    assert!(store.failed.load(Ordering::SeqCst) >= 2);
    assert!(running.status::<AuthPlugin>().unwrap().ready);
    running.shutdown().await.unwrap();
}

/// 若恢复也要连续成功达到阈值，按 1s 间隔要约 3s，上界必须短于它。
const BEFORE_THREE_INTERVALS: Duration = Duration::from_millis(2_500);

/// 存储整体不可用时，清理与探测连续失败达到 `health_check_failure_threshold` 才降级，一次成功即恢复。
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
fn health_check_failure_threshold_is_typed_and_bounded() {
    let load = |value: u32| {
        ConfigLoader::testing()
            .with_override(
                "auth.guards.admin.stateful.health_check_failure_threshold",
                value,
            )
            .unwrap()
            .load()
            .unwrap()
            .config::<AuthConfig>()
    };
    let defaults = ConfigLoader::testing().load().unwrap();
    let config = defaults.config::<AuthConfig>().unwrap();
    assert_eq!(config.stateful.health_check_failure_threshold, 3);
    assert_eq!(
        load(7)
            .unwrap()
            .stateful_of("admin")
            .health_check_failure_threshold,
        7
    );
    for rejected in [0, 101] {
        assert!(load(rejected).is_err(), "{rejected}");
    }
}

/// `server.role = web` 跳过 `auth-session-cleanup` 后台清理，且 `AuthReadinessGate` 保持就绪不失真。
#[tokio::test]
async fn web_role_skips_session_cleanup_and_keeps_readiness_healthy() {
    let store = FlakyStore::new();
    let mut running = PluginHarness::new()
        .state(kxed_core::ProcessRole::Web)
        .config_override("auth.stateful.cleanup_interval", "1s")
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot()
        .await
        .unwrap();
    assert!(running.status::<AuthPlugin>().unwrap().ready);
    assert!(running.readiness().is_every_plugin_ready());

    tokio::time::sleep(Duration::from_millis(1_300)).await;
    assert_eq!(
        store.cleanups.load(Ordering::SeqCst),
        0,
        "web role must not run auth-session-cleanup"
    );
    assert!(
        running.status::<AuthPlugin>().unwrap().ready,
        "skipping janitor in web role must not degrade or block readiness"
    );
    running.shutdown().await.unwrap();
}

/// `auth-session-cleanup` 在 worker 角色接入 `BackgroundDrain`：暂停期间不领新批，恢复后继续清理并追踪 `in_flight`。
#[tokio::test]
async fn worker_session_cleanup_respects_background_drain() {
    let store = FlakyStore::new();
    let mut running = PluginHarness::new()
        .state(kxed_core::ProcessRole::Worker)
        .config_override("auth.stateful.cleanup_interval", "1s")
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot()
        .await
        .unwrap();
    let drain = running
        .state::<kxed_core::plugin::BackgroundDrain>()
        .expect("harness installs BackgroundDrain");
    drain.begin_drain();

    tokio::time::sleep(Duration::from_millis(1_300)).await;
    assert_eq!(
        store.cleanups.load(Ordering::SeqCst),
        0,
        "draining must pause auth-session-cleanup batches"
    );
    assert_eq!(drain.in_flight(), 0);

    assert!(drain.cancel_drain());
    tokio::time::timeout(EVENT_LIMIT, async {
        while store.cleanups.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("resuming drain must allow auth-session-cleanup to run");
    assert_eq!(drain.in_flight(), 0);
    assert!(running.status::<AuthPlugin>().unwrap().ready);
    running.shutdown().await.unwrap();
}
