use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MysqlReleaseInput {
    pub(super) in_transaction: bool,
    pub(super) had_pending_write: bool,
    pub(super) was_interrupted: bool,
    pub(super) pending_sync_check: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MysqlReleasePlan {
    pub(super) rollback: bool,
    pub(super) check_sequence: bool,
}

impl MysqlReleasePlan {
    pub(super) const fn is_fast_clean(self) -> bool {
        !self.rollback && !self.check_sequence
    }
}

pub(super) const fn plan_mysql_release(input: MysqlReleaseInput) -> MysqlReleasePlan {
    let dirty_transaction =
        input.in_transaction || input.had_pending_write || input.was_interrupted;
    MysqlReleasePlan {
        rollback: dirty_transaction,
        check_sequence: dirty_transaction || input.pending_sync_check,
    }
}

pub(super) struct MysqlReleaseState {
    pending_reply_sync_checks: AtomicUsize,
}

impl MysqlReleaseState {
    pub(super) const fn new() -> Self {
        Self {
            pending_reply_sync_checks: AtomicUsize::new(0),
        }
    }

    #[cfg(test)]
    pub(super) fn mark_reply_sync_check(&self) {
        self.pending_reply_sync_checks
            .fetch_add(1, Ordering::AcqRel);
    }

    pub(super) fn take_reply_sync_check(&self) -> bool {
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

#[cfg(feature = "task-mysql")]
static GLOBAL_STATE: MysqlReleaseState = MysqlReleaseState::new();

/// 干净连接归还走 0 RTT 快速路径；仅在检测到未结束事务、待发/待读协议包中断或待校验回包错位时，才执行 `ROLLBACK` 与递增序号查询。
#[cfg(feature = "task-mysql")]
pub(super) async fn release_mysql(
    connection: &mut sea_orm::sqlx::MySqlConnection,
) -> Result<(), sea_orm::SqlxError> {
    use sea_orm::sqlx::{Connection, Row};
    use std::sync::atomic::AtomicI64;
    static SEQUENCE: AtomicI64 = AtomicI64::new(1);

    let in_transaction = connection.is_in_transaction();
    let had_pending_write = connection.should_flush();
    let was_interrupted = flush_and_detect_interruption(connection).await?;
    let plan = plan_mysql_release(MysqlReleaseInput {
        in_transaction,
        had_pending_write,
        was_interrupted,
        pending_sync_check: GLOBAL_STATE.take_reply_sync_check(),
    });
    if plan.is_fast_clean() {
        return Ok(());
    }
    if plan.rollback {
        sea_orm::sqlx::raw_sql("ROLLBACK")
            .execute(&mut *connection)
            .await?;
    }
    if plan.check_sequence {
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
    }
    Ok(())
}

/// 尝试排空连接协议缓冲：写缓冲与待读队列均为空时首次 poll 同步返回 `Ok(false)`（0 RTT）；仅存在未读完回包或待写字节产生异步等待时返回 `Ok(true)`。
#[cfg(feature = "task-mysql")]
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

#[cfg(test)]
mod tests {
    use super::{plan_mysql_release, MysqlReleaseInput, MysqlReleasePlan, MysqlReleaseState};

    #[test]
    fn clean_connection_takes_zero_rtt_fast_path() {
        let plan = plan_mysql_release(MysqlReleaseInput {
            in_transaction: false,
            had_pending_write: false,
            was_interrupted: false,
            pending_sync_check: false,
        });
        assert!(plan.is_fast_clean());
        assert_eq!(
            plan,
            MysqlReleasePlan {
                rollback: false,
                check_sequence: false,
            }
        );
    }

    #[test]
    fn dirty_or_interrupted_connection_rolls_back_and_verifies_sequence() {
        for input in [
            MysqlReleaseInput {
                in_transaction: true,
                had_pending_write: false,
                was_interrupted: false,
                pending_sync_check: false,
            },
            MysqlReleaseInput {
                in_transaction: false,
                had_pending_write: true,
                was_interrupted: false,
                pending_sync_check: false,
            },
            MysqlReleaseInput {
                in_transaction: false,
                had_pending_write: false,
                was_interrupted: true,
                pending_sync_check: false,
            },
        ] {
            let plan = plan_mysql_release(input);
            assert!(!plan.is_fast_clean());
            assert!(plan.rollback);
            assert!(plan.check_sequence);
        }
    }

    #[test]
    fn pending_sync_check_only_verifies_sequence_without_rollback() {
        let plan = plan_mysql_release(MysqlReleaseInput {
            in_transaction: false,
            had_pending_write: false,
            was_interrupted: false,
            pending_sync_check: true,
        });
        assert!(!plan.is_fast_clean());
        assert!(!plan.rollback);
        assert!(plan.check_sequence);
    }

    #[test]
    fn reply_sync_check_counter_drains_one_by_one() {
        let state = MysqlReleaseState::new();
        assert!(!state.take_reply_sync_check());
        state.mark_reply_sync_check();
        state.mark_reply_sync_check();
        assert!(state.take_reply_sync_check());
        assert!(state.take_reply_sync_check());
        assert!(!state.take_reply_sync_check());
    }
}
