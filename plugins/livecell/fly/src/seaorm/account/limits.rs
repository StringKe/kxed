//! 失败次数的分桶计数。每个桶一行；占额度是一条带上限条件的 UPDATE，命中的行一定被改写，
//! 受影响行数在各后端上都等于「放行」，多个进程并发尝试也不会越过上限。

use super::tables::{login_limit, user};
use super::{now, FAILURE_WINDOW_SECONDS};
use sea_orm::sea_query::{CaseStatement, Expr, ExprTrait};
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, Set};
use sha2::{Digest, Sha256};
use std::net::{IpAddr, Ipv6Addr};

/// 同一来源对同一用户名。猜一个账户的密码最先撞上它。
pub const MAX_PAIR_FAILURES: i64 = 5;
/// 同一来源对全部账户。换着用户名猜也躲不开。
pub const MAX_SOURCE_FAILURES: i64 = 20;
/// 全部来源对同一账户。到达后不整体锁账户，只放行本窗口内首次尝试这个账户的来源，
/// 分散来源撞满它也锁不住在新来源输入正确密码的真实用户。
pub const MAX_ACCOUNT_FAILURES: i64 = 50;
/// 同一账户的二次验证、TOTP 确认与已登录会话的密码复核各自的上限。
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

/// 按用户名摘要而不是账户 id 计：不存在的用户名也要在同一次数上被限流，否则 429 与 401 的差别会暴露账户是否存在。
/// 小写后再取摘要，MySQL 默认排序规则下大小写变体命中同一账户，不能各得一份额度。
fn name_digest(username: &str) -> String {
    const_hex::encode(Sha256::digest(username.to_lowercase().as_bytes()))
}

pub(super) fn pair_bucket(username: &str, source: Option<IpAddr>) -> String {
    format!("name:{}:{}", name_digest(username), source_bucket(source))
}

pub(super) fn account_bucket(user: i64) -> String {
    format!("account:{user}")
}

/// 不存在的用户名也有自己的账户维度计数，满额后的表现与真实账户一致。
pub(super) fn unknown_account_bucket(username: &str) -> String {
    format!("account-name:{}", name_digest(username))
}

pub(super) fn reauth_bucket(user: i64) -> String {
    format!("reauth:{user}")
}

/// 窗口已过的计数从 1 重新开始，否则加 1；SET 先写计数再写窗口，MySQL 按书写顺序求值也读到旧窗口。
fn counted<C: sea_orm::ColumnTrait>(failures: C, window: C, expired_before: i64) -> (Expr, Expr) {
    let expired = Expr::col(window).lte(expired_before);
    let failures = CaseStatement::new()
        .case(expired.clone(), Expr::val(1_i64))
        .finally(Expr::col(failures).add(1_i64));
    let window = CaseStatement::new()
        .case(expired, Expr::val(now()))
        .finally(Expr::col(window));
    (failures.into(), window.into())
}

/// 校验前先占一次尝试额度：返回 false 就是限流。
pub(super) async fn reserve<C: ConnectionTrait>(
    db: &C,
    bucket: &str,
    limit: i64,
) -> Result<bool, DbErr> {
    let fresh = login_limit::ActiveModel {
        bucket: Set(bucket.to_owned()),
        failures: Set(0),
        window_start: Set(now()),
    };
    login_limit::Entity::insert(fresh)
        .on_conflict_do_nothing()
        .exec_without_returning(db)
        .await?;
    let expired_before = now() - FAILURE_WINDOW_SECONDS;
    let (failures, window) = counted(
        login_limit::Column::Failures,
        login_limit::Column::WindowStart,
        expired_before,
    );
    let reserved = login_limit::Entity::update_many()
        .col_expr(login_limit::Column::Failures, failures)
        .col_expr(login_limit::Column::WindowStart, window)
        .filter(login_limit::Column::Bucket.eq(bucket))
        .filter(
            login_limit::Column::Failures
                .lt(limit)
                .or(login_limit::Column::WindowStart.lte(expired_before)),
        )
        .exec(db)
        .await?;
    Ok(reserved.rows_affected == 1)
}

/// 窗口内的计数，窗口已过或没有这一行时为 0。
pub(super) async fn failures<C: ConnectionTrait>(db: &C, bucket: &str) -> Result<i64, DbErr> {
    let expired_before = now() - FAILURE_WINDOW_SECONDS;
    let row = login_limit::Entity::find()
        .filter(login_limit::Column::Bucket.eq(bucket))
        .filter(login_limit::Column::WindowStart.gt(expired_before))
        .one(db)
        .await?;
    Ok(row.map_or(0, |row| row.failures))
}

/// 退回一次预占。成功登录用它而不是清零：攻击者用自己的账户登录成功不能抹掉同一来源的失败记录。
pub(super) async fn refund<C: ConnectionTrait>(db: &C, bucket: &str) -> Result<(), DbErr> {
    login_limit::Entity::update_many()
        .col_expr(
            login_limit::Column::Failures,
            Expr::col(login_limit::Column::Failures).sub(1_i64),
        )
        .filter(login_limit::Column::Bucket.eq(bucket))
        .filter(login_limit::Column::Failures.gt(0))
        .exec(db)
        .await
        .map(drop)
}

pub(super) async fn reset<C: ConnectionTrait>(db: &C, bucket: &str) -> Result<(), DbErr> {
    login_limit::Entity::delete_many()
        .filter(login_limit::Column::Bucket.eq(bucket))
        .exec(db)
        .await
        .map(drop)
}

/// 窗口已过的行不再影响判断，删掉它们让表的大小跟着活跃来源数走。
pub(super) async fn prune<C: ConnectionTrait>(db: &C) -> Result<(), DbErr> {
    let expired_before = now() - FAILURE_WINDOW_SECONDS;
    login_limit::Entity::delete_many()
        .filter(login_limit::Column::WindowStart.lte(expired_before))
        .exec(db)
        .await
        .map(drop)
}

/// 二次验证的失败计数放在账户行上：触发它要先知道密码，不存在按来源锁定别人的问题。
/// 带 `stamp` 时只在安全戳未变时占额度，挑战签发之后改过密码的旧挑战直接失效。
pub(super) async fn reserve_challenge<C: ConnectionTrait>(
    db: &C,
    id: i64,
    stamp: Option<&str>,
) -> Result<bool, DbErr> {
    let expired_before = now() - FAILURE_WINDOW_SECONDS;
    let (failures, window) = counted(
        user::Column::ChallengeFailures,
        user::Column::ChallengeWindow,
        expired_before,
    );
    let mut update = user::Entity::update_many()
        .col_expr(user::Column::ChallengeFailures, failures)
        .col_expr(user::Column::ChallengeWindow, window)
        .filter(user::Column::Id.eq(id))
        .filter(
            user::Column::ChallengeFailures
                .lt(MAX_CHALLENGE_FAILURES)
                .or(user::Column::ChallengeWindow.lte(expired_before)),
        );
    if let Some(stamp) = stamp {
        update = update.filter(user::Column::Stamp.eq(stamp));
    }
    Ok(update.exec(db).await?.rows_affected == 1)
}

pub(super) async fn release_challenge<C: ConnectionTrait>(db: &C, id: i64) -> Result<(), DbErr> {
    user::Entity::update_many()
        .col_expr(user::Column::ChallengeFailures, Expr::val(0_i64))
        .filter(user::Column::Id.eq(id))
        .exec(db)
        .await
        .map(drop)
}
