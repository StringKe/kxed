//! 唯一键控制行以 `(namespace, UNIQUE, 摘要)` 为主键并在 `payload` 记录持有者 `TaskId`；准入阻塞仅由持有者当前状态与窗口截止时刻决定，结算或取消无需回写控制行。

use crate::task::storage::sql::admission::note_deadlock;
use crate::task::storage::sql::audit::UpdatedBy;
use crate::task::storage::sql::outbox::On;
use crate::task::storage::sql::{FORMAT, SqlTaskStore};
use crate::task::storage::{TaskAdmission, TaskStoreError, UniqueKey, cancelled_result};
use crate::task::{TaskId, TaskStatus};
use kxed_core::audit::Stamp;
use sea_orm::sea_query::{Expr, ExprTrait, LockType, Order, Query};
use sea_orm::{ConnectionTrait, DbBackend, DbErr};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

pub(in crate::task::storage::sql) const UNIQUE: i64 = 5;
/// 并发接纳轮流接管同一行时的重读上限；每一轮要么读到挡住的持有者，要么由本次接纳接管。
const ATTEMPTS: usize = 4;

fn corrupt<E>(_: E) -> TaskStoreError {
    TaskStoreError::CorruptRecord
}

impl SqlTaskStore {
    /// 仅对已占住幂等键的新插入记录执行唯一键处置；被已有持有者挡住或调用方事务内出错时删回该新行。
    pub(in crate::task::storage::sql) async fn take_unique_for_inserted<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: &TaskAdmission,
        by: &Stamp,
        on: On,
        deadlock: &AtomicBool,
    ) -> Result<TaskId, TaskStoreError> {
        let Some(unique) = &task.unique else {
            return Ok(task.id);
        };
        match self.take_unique(connection, task, unique, by, on).await {
            Ok(None) => Ok(task.id),
            Ok(Some(holder)) => {
                self.delete_admitted(connection, task.id, on, deadlock)
                    .await?;
                Ok(holder)
            }
            Err(error) => {
                if on == On::Caller {
                    let _ = self
                        .delete_admitted(connection, task.id, on, deadlock)
                        .await;
                }
                Err(error)
            }
        }
    }

    async fn delete_admitted<C: ConnectionTrait>(
        &self,
        connection: &C,
        id: TaskId,
        on: On,
        deadlock: &AtomicBool,
    ) -> Result<(), TaskStoreError> {
        let delete = Query::delete()
            .from_table(self.records_table())
            .cond_where(self.by_id(id))
            .to_owned();
        connection.execute(&delete).await.map_err(|error| {
            note_deadlock(&error, deadlock);
            on.failed(error, |error| self.acquire_or_unavailable(error))
        })?;
        Ok(())
    }

    /// 若同键持有者仍处于阻塞阶段且窗口未到期则返回其 `TaskId`；否则将控制行更新为 `task` 持有（`UniqueConflict::Replace` 会先取消待执行的原持有者）。
    pub(in crate::task::storage::sql) async fn take_unique<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: &TaskAdmission,
        unique: &UniqueKey,
        by: &Stamp,
        on: On,
    ) -> Result<Option<TaskId>, TaskStoreError> {
        let failed = |error: DbErr| on.failed(error, |error| self.acquire_or_unavailable(error));
        let name = const_hex::encode(unique.digest);
        let row = self.control_row(UNIQUE, &name);
        let own = task.id.to_string();
        let until = || match unique.period {
            None => Ok(Expr::val(0_i64)),
            Some(period) => i64::try_from(period.as_millis())
                .map(|millis| self.now().add(millis))
                .map_err(|_| TaskStoreError::InvalidRecord),
        };
        for _ in 0..ATTEMPTS {
            let values: [Expr; 6] = [
                self.namespace.clone().into(),
                UNIQUE.into(),
                name.clone().into(),
                0_i64.into(),
                until()?,
                own.clone().into(),
            ];
            let insert = self.build_control_insert_ignore(values)?;
            connection.execute(&insert).await.map_err(failed)?;
            let mut read = Query::select()
                .columns(["payload", "until_unix_ms"])
                .expr_as(self.now(), "clock")
                .from(self.control_table())
                .cond_where(row.clone())
                .to_owned();
            if connection.get_database_backend() == DbBackend::MySql {
                read.lock(LockType::Update);
            }
            let Some(found) = connection.query_one(&read).await.map_err(failed)? else {
                continue;
            };
            let holder: String = found.try_get("", "payload").map_err(corrupt)?;
            if holder == own {
                return Ok(None);
            }
            let window: i64 = found.try_get("", "until_unix_ms").map_err(corrupt)?;
            let clock: i64 = found.try_get("", "clock").map_err(corrupt)?;
            if window == 0 || window > clock {
                let replaced = match unique.replace {
                    Some(retention) => {
                        self.replace_pending(connection, task, &holder, retention, by, on)
                            .await?
                    }
                    None => false,
                };
                let mut blocking = Query::select()
                    .expr(Expr::val(1_i64))
                    .from(self.records_table())
                    .cond_where(self.scope())
                    .and_where(Expr::col("id").eq(holder.clone()))
                    .and_where(Expr::col("format_version").eq(FORMAT))
                    .and_where(Expr::col("state").lte(i64::from(unique.last_blocking_code())))
                    .to_owned();
                if connection.get_database_backend() == DbBackend::MySql {
                    blocking.lock(LockType::Update);
                }
                if !replaced
                    && connection
                        .query_one(&blocking)
                        .await
                        .map_err(failed)?
                        .is_some()
                {
                    return holder.parse().map(Some).map_err(corrupt);
                }
            }
            let take = Query::update()
                .table(self.control_table())
                .value("payload", own.clone())
                .value("until_unix_ms", until()?)
                .cond_where(row.clone())
                .and_where(Expr::col("payload").eq(holder))
                .to_owned();
            connection.execute(&take).await.map_err(failed)?;
        }
        Err(TaskStoreError::Unavailable)
    }

    /// 持有者还是 `Scheduled` 或 `Queued` 时取消它并返回 true；状态码在这条语句里核对，已被领取的不受影响。
    /// 图 root 在这两个状态下也可能已有 child，一并关闭。
    async fn replace_pending<C: ConnectionTrait>(
        &self,
        connection: &C,
        task: &TaskAdmission,
        holder: &str,
        retention: Duration,
        by: &Stamp,
        on: On,
    ) -> Result<bool, TaskStoreError> {
        let failed = |error: DbErr| on.failed(error, |error| self.acquire_or_unavailable(error));
        let id: TaskId = holder.parse().map_err(corrupt)?;
        let cancel = self
            .terminal(
                TaskStatus::Cancelled,
                cancelled_result(&task.task_type)?,
                retention,
                UpdatedBy::Actor(by),
            )?
            .cond_where(self.by_id(id))
            .and_where(Expr::col("format_version").eq(FORMAT))
            .and_where(Expr::col("state").is_in(0_i64..2))
            .to_owned();
        if connection
            .execute(&cancel)
            .await
            .map_err(failed)?
            .rows_affected()
            != 1
        {
            return Ok(false);
        }
        let incarnation = Query::select()
            .column("incarnation")
            .from(self.records_table())
            .cond_where(self.by_id(id))
            .to_owned();
        let row = connection
            .query_one(&incarnation)
            .await
            .map_err(failed)?
            .ok_or(TaskStoreError::CorruptRecord)?;
        self.close_graph_children(
            connection,
            id,
            crate::task::storage::sql::record::incarnation(&row)?,
            TaskStatus::Cancelled,
            retention,
            UpdatedBy::Actor(by),
        )
        .await?;
        Ok(true)
    }

    /// 按主键升序每轮至多扫描 `limit` 行，分页删除持有者已进入终态或已物理清理的唯一键控制行。
    pub(in crate::task::storage::sql) async fn prune_unique(&self, limit: usize) {
        if let Err(error) = self.prune_unique_page(limit).await {
            let _ = self.acquire_or_unavailable(error);
        }
    }

    async fn prune_unique_page(&self, limit: usize) -> Result<(), DbErr> {
        let after = self.table_state.unique_cursor.get();
        let mut page = Query::select()
            .column("name")
            .from(self.control_table())
            .and_where(Expr::col("namespace").eq(self.namespace.clone()))
            .and_where(Expr::col("kind").eq(UNIQUE))
            .order_by("name", Order::Asc)
            .to_owned();
        if let Some(after) = after {
            page.and_where(Expr::col("name").gt(after));
        }
        let names: Vec<String> = self
            .database
            .query_all_raw(self.limited(&page, limit as u64))
            .await?
            .into_iter()
            .filter_map(|row| row.try_get::<String>("", "name").ok())
            .collect();
        self.table_state
            .unique_cursor
            .set(names.last().filter(|_| names.len() >= limit).cloned());
        if names.is_empty() {
            return Ok(());
        }
        let records = self.records_table();
        let control = self.control_table();
        let live = Query::select()
            .expr(Expr::val(1_i64))
            .from(records.clone())
            .and_where(
                Expr::col((records.clone(), "namespace")).equals((control.clone(), "namespace")),
            )
            .and_where(Expr::col((records.clone(), "id")).equals((control.clone(), "payload")))
            .and_where(Expr::col((records, "state")).lte(5_i64))
            .to_owned();
        let delete = Query::delete()
            .from_table(control)
            .and_where(Expr::col("namespace").eq(self.namespace.clone()))
            .and_where(Expr::col("kind").eq(UNIQUE))
            .and_where(Expr::col("name").is_in(names))
            .and_where(Expr::exists(live).not())
            .to_owned();
        self.execute_write(&delete).await.map(drop)
    }
}

/// 唯一键清理的翻页位置，clone 出的 store 共用同一个。
#[derive(Default)]
pub(in crate::task::storage::sql) struct PruneCursor(Mutex<Option<String>>);

impl PruneCursor {
    fn get(&self) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, after: Option<String>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = after;
    }
}
