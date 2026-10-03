//! 登录失败的分桶计数。每个桶一行，一条 upsert 同时完成过期重置、计数与上限判断，
//! 多个进程共用同一文件时不会各自放行同一次尝试。

use super::FAILURE_WINDOW_SECONDS;
use crate::db::{self, Db};
use kxed::plugins::auth::sea_orm::DbErr;
use std::net::IpAddr;

/// 同一来源对同一账户。猜一个账户的密码最先撞上它。
pub const MAX_PAIR_FAILURES: i64 = 5;
/// 同一来源对全部账户。换着用户名猜也躲不开。
pub const MAX_SOURCE_FAILURES: i64 = 20;
/// 全部来源对同一账户。比单来源宽得多，分散来源的攻击才会碰到，单个来源锁不住别人的账户。
pub const MAX_ACCOUNT_FAILURES: i64 = 50;

pub fn source_bucket(source: Option<IpAddr>) -> String {
    match source {
        Some(ip) => format!("source:{ip}"),
        None => "source:unknown".to_owned(),
    }
}

pub fn pair_bucket(user: i64, source: Option<IpAddr>) -> String {
    format!("account:{user}:{}", source_bucket(source))
}

pub fn account_bucket(user: i64) -> String {
    format!("account:{user}")
}

pub fn reauth_bucket(user: i64) -> String {
    format!("reauth:{user}")
}

/// 校验前先占一次尝试额度：返回 false 就是限流。窗口已过的桶从 1 重新计数。
pub async fn reserve(db: &Db, bucket: &str, limit: i64) -> Result<bool, DbErr> {
    let sql = "INSERT INTO fly_login_limits (bucket, failures, window_start) VALUES (?1, 1, ?2) \
         ON CONFLICT(bucket) DO UPDATE SET \
         failures = CASE WHEN window_start + ?3 <= ?2 THEN 1 ELSE failures + 1 END, \
         window_start = CASE WHEN window_start + ?3 <= ?2 THEN ?2 ELSE window_start END \
         WHERE failures < ?4 OR window_start + ?3 <= ?2";
    let values = vec![
        bucket.into(),
        db::now().into(),
        FAILURE_WINDOW_SECONDS.into(),
        limit.into(),
    ];
    Ok(db::execute(db, sql, values).await? == 1)
}

/// 退回一次预占。成功登录用它而不是清零：攻击者用自己的账户登录成功不能抹掉同一来源的失败记录。
pub async fn refund(db: &Db, bucket: &str) -> Result<(), DbErr> {
    db::execute(
        db,
        "UPDATE fly_login_limits SET failures = MAX(failures - 1, 0) WHERE bucket = ?",
        vec![bucket.into()],
    )
    .await
    .map(drop)
}

pub async fn reset(db: &Db, bucket: &str) -> Result<(), DbErr> {
    db::execute(
        db,
        "DELETE FROM fly_login_limits WHERE bucket = ?",
        vec![bucket.into()],
    )
    .await
    .map(drop)
}

/// 窗口已过的行不再影响判断，删掉它们让表的大小跟着活跃来源数走。
pub async fn prune(db: &Db) -> Result<(), DbErr> {
    db::execute(
        db,
        "DELETE FROM fly_login_limits WHERE window_start + ? <= ?",
        vec![FAILURE_WINDOW_SECONDS.into(), db::now().into()],
    )
    .await
    .map(drop)
}
