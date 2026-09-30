use crate::{
    AuthMetrics, AuthPrincipal, AuthStore, LoginOptions, SqlAuthStore, StatefulAuthConfig,
};
use kxed_core::ExposeSecret;
use sea_orm::{ConnectOptions, ConnectionTrait, Database};
use std::sync::Arc;
use std::time::Duration;

const REFUSE_RENEWAL: &str = "CREATE TRIGGER kxed_test_refuse_renewal BEFORE UPDATE OF last_seen_at ON kxed_auth_records BEGIN SELECT RAISE(ABORT, 'renewal refused'); END";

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

    let before = AuthMetrics::renew_failures();
    let later = issued_at + 10;
    let record = store
        .load(&token.session.id, later, true)
        .await
        .expect("a refused renewal must not fail the read")
        .expect("the record is still valid");
    assert_eq!(record.info.last_seen_at, issued_at);
    assert!(AuthMetrics::renew_failures() > before);

    tokio::time::sleep(Duration::from_millis(1_100)).await;
    let before = AuthMetrics::renew_failures();
    let identity = auth
        .authenticate_token(token.token.expose_secret())
        .await
        .expect("a refused renewal must not fail authentication");
    assert_eq!(identity.subject(), "alice");
    assert!(AuthMetrics::renew_failures() > before);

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
