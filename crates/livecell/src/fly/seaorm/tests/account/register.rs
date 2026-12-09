//! 自助注册占登录同一份来源额度，并像登录一样先清掉窗口已过的计数行：只注册不登录的来源也不让限流表一直增长。

use super::{fixture, now, source, test_tables, PASSWORD};
use crate::fly::account::{AccountError, AccountService, NewAccount};
use crate::fly::seaorm::account::tables::{decode_row, LoginLimitCol, LoginLimitRow};
use crate::fly::seaorm::account::{FAILURE_WINDOW_SECONDS, MAX_SOURCE_FAILURES};
use sea_orm::sea_query::Query;
use sea_orm::{ConnectionTrait, DatabaseConnection};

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
    let tables = test_tables();
    let mut insert = Query::insert();
    insert
        .into_table(tables.login_limits_iden())
        .columns([
            LoginLimitCol::Bucket,
            LoginLimitCol::Failures,
            LoginLimitCol::WindowStart,
        ])
        .values_panic([
            "source:198.51.100.1".into(),
            MAX_SOURCE_FAILURES.into(),
            (now() - FAILURE_WINDOW_SECONDS - 1).into(),
        ]);
    db.execute(&insert).await.unwrap();
    let erin = accounts.register(account("erin"), source(9)).await.unwrap();
    let select = Query::select()
        .columns([
            LoginLimitCol::Bucket,
            LoginLimitCol::Failures,
            LoginLimitCol::WindowStart,
        ])
        .from(tables.login_limits_iden())
        .to_owned();
    let rows: Vec<LoginLimitRow> = db
        .query_all(&select)
        .await
        .unwrap()
        .into_iter()
        .map(|row| decode_row(row).unwrap())
        .collect();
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
