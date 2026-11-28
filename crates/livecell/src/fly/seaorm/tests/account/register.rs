//! 自助注册占登录同一份来源额度，并像登录一样先清掉窗口已过的计数行：只注册不登录的来源也不让限流表一直增长。

use super::{fixture, now, source, PASSWORD};
use crate::fly::account::{AccountError, AccountService, NewAccount};
use crate::fly::seaorm::account::tables::login_limit;
use crate::fly::seaorm::account::{FAILURE_WINDOW_SECONDS, MAX_SOURCE_FAILURES};
use sea_orm::{DatabaseConnection, EntityTrait, Set};

fn account(username: &str) -> NewAccount<'_> {
    NewAccount {
        username,
        display_name: username,
        password: PASSWORD,
    }
}

pub(super) async fn register_prunes_expired_rows_and_shares_the_login_source_quota(
    db: &DatabaseConnection,
) {
    let accounts = fixture(db).await.accounts;
    let stale = login_limit::ActiveModel {
        bucket: Set("source:198.51.100.1".to_owned()),
        failures: Set(MAX_SOURCE_FAILURES),
        window_start: Set(now() - FAILURE_WINDOW_SECONDS - 1),
    };
    login_limit::Entity::insert(stale).exec(db).await.unwrap();
    let erin = accounts.register(account("erin"), source(9)).await.unwrap();
    let rows = login_limit::Entity::find().all(db).await.unwrap();
    let buckets: Vec<&str> = rows.iter().map(|row| row.bucket.as_str()).collect();
    assert_eq!(buckets, ["source:192.0.2.9"], "the expired row is pruned");
    assert_eq!(
        rows[0].failures, 1,
        "a successful registration is not refunded"
    );
    assert!(erin.subject.parse::<i64>().is_ok());

    for _ in 1..MAX_SOURCE_FAILURES {
        let taken = accounts.register(account("erin"), source(9)).await;
        assert_eq!(taken.unwrap_err(), AccountError::UsernameTaken);
    }
    let limited = accounts.register(account("frank"), source(9)).await;
    assert_eq!(limited.unwrap_err(), AccountError::RateLimited);
    let login = accounts.login("alice", PASSWORD, source(9)).await;
    assert_eq!(login.unwrap_err(), AccountError::RateLimited);
    let other = accounts.register(account("frank"), source(10)).await;
    assert!(other.is_ok(), "{other:?}");
}
