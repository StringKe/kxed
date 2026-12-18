use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[cfg(feature = "seaorm-mysql")]
use super::release::{Released, TIDB_RESET_SNAPSHOT_SQL};

static EPOCH: OnceLock<Instant> = OnceLock::new();
static GLOBAL_STATE: MysqlReleaseState = MysqlReleaseState::new();

/// 追踪 MySQL / TiDB 连接池归还快速路径所需的最小会话脏状态。
/// 正常干净查询不触发任何状态写入，归还路径仅做原子读即可走 0 RTT 快速路径。
pub(crate) struct MysqlReleaseState {
    active_tidb_snapshots: AtomicUsize,
    /// 最近一次发生 `tidb_snapshot` 未确认复位就退出作用域的时刻（相对 `EPOCH` 的毫秒数 + 1，0 表示从未泄漏）。
    leaked_tidb_snapshot_ms: AtomicU64,
    /// 外部超时取消 `ping()` 等无 `waiting` 登记操作后，需要执行一次回包序号校验的剩余次数。
    pending_reply_sync_checks: AtomicUsize,
}

impl MysqlReleaseState {
    pub(crate) const fn new() -> Self {
        Self {
            active_tidb_snapshots: AtomicUsize::new(0),
            leaked_tidb_snapshot_ms: AtomicU64::new(0),
            pending_reply_sync_checks: AtomicUsize::new(0),
        }
    }

    pub(crate) fn enter_tidb_snapshot(&self) -> TidbSnapshotDirtyGuard<'_> {
        self.active_tidb_snapshots.fetch_add(1, Ordering::AcqRel);
        TidbSnapshotDirtyGuard {
            state: self,
            armed: true,
        }
    }

    #[cfg_attr(not(feature = "seaorm-mysql"), allow(dead_code))]
    pub(crate) fn has_active_tidb_snapshot(&self) -> bool {
        self.active_tidb_snapshots.load(Ordering::Acquire) > 0
    }

    pub(crate) fn record_tidb_snapshot_leak(&self) {
        self.leaked_tidb_snapshot_ms
            .fetch_max(elapsed_ms().saturating_add(1), Ordering::AcqRel);
    }

    #[cfg_attr(not(feature = "seaorm-mysql"), allow(dead_code))]
    pub(crate) fn predates_tidb_snapshot_leak(&self, age: Duration) -> bool {
        let leaked = self
            .leaked_tidb_snapshot_ms
            .load(Ordering::Acquire)
            .checked_sub(1);
        opened_before(leaked, elapsed_ms(), age)
    }

    pub(crate) fn mark_reply_sync_check(&self) {
        self.pending_reply_sync_checks
            .fetch_add(1, Ordering::AcqRel);
    }

    #[cfg_attr(not(feature = "seaorm-mysql"), allow(dead_code))]
    pub(crate) fn take_reply_sync_check(&self) -> bool {
        let mut current = self.pending_reply_sync_checks.load(Ordering::Acquire);
        while current > 0 {
            match self.pending_reply_sync_checks.compare_exchange_weak(
                current,
                current - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(observed) => current = observed,
            }
        }
        false
    }
}

pub(crate) fn global_mysql_release_state() -> &'static MysqlReleaseState {
    &GLOBAL_STATE
}

/// 会话级 `tidb_snapshot` 脏状态 RAII 守卫。
/// 必须在发送 `SET SESSION tidb_snapshot = '...'` 之前创建；
/// 仅在 `SET SESSION tidb_snapshot = ''` 确认成功后调用 `mark_clean`，否则丢弃时记录泄漏以触发旧连接清理与关闭。
pub(crate) struct TidbSnapshotDirtyGuard<'a> {
    state: &'a MysqlReleaseState,
    armed: bool,
}

#[cfg_attr(not(feature = "rollups"), allow(dead_code))]
impl TidbSnapshotDirtyGuard<'static> {
    pub(crate) fn enter() -> Self {
        global_mysql_release_state().enter_tidb_snapshot()
    }
}

#[cfg_attr(not(feature = "rollups"), allow(dead_code))]
impl TidbSnapshotDirtyGuard<'_> {
    pub(crate) fn mark_clean(&mut self) {
        if self.armed {
            self.armed = false;
            self.state
                .active_tidb_snapshots
                .fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl Drop for TidbSnapshotDirtyGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.armed = false;
            self.state.record_tidb_snapshot_leak();
            self.state
                .active_tidb_snapshots
                .fetch_sub(1, Ordering::AcqRel);
        }
    }
}

#[cfg_attr(not(feature = "seaorm-mysql"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MysqlReleaseInput {
    pub(crate) is_tidb: bool,
    pub(crate) writable: bool,
    pub(crate) in_transaction: bool,
    pub(crate) had_pending_write: bool,
    pub(crate) was_interrupted: bool,
    pub(crate) tidb_snapshot_active: bool,
    pub(crate) tidb_snapshot_leaked: bool,
    pub(crate) pending_sync_check: bool,
}

#[cfg_attr(not(feature = "seaorm-mysql"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MysqlReleasePlan {
    pub(crate) rollback: bool,
    pub(crate) reset_tidb_snapshot: bool,
    pub(crate) close_after_reset: bool,
    pub(crate) check_sequence: bool,
    pub(crate) check_read_only: bool,
}

#[cfg_attr(not(feature = "seaorm-mysql"), allow(dead_code))]
impl MysqlReleasePlan {
    pub(crate) const fn is_fast_clean(self) -> bool {
        !self.rollback
            && !self.reset_tidb_snapshot
            && !self.close_after_reset
            && !self.check_sequence
            && !self.check_read_only
    }
}

#[cfg_attr(not(feature = "seaorm-mysql"), allow(dead_code))]
pub(crate) const fn plan_mysql_release(input: MysqlReleaseInput) -> MysqlReleasePlan {
    let dirty_transaction =
        input.in_transaction || input.had_pending_write || input.was_interrupted;
    let reset_tidb_snapshot =
        input.is_tidb && (input.tidb_snapshot_active || input.tidb_snapshot_leaked);
    let close_after_reset = input.is_tidb && input.tidb_snapshot_leaked;
    MysqlReleasePlan {
        rollback: dirty_transaction,
        reset_tidb_snapshot,
        close_after_reset,
        check_sequence: dirty_transaction || input.pending_sync_check,
        check_read_only: input.writable,
    }
}

#[cfg_attr(not(feature = "seaorm-mysql"), allow(dead_code))]
pub(crate) fn opened_before(reported: Option<u64>, now: u64, age: Duration) -> bool {
    reported.is_some_and(|reported| now.saturating_sub(millis(age)) <= reported)
}

fn elapsed_ms() -> u64 {
    millis(EPOCH.get_or_init(Instant::now).elapsed())
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// 干净连接归还走 0 RTT 快速路径；仅当检测到未结束事务、待发/待读协议包中断、
/// TiDB 会话快照脏状态、可写主库检查或待校验回包错位时，才按需发送对应清理与校验 SQL。
#[cfg(feature = "seaorm-mysql")]
pub(crate) async fn release_mysql(
    connection: &mut sea_orm::sqlx::MySqlConnection,
    age: Duration,
    writable: bool,
    is_tidb: bool,
    state: &MysqlReleaseState,
) -> Result<Released, sea_orm::SqlxError> {
    use sea_orm::sqlx::{Connection, Row};
    use std::sync::atomic::AtomicI64;
    static SEQUENCE: AtomicI64 = AtomicI64::new(1);

    let now = Instant::now();
    let in_transaction = connection.is_in_transaction();
    let had_pending_write = connection.should_flush();
    if (in_transaction || had_pending_write)
        && super::quarantine::mysql().take_if_predates(age, now)
    {
        return Ok(Released::Quarantined);
    }
    let was_interrupted = flush_and_detect_interruption(connection).await?;
    let plan = plan_mysql_release(MysqlReleaseInput {
        is_tidb,
        writable,
        in_transaction,
        had_pending_write,
        was_interrupted,
        tidb_snapshot_active: is_tidb && state.has_active_tidb_snapshot(),
        tidb_snapshot_leaked: is_tidb && state.predates_tidb_snapshot_leak(age),
        pending_sync_check: state.take_reply_sync_check(),
    });

    if plan.is_fast_clean() {
        return Ok(Released::Clean);
    }

    if plan.rollback {
        sea_orm::sqlx::raw_sql("ROLLBACK")
            .execute(&mut *connection)
            .await?;
    }
    if plan.reset_tidb_snapshot {
        sea_orm::sqlx::raw_sql(TIDB_RESET_SNAPSHOT_SQL)
            .execute(&mut *connection)
            .await?;
    }
    if plan.close_after_reset {
        return Ok(Released::DirtySession);
    }

    match (plan.check_sequence, plan.check_read_only) {
        (false, false) => Ok(Released::Clean),
        (true, true) => {
            let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let check = format!(
                "SELECT CAST({sequence} AS SIGNED), {}",
                super::health::MYSQL_READ_ONLY_FLAG
            );
            let row = sea_orm::sqlx::raw_sql(sea_orm::sqlx::AssertSqlSafe(check))
                .fetch_one(connection)
                .await?;
            if row.try_get::<i64, _>(0)? != sequence {
                return Err(sea_orm::SqlxError::Protocol(
                    "connection replies are out of sync".to_owned(),
                ));
            }
            Ok(if row.try_get::<i64, _>(1)? != 0 {
                Released::ReadOnly
            } else {
                Released::Clean
            })
        }
        (true, false) => {
            let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let check = format!("SELECT CAST({sequence} AS SIGNED)");
            let row = sea_orm::sqlx::raw_sql(sea_orm::sqlx::AssertSqlSafe(check))
                .fetch_one(connection)
                .await?;
            if row.try_get::<i64, _>(0)? != sequence {
                return Err(sea_orm::SqlxError::Protocol(
                    "connection replies are out of sync".to_owned(),
                ));
            }
            Ok(Released::Clean)
        }
        (false, true) => {
            let check = format!("SELECT {}", super::health::MYSQL_READ_ONLY_FLAG);
            let row = sea_orm::sqlx::raw_sql(sea_orm::sqlx::AssertSqlSafe(check))
                .fetch_one(connection)
                .await?;
            Ok(if row.try_get::<i64, _>(0)? != 0 {
                Released::ReadOnly
            } else {
                Released::Clean
            })
        }
    }
}

/// 尝试排空连接协议缓冲：当写缓冲与待读队列均为空时，首次 poll 即同步返回 `Ok(false)`（0 RTT）；
/// 仅当存在未读完的被取消语句回包或待发送字节产生异步等待时返回 `Ok(true)`。
#[cfg(feature = "seaorm-mysql")]
async fn flush_and_detect_interruption(
    connection: &mut sea_orm::sqlx::MySqlConnection,
) -> Result<bool, sea_orm::SqlxError> {
    use sea_orm::sqlx::Connection;
    use std::future::Future;
    use std::pin::pin;
    use std::task::Poll;

    let mut flush = pin!(connection.flush());
    let mut waited = false;
    std::future::poll_fn(|cx| match flush.as_mut().poll(cx) {
        Poll::Ready(result) => Poll::Ready(result.map(|()| waited)),
        Poll::Pending => {
            waited = true;
            Poll::Pending
        }
    })
    .await
}
