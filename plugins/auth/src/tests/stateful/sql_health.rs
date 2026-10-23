use super::readiness::ProbedReadiness;
use crate::stateful::store::timed::{StoreTimeouts, TimedAuthStore};
use crate::{
    AuthAudit, AuthError, AuthMetrics, AuthPlugin, AuthPrincipal, AuthStore, LoginOptions,
    LoginPolicy, RevokeScope, SharedAuthStore, SqlAuthStore, StatefulAuthConfig, StoredAuthSession,
    UnavailableCause,
};
use kxed_core::audit::AUDIT_COLUMNS;
use kxed_core::testing::RunningPluginHarness;
use sea_orm::{
    ConnAcquireErr, ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbErr,
    RuntimeErr, SqlxError,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 清理总是失败、其余调用交给 SQL 存储，让健康探测走真实的 `SqlAuthStore::health`。
struct FailingPrune {
    inner: SqlAuthStore,
    probed: ProbedReadiness,
}

impl AuthStore for FailingPrune {
    async fn health(&self) -> Result<(), AuthError> {
        self.probed.record();
        self.inner.health().await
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
    async fn prune(&self, _now: i64, _limit: usize) -> Result<u64, AuthError> {
        Err(AuthError::unavailable(UnavailableCause::StoreQuery))
    }
}

/// 内存 SQLite 里签发一条记录后把它的 body 改坏，返回存储与坏记录的 id 和签发时刻。
async fn store_with_corrupt_record() -> (DatabaseConnection, SqlAuthStore, String, i64) {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    SqlAuthStore::migrate(&database, super::TEXT_IDS)
        .await
        .unwrap();
    let store = SqlAuthStore::new(database.clone(), "health").await.unwrap();
    let auth = super::sessions(Arc::new(store.clone()), StatefulAuthConfig::default());
    let token = auth
        .issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
        .await
        .unwrap();
    database
        .execute_unprepared("UPDATE kxed_auth_records SET body = 'not a session record'")
        .await
        .unwrap();
    let issued_at = token.session.last_seen_at;
    (database, store, token.session.id, issued_at)
}

/// 一条坏记录不让存储判为不可用：插件照常启动，读到这条记录的认证按 store_corrupt 拒绝。
#[tokio::test]
async fn a_corrupt_record_does_not_fail_startup() {
    let (database, store, id, issued_at) = store_with_corrupt_record().await;
    store.health().await.unwrap();
    let mut running = super::harness()
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot()
        .await
        .expect("a corrupt record must not fail auth startup");

    let before = UnavailableCause::StoreCorrupt.unavailable_total();
    assert!(matches!(
        store.load(&id, issued_at, false).await,
        Err(AuthError::Unavailable)
    ));
    assert!(UnavailableCause::StoreCorrupt.unavailable_total() > before);
    running.shutdown().await.unwrap();
    database.close().await.unwrap();
}

/// 清理失败后的健康探测在坏记录存在时仍成功，readiness 不因清理退避而转红。
#[tokio::test]
async fn health_probes_answer_despite_a_corrupt_record() {
    let (database, store, _, _) = store_with_corrupt_record().await;
    let store = Arc::new(FailingPrune {
        inner: store,
        probed: ProbedReadiness::default(),
    });
    let mut running = super::harness()
        .config_override("auth.stateful.cleanup_interval", "1s")
        .config_override("auth.stateful.health_check_failure_threshold", 1)
        .plugin(AuthPlugin::new().with_store(store.clone(), super::accepting()))
        .boot()
        .await
        .unwrap();
    store.probed.watch(running.readiness());
    // 第一次探测读到的是清理失败之后的结论，其后每次读到的是上一次探测之后的结论。
    assert_eq!(
        store.probed.degraded_within(3).await,
        0,
        "a corrupt record made the health probe fail"
    );
    assert!(running.status::<AuthPlugin>().unwrap().ready);
    running.shutdown().await.unwrap();
    database.close().await.unwrap();
}

/// 单连接内存 SQLite 上启动 plugin，清理每秒到期、存储调用 1 秒超时。
async fn single_connection_store() -> (DatabaseConnection, RunningPluginHarness) {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    SqlAuthStore::migrate(&database, super::TEXT_IDS)
        .await
        .unwrap();
    let store = SqlAuthStore::new(database.clone(), "pool").await.unwrap();
    let running = super::harness()
        .config_override("auth.stateful.cleanup_interval", "1s")
        .config_override("auth.stateful.operation_timeout", "1s")
        .plugin(AuthPlugin::new().with_store(store, super::accepting()))
        .boot()
        .await
        .unwrap();
    (database, running)
}

/// 业务池被占满时清理与探测都取不到连接，探测连接应答正常：readiness 不转红，只计 pool_exhausted。
#[tokio::test]
async fn a_saturated_pool_keeps_readiness_while_the_probe_connection_answers() {
    let (database, mut running) = single_connection_store().await;
    let held = database
        .get_sqlite_connection_pool()
        .acquire()
        .await
        .unwrap();
    let started = AuthMetrics::store_pool_exhaustion_total();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while AuthMetrics::store_pool_exhaustion_total() < started + 2 {
            assert!(
                running.status::<AuthPlugin>().unwrap().ready,
                "a saturated business pool degraded readiness"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("health probes must fall back to the probe connection");
    drop(held);
    running.shutdown().await.unwrap();
    database.close().await.unwrap();
}

/// 业务池占满且存储本身不可读时，探测连接的失败照常计入，连续失败达到阈值后 readiness 降级。
#[tokio::test]
async fn a_saturated_pool_over_a_broken_store_still_degrades() {
    let (database, mut running) = single_connection_store().await;
    database
        .execute_unprepared("DROP TABLE kxed_auth_subjects")
        .await
        .unwrap();
    let held = database
        .get_sqlite_connection_pool()
        .acquire()
        .await
        .unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while running.status::<AuthPlugin>().unwrap().ready {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a store the probe connection cannot read must degrade readiness");
    drop(held);
    running.shutdown().await.unwrap();
    database.close().await.unwrap();
}

fn query(error: SqlxError) -> DbErr {
    DbErr::Query(RuntimeErr::SqlxError(Arc::new(error)))
}

/// 主备切换或代理重置后借出的空闲死连接以 RST、EOF 快速失败，只说明这一条连接已死，交探测连接复查；
/// 取连接超时走计 pool_exhausted 的那条复查，池已关闭与语句错误直接计为失败。
#[test]
fn a_dead_pooled_connection_is_rechecked_by_the_probe_connection() {
    use std::io::ErrorKind;
    for kind in [
        ErrorKind::ConnectionReset,
        ErrorKind::UnexpectedEof,
        ErrorKind::BrokenPipe,
    ] {
        let error = query(SqlxError::Io(kind.into()));
        assert!(
            SqlAuthStore::rechecks_connection_failure(&error),
            "{kind:?}"
        );
    }
    for error in [
        DbErr::Exec(RuntimeErr::SqlxError(Arc::new(SqlxError::WorkerCrashed))),
        DbErr::Conn(RuntimeErr::Internal("connect".to_owned())),
    ] {
        assert!(
            SqlAuthStore::rechecks_connection_failure(&error),
            "{error:?}"
        );
    }
    for error in [
        DbErr::ConnectionAcquire(ConnAcquireErr::Timeout),
        DbErr::ConnectionAcquire(ConnAcquireErr::ConnectionClosed),
        query(SqlxError::PoolTimedOut),
        query(SqlxError::PoolClosed),
        query(SqlxError::RowNotFound),
        DbErr::Query(RuntimeErr::Internal("syntax".to_owned())),
    ] {
        assert!(
            !SqlAuthStore::rechecks_connection_failure(&error),
            "{error:?}"
        );
    }
}

static TRAP_ARMED: AtomicBool = AtomicBool::new(false);
static TRAP_OPEN: AtomicBool = AtomicBool::new(false);

/// 布下后第一次比较卡住所在连接的 worker 线程直到用例结束，模拟单条连接的对端不再应答而存储本身已恢复。
fn trap(left: &str, right: &str) -> std::cmp::Ordering {
    if TRAP_ARMED.swap(false, Ordering::SeqCst) {
        while !TRAP_OPEN.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    left.cmp(right)
}

/// 复查被外层期限打断后，探测连接的归还检查在期限内硬关闭卡住的连接，存储恢复时下一次复查成功。
#[tokio::test]
async fn a_recheck_cut_by_the_deadline_succeeds_once_the_store_recovers() {
    // 内存库的 shared cache 下卡住的 worker 持有 btree 互斥，新连接也读不了，所以用文件库。
    let path = std::env::temp_dir().join(format!("kxed-auth-probe-{}.db", std::process::id()));
    let mut options = ConnectOptions::new(format!("sqlite:{}?mode=rwc", path.display()));
    options.max_connections(1).sqlx_logging(false);
    options.map_sqlx_sqlite_opts(|sqlite| sqlite.collation("trap", trap));
    let database = Database::connect(options).await.unwrap();
    SqlAuthStore::migrate(&database, super::TEXT_IDS)
        .await
        .unwrap();
    let audit = AUDIT_COLUMNS
        .map(|column| format!(", {column} TEXT"))
        .concat();
    for statement in [
        "DROP TABLE kxed_auth_subjects".to_owned(),
        format!(
            "CREATE TABLE kxed_auth_subjects (namespace TEXT COLLATE trap, account TEXT{audit})"
        ),
        "INSERT INTO kxed_auth_subjects (namespace, account) VALUES ('probe', 'alice')".to_owned(),
    ] {
        database.execute_unprepared(&statement).await.unwrap();
    }
    let store = TimedAuthStore {
        inner: SharedAuthStore::new(SqlAuthStore::new(database.clone(), "probe").await.unwrap()),
        timeout: Duration::from_secs(1),
        timeouts: Arc::new(StoreTimeouts::default()),
    };
    let held = database
        .get_sqlite_connection_pool()
        .acquire()
        .await
        .unwrap();

    TRAP_ARMED.store(true, Ordering::SeqCst);
    assert!(matches!(store.health().await, Err(AuthError::Unavailable)));
    assert!(
        !TRAP_ARMED.load(Ordering::SeqCst),
        "the recheck never reached the probe connection"
    );
    let recovered = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while store.health().await.is_err() {}
    })
    .await;

    TRAP_OPEN.store(true, Ordering::SeqCst);
    drop(held);
    drop(store);
    database.close().await.unwrap();
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut file = path.clone().into_os_string();
        file.push(suffix);
        if let Err(error) = std::fs::remove_file(file) {
            assert_eq!(error.kind(), std::io::ErrorKind::NotFound, "{error}");
        }
    }
    assert!(
        recovered.is_ok(),
        "a recheck cut by the deadline left the probe connection stuck in its release ping"
    );
}
