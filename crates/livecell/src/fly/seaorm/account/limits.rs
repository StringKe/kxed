//! 失败次数的分桶计数。每个桶一行；占额度是一条带上限条件的 UPDATE，命中的行一定被改写，受影响行数在各后端上都等于「放行」，多个进程并发尝试也不会越过上限。

use super::tables::{decode_row, AccountTables, LoginLimitCol, LoginLimitRow, UserCol};
use super::{now, FAILURE_WINDOW_SECONDS};
use sea_orm::sea_query::{CaseStatement, Expr, ExprTrait, OnConflict, Query};
use sea_orm::{ConnectionTrait, DbErr};
use sha2::{Digest, Sha256};
use std::net::{IpAddr, Ipv6Addr};

/// 同一来源对同一标识。猜一个账户的密码最先撞上它。
pub const MAX_PAIR_FAILURES: i64 = 5;
/// 同一来源对全部账户。换着标识猜也躲不开。
pub const MAX_SOURCE_FAILURES: i64 = 20;
/// 全部来源对同一账户。到达后不整体锁账户，只放行本窗口内首次尝试这个账户的来源，分散来源撞满它也锁不住在新来源输入正确密码的真实用户。
pub const MAX_ACCOUNT_FAILURES: i64 = 50;
/// 同一账户的两步验证、TOTP 确认与已登录会话的密码复核各自的上限。
pub const MAX_CHALLENGE_FAILURES: i64 = 5;

/// IPv6 按 /64 计数：一台主机通常独占一个 /64，按完整地址计会被随机后缀绕过，也能换后缀耗尽账户额度。
pub(super) fn source_bucket(source: Option<IpAddr>) -> String {
    match source.map(|ip| ip.to_canonical()) {
        Some(IpAddr::V6(ip)) => {
            let prefix = Ipv6Addr::from(u128::from(ip) & !u128::from(u64::MAX));
            format!("source:{prefix}/64")
        }
        Some(ip) => format!("source:{ip}"),
        None => "source:unknown".to_owned(),
    }
}

fn name_digest(normalized: &str) -> String {
    const_hex::encode(Sha256::digest(normalized.as_bytes()))
}

pub(super) fn pair_bucket(username: &str, source: Option<IpAddr>) -> String {
    format!("name:{}:{}", name_digest(username), source_bucket(source))
}

pub(super) fn account_bucket(user: i64) -> String {
    format!("account:{user}")
}

/// 不存在的标识也有自己的账户维度计数，满额后的表现与真实账户一致。
pub(super) fn unknown_account_bucket(username: &str) -> String {
    format!("account-name:{}", name_digest(username))
}

pub(super) fn reauth_bucket(user: i64) -> String {
    format!("reauth:{user}")
}

/// 窗口已过的计数从 1 重新开始，否则加 1；SET 先写计数再写窗口，MySQL 按书写顺序求值仍读到更新前窗口。
fn counted<C: sea_orm::sea_query::IntoColumnRef + Copy>(
    failures: C,
    window: C,
    expired_before: i64,
) -> (Expr, Expr) {
    let expired = Expr::col(window).lte(expired_before);
    let failures = CaseStatement::new()
        .case(expired.clone(), Expr::val(1_i64))
        .finally(Expr::col(failures).add(1_i64));
    let window = CaseStatement::new()
        .case(expired, Expr::val(now()))
        .finally(Expr::col(window));
    (failures.into(), window.into())
}

fn initialize_bucket(tables: &AccountTables, bucket: &str) -> sea_orm::sea_query::InsertStatement {
    let mut insert = Query::insert();
    insert
        .into_table(tables.login_limits_iden())
        .columns([
            LoginLimitCol::Bucket,
            LoginLimitCol::Failures,
            LoginLimitCol::WindowStart,
        ])
        .values_panic([bucket.into(), 0_i64.into(), now().into()])
        .on_conflict(
            OnConflict::column(LoginLimitCol::Bucket)
                .do_nothing_on([LoginLimitCol::Bucket])
                .to_owned(),
        );
    insert
}

/// 校验前先占一次尝试额度：返回 false 就是限流。
pub(super) async fn reserve<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
    bucket: &str,
    limit: i64,
) -> Result<bool, DbErr> {
    db.execute(&initialize_bucket(tables, bucket)).await?;

    let expired_before = now() - FAILURE_WINDOW_SECONDS;
    let (failures, window) = counted(
        LoginLimitCol::Failures,
        LoginLimitCol::WindowStart,
        expired_before,
    );
    let mut update = Query::update();
    update
        .table(tables.login_limits_iden())
        .value(LoginLimitCol::Failures, failures)
        .value(LoginLimitCol::WindowStart, window)
        .and_where(Expr::col(LoginLimitCol::Bucket).eq(bucket))
        .and_where(
            Expr::col(LoginLimitCol::Failures)
                .lt(limit)
                .or(Expr::col(LoginLimitCol::WindowStart).lte(expired_before)),
        );
    let reserved = db.execute(&update).await?;
    Ok(reserved.rows_affected() == 1)
}

/// 窗口内的计数，窗口已过或没有这一行时为 0。
pub(super) async fn failures<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
    bucket: &str,
) -> Result<i64, DbErr> {
    let expired_before = now() - FAILURE_WINDOW_SECONDS;
    let query = Query::select()
        .columns([
            LoginLimitCol::Bucket,
            LoginLimitCol::Failures,
            LoginLimitCol::WindowStart,
        ])
        .from(tables.login_limits_iden())
        .and_where(Expr::col(LoginLimitCol::Bucket).eq(bucket))
        .and_where(Expr::col(LoginLimitCol::WindowStart).gt(expired_before))
        .to_owned();
    let row = db
        .query_one(&query)
        .await?
        .map(decode_row::<LoginLimitRow>)
        .transpose()?;
    Ok(row.map_or(0, |row| row.failures))
}

/// 退回一次预占。成功登录用它而不是清零：攻击者用自己的账户登录成功不能抹掉同一来源的失败记录。
pub(super) async fn refund<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
    bucket: &str,
) -> Result<(), DbErr> {
    let mut update = Query::update();
    update
        .table(tables.login_limits_iden())
        .value(
            LoginLimitCol::Failures,
            Expr::col(LoginLimitCol::Failures).sub(1_i64),
        )
        .and_where(Expr::col(LoginLimitCol::Bucket).eq(bucket))
        .and_where(Expr::col(LoginLimitCol::Failures).gt(0_i64));
    db.execute(&update).await.map(drop)
}

pub(super) async fn reset<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
    bucket: &str,
) -> Result<(), DbErr> {
    let mut delete = Query::delete();
    delete
        .from_table(tables.login_limits_iden())
        .and_where(Expr::col(LoginLimitCol::Bucket).eq(bucket));
    db.execute(&delete).await.map(drop)
}

/// 窗口已过的行不影响判断，删掉它们让表的大小跟着活跃来源数走。
pub(super) async fn prune<C: ConnectionTrait>(db: &C, tables: &AccountTables) -> Result<(), DbErr> {
    let expired_before = now() - FAILURE_WINDOW_SECONDS;
    let mut delete = Query::delete();
    delete
        .from_table(tables.login_limits_iden())
        .and_where(Expr::col(LoginLimitCol::WindowStart).lte(expired_before));
    db.execute(&delete).await.map(drop)
}

/// 两步验证的失败计数放在账户行上：触发它要先知道密码，不存在按来源锁定别人的问题。
/// 带 `stamp` 时只在安全戳未变时占额度，挑战签发之后改过密码时原挑战直接失效。
pub(super) async fn reserve_challenge<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
    id: i64,
    stamp: Option<&str>,
) -> Result<bool, DbErr> {
    let expired_before = now() - FAILURE_WINDOW_SECONDS;
    let (failures, window) = counted(
        UserCol::ChallengeFailures,
        UserCol::ChallengeWindow,
        expired_before,
    );
    let mut update = Query::update();
    update
        .table(tables.users_iden())
        .value(UserCol::ChallengeFailures, failures)
        .value(UserCol::ChallengeWindow, window)
        .and_where(Expr::col(UserCol::Id).eq(id))
        .and_where(
            Expr::col(UserCol::ChallengeFailures)
                .lt(MAX_CHALLENGE_FAILURES)
                .or(Expr::col(UserCol::ChallengeWindow).lte(expired_before)),
        );
    if let Some(stamp) = stamp {
        update.and_where(Expr::col(UserCol::Stamp).eq(stamp));
    }
    Ok(db.execute(&update).await?.rows_affected() == 1)
}

pub(super) async fn release_challenge<C: ConnectionTrait>(
    db: &C,
    tables: &AccountTables,
    id: i64,
) -> Result<(), DbErr> {
    let mut update = Query::update();
    update
        .table(tables.users_iden())
        .value(UserCol::ChallengeFailures, 0_i64)
        .and_where(Expr::col(UserCol::Id).eq(id));
    db.execute(&update).await.map(drop)
}

#[test]
fn bucket_initialization_preserves_existing_counts_in_each_dialect() {
    use sea_orm::DbBackend;

    for prefix in ["app", "tenant_b"] {
        let tables = AccountTables::with_prefix(prefix).unwrap();
        for bucket in ["account:7", "source:127.0.0.1", "pair:a"] {
            let insert = initialize_bucket(&tables, bucket);
            let mysql = DbBackend::MySql.build(&insert).sql;
            assert!(
                mysql.contains("ON DUPLICATE KEY UPDATE `bucket` = `bucket`"),
                "{mysql}"
            );
            for backend in [DbBackend::Postgres, DbBackend::Sqlite] {
                let sql = backend.build(&insert).sql;
                assert!(sql.contains("ON CONFLICT (\"bucket\") DO NOTHING"), "{sql}");
            }
        }
    }
}
