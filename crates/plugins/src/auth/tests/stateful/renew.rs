use crate::auth::{
    AuthMetrics, AuthPrincipal, AuthStore, LoginOptions, SqlAuthStore, StatefulAuthConfig,
};
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::ExposeSecret;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, TransactionTrait};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

const REFUSE_RENEWAL: &str = "CREATE TRIGGER kxed_test_refuse_renewal BEFORE UPDATE OF last_seen_at ON kxed_auth_records BEGIN SELECT RAISE(ABORT, 'renewal refused'); END";

/// 活动时间按秒记录，同一秒内的认证不续期；等应用时钟走过 `seen` 这一秒。
async fn past_second(seen: i64) {
    let now = || {
        kxed_core::clock::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    };
    tokio::time::timeout(EVENT_LIMIT, async {
        while now() <= seen {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the app clock did not leave the issuing second");
}

/// 读取已确认记录有效后，续期写入失败只丢这一次活动时间并计数，认证照常成功。
#[tokio::test]
async fn a_failed_renewal_after_a_valid_read_still_authenticates() {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    SqlAuthStore::migrate(&database, super::TEXT_IDS)
        .await
        .unwrap();
    let store = Arc::new(SqlAuthStore::new(database.clone(), "renew").await.unwrap());
    let auth = super::sessions(store.clone(), StatefulAuthConfig::default());
    let token = auth
        .issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
        .await
        .unwrap();
    let issued_at = token.session.last_seen_at;
    database.execute_unprepared(REFUSE_RENEWAL).await.unwrap();

    let before = AuthMetrics::renew_failure_total();
    let later = issued_at + 10;
    let record = store
        .load(&token.session.id, later, true)
        .await
        .expect("a refused renewal must not fail the read")
        .expect("the record is still valid");
    assert_eq!(record.info.last_seen_at, issued_at);
    assert!(AuthMetrics::renew_failure_total() > before);

    past_second(issued_at).await;
    let before = AuthMetrics::renew_failure_total();
    let identity = auth
        .authenticate_token(token.token.expose_secret())
        .await
        .expect("a refused renewal must not fail authentication");
    assert_eq!(identity.subject(), "alice");
    assert!(AuthMetrics::renew_failure_total() > before);

    database
        .execute_unprepared("DROP TRIGGER kxed_test_refuse_renewal")
        .await
        .unwrap();
    let renewed = store
        .load(&token.session.id, later, true)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(renewed.info.last_seen_at, later);
    database.close().await.unwrap();
}

/// 两个上界都要短于驱动的 busy 等待：续期若一直等写锁，用例在这里失败。
const RENEWAL_GIVE_UP: Duration = Duration::from_secs(3);
const READ_CONNECTION: Duration = Duration::from_secs(1);

/// 写锁被占住时，超时的续期不能把连接池占满：认证读取仍在 1 秒内拿到连接。
#[tokio::test]
async fn stalled_renewals_leave_pool_connections_for_reads() {
    let name = format!("kxed-auth-renew-{}.sqlite", std::process::id());
    let path = std::env::temp_dir().join(name);
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let mut options = ConnectOptions::new(url.clone());
    options.max_connections(6).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    SqlAuthStore::migrate(&database, super::TEXT_IDS)
        .await
        .unwrap();
    let store = Arc::new(SqlAuthStore::new(database.clone(), "stall").await.unwrap());
    let auth = super::sessions(store.clone(), StatefulAuthConfig::default());
    let mut ids = Vec::new();
    for index in 0..20 {
        let principal = AuthPrincipal::new(format!("user-{index}"));
        let token = auth
            .issue_token(principal, LoginOptions::default())
            .await
            .unwrap();
        ids.push((token.session.id, token.session.last_seen_at));
    }
    let mut writer = ConnectOptions::new(url);
    writer.max_connections(1).sqlx_logging(false);
    let writer = Database::connect(writer).await.unwrap();
    writer.execute_unprepared("BEGIN IMMEDIATE").await.unwrap();

    let mut wave = tokio::task::JoinSet::new();
    for (id, issued) in ids.clone() {
        let store = store.clone();
        wave.spawn(async move { store.load(&id, issued + 10, true).await });
    }
    let loaded = tokio::time::timeout(RENEWAL_GIVE_UP, wave.join_all())
        .await
        .expect("renewals give up within their budget");
    assert!(loaded.iter().all(|record| matches!(record, Ok(Some(_)))));
    let (id, issued) = &ids[0];
    let read = tokio::time::timeout(READ_CONNECTION, store.load(id, issued + 20, false))
        .await
        .expect("a read still gets a pool connection while renewals are stalled");
    assert!(matches!(read, Ok(Some(_))));

    writer.execute_unprepared("ROLLBACK").await.unwrap();
    writer.close().await.unwrap();
    database.close().await.unwrap();
    std::fs::remove_file(path).unwrap();
}

const OPERATION: Duration = Duration::from_secs(1);

/// 读取等连接耗掉大半个 `operation_timeout` 后，续期只用剩余期限，卡住的写入不能把已确认的认证拖成 503。
#[tokio::test]
async fn a_slow_read_shrinks_the_renewal_budget_to_the_operation_deadline() {
    let name = format!("kxed-auth-renew-deadline-{}.sqlite", std::process::id());
    let path = std::env::temp_dir().join(name);
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let mut options = ConnectOptions::new(url.clone());
    options.max_connections(1).sqlx_logging(false);
    let database = Database::connect(options).await.unwrap();
    SqlAuthStore::migrate(&database, super::TEXT_IDS)
        .await
        .unwrap();
    let store = Arc::new(
        SqlAuthStore::new(database.clone(), "deadline")
            .await
            .unwrap(),
    );
    let config = StatefulAuthConfig {
        operation_timeout: OPERATION,
        ..StatefulAuthConfig::default()
    };
    let auth = super::sessions(store, config);
    let token = auth
        .issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
        .await
        .unwrap();
    past_second(token.session.last_seen_at).await;
    let mut writer = ConnectOptions::new(url);
    writer.max_connections(1).sqlx_logging(false);
    let writer = Database::connect(writer).await.unwrap();
    writer.execute_unprepared("BEGIN IMMEDIATE").await.unwrap();
    // 被测的就是 operation_timeout 内的续期预算：读取须超过 operation_timeout 减去 500ms 的续期预算才区分得出按整份预算续期，又须在 operation_timeout 内完成，窗口宽度固定等于续期预算。
    let held = database.begin().await.unwrap();
    let holder = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(700)).await;
        held.rollback().await.unwrap();
    });

    let before = AuthMetrics::renew_failure_total();
    let identity = auth
        .authenticate_token(token.token.expose_secret())
        .await
        .expect("a stalled renewal after a slow read must not exceed the operation timeout");
    assert_eq!(identity.subject(), "alice");
    assert!(AuthMetrics::renew_failure_total() > before);

    holder.await.unwrap();
    writer.execute_unprepared("ROLLBACK").await.unwrap();
    writer.close().await.unwrap();
    database.close().await.unwrap();
    std::fs::remove_file(path).unwrap();
}
