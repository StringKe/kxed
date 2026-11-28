#![cfg_attr(
    not(any(feature = "storage-postgres", feature = "storage-mysql")),
    allow(dead_code)
)]

use sea_orm::DbErr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

static EPOCH: OnceLock<Instant> = OnceLock::new();
/// 最近一次只读报告距 `EPOCH` 的毫秒数加 1，0 表示从未报告。
static REPORTED: AtomicU64 = AtomicU64::new(0);

/// 记录数据库报告只读错误的时刻；主从切换后原主节点转为只读且 DNS 已切向新主节点时，归还连接时关闭该时刻之前建立的存量连接以触发重连解析。
pub(in crate::storage) fn observe(error: &DbErr) {
    if read_only(error) {
        REPORTED.fetch_max(elapsed().saturating_add(1), Ordering::AcqRel);
    }
}

/// 进程内所有连接池共用同一时刻：另一个池因此多关一次连接，只多一次重连。
pub(in crate::storage::sql) fn predates_report(age: Duration) -> bool {
    let reported = REPORTED.load(Ordering::Acquire).checked_sub(1);
    opened_before(reported, elapsed(), age)
}

fn opened_before(reported: Option<u64>, now: u64, age: Duration) -> bool {
    reported.is_some_and(|reported| now.saturating_sub(millis(age)) <= reported)
}

/// 识别服务端只读错误码（MySQL 1290/1836、PostgreSQL 25006）；排除本存储主动开启只读快照事务产生的 MySQL 1792。
#[cfg(any(feature = "storage-postgres", feature = "storage-mysql"))]
fn read_only(error: &DbErr) -> bool {
    use sea_orm::RuntimeErr;
    let (DbErr::Conn(RuntimeErr::SqlxError(error))
    | DbErr::Exec(RuntimeErr::SqlxError(error))
    | DbErr::Query(RuntimeErr::SqlxError(error))) = error
    else {
        return false;
    };
    let Some(database) = error.as_database_error() else {
        return false;
    };
    #[cfg(feature = "storage-mysql")]
    if let Some(mysql) = database.try_downcast_ref::<sea_orm::sqlx::mysql::MySqlDatabaseError>() {
        return matches!(mysql.number(), 1290 | 1836);
    }
    database.code().as_deref() == Some("25006")
}

#[cfg(not(any(feature = "storage-postgres", feature = "storage-mysql")))]
fn read_only(_: &DbErr) -> bool {
    false
}

fn elapsed() -> u64 {
    millis(EPOCH.get_or_init(Instant::now).elapsed())
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_connections_opened_before_the_report_are_closed() {
        let age = Duration::from_millis;
        assert!(!opened_before(None, 10_000, age(10_000)));
        assert!(opened_before(Some(5_000), 10_000, age(6_000)));
        assert!(opened_before(Some(5_000), 10_000, age(5_000)));
        assert!(!opened_before(Some(5_000), 10_000, age(4_999)));
        assert!(opened_before(Some(0), 10, age(u64::MAX)));
    }

    #[test]
    fn errors_without_a_read_only_database_code_are_not_reports() {
        let before = REPORTED.load(Ordering::Acquire);
        observe(&DbErr::Custom("read-only".into()));
        observe(&DbErr::RecordNotFound("1290".into()));
        assert_eq!(REPORTED.load(Ordering::Acquire), before);
    }
}
