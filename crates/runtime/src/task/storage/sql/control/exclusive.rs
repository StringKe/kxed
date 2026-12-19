//! 互斥键与全局并发名额占用：以控制表 `(namespace, kind, key)` 主键行存储持有者 `TaskId`、租约 `generation` 与随续租延长的 `until_unix_ms`，凭单条 `UPDATE` 原子判定。

use crate::task::storage::sql::SqlTaskStore;
use crate::task::storage::{lease_ms, ClaimedTasks, TaskLease, TaskStoreError};
use crate::task::TaskId;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, LockType, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 互斥占用行的 kind；公开的 `ControlKind` 都小于它，读控制行时据此排除。
pub(in crate::task::storage::sql) const EXCLUSIVE: i64 = 4;
/// 全局并发名额的占用行，与互斥占用同一套续期与交还。
pub(in crate::task::storage::sql) const SLOT: i64 = 6;

/// 一条记录在本进程持有的全部占用行：`(kind, key)`。
type Rows = Vec<(i64, String)>;

struct Hold {
    lease: TaskLease,
    rows: Rows,
    generation: i64,
    /// 本地记录的失效时刻，只用来回收没有经 finish 或 release 结束的条目。
    stale: Instant,
}

/// 本进程当前持有的互斥键与并发名额本地索引，供续租与释放定位控制行；进程崩溃后占用按 `until_unix_ms` 到期自动释放。
#[derive(Default)]
pub(in crate::task::storage::sql) struct Held {
    holds: Mutex<HashMap<TaskId, Hold>>,
    acquire: tokio::sync::Mutex<()>,
}

impl Held {
    fn holds(&self) -> std::sync::MutexGuard<'_, HashMap<TaskId, Hold>> {
        self.holds
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn remember(&self, lease: TaskLease, row: (i64, String), generation: i64, lease_for: Duration) {
        let stale = Instant::now() + lease_for * 2;
        let mut holds = self.holds();
        match holds.get_mut(&lease.id).filter(|hold| hold.lease == lease) {
            Some(hold) => {
                hold.rows.push(row);
                hold.stale = stale;
            }
            None => {
                let rows = vec![row];
                holds.insert(
                    lease.id,
                    Hold {
                        rows,
                        lease,
                        generation,
                        stale,
                    },
                );
            }
        }
    }

    fn renewed(&self, lease: TaskLease, lease_for: Duration) -> Option<(Rows, i64)> {
        let mut holds = self.holds();
        let hold = holds
            .get_mut(&lease.id)
            .filter(|hold| hold.lease == lease)?;
        hold.stale = Instant::now() + lease_for * 2;
        Some((hold.rows.clone(), hold.generation))
    }

    fn forget(&self, lease: TaskLease) -> Option<(Rows, i64)> {
        let mut holds = self.holds();
        if !holds.get(&lease.id).is_some_and(|hold| hold.lease == lease) {
            return None;
        }
        holds
            .remove(&lease.id)
            .map(|hold| (hold.rows, hold.generation))
    }

    pub(super) fn forget_expired(&self) {
        let now = Instant::now();
        self.holds().retain(|_, hold| hold.stale > now);
    }
}

impl SqlTaskStore {
    /// 领取条件再排除互斥键被别的记录占用的候选，它们留在原位等占用让出；`Skip` 的记录照常领出，由调用方结算。
    pub(in crate::task::storage::sql) fn unexcluded(&self, declarations: Cond) -> Cond {
        let control = self.control_table();
        let records = self.records_table();
        let held = Query::select()
            .expr(Expr::val(1_i64))
            .from(control.clone())
            .and_where(Expr::col((control.clone(), "namespace")).eq(self.namespace.clone()))
            .and_where(Expr::col((control.clone(), "kind")).eq(EXCLUSIVE))
            .and_where(
                Expr::col((control.clone(), "name")).equals((records.clone(), "exclusive_key")),
            )
            .and_where(Expr::col((control.clone(), "payload")).not_equals((records.clone(), "id")))
            .and_where(Expr::col((control, "until_unix_ms")).gt(self.now()))
            .to_owned();
        let free = Cond::any()
            .add(Expr::col((records, "exclusive_mode")).eq(1_i64))
            .add(Expr::exists(held).not());
        Cond::all().add(declarations).add(free)
    }

    /// 租约提交后逐条获取互斥占用：获取成功则保留执行，`Skip` 冲突移入 `skipped` 供调用方取消，其余未取得占用的记录立即释放租约。
    pub(in crate::task::storage::sql) async fn settle_exclusive(
        &self,
        claimed: &mut ClaimedTasks,
        lease_for: Duration,
    ) {
        let keyed = |task: &crate::task::storage::StoredTask| task.admission.exclusive.is_some();
        if !claimed.tasks.iter().any(keyed) {
            return;
        }
        let mut tasks = Vec::with_capacity(claimed.tasks.len());
        for task in std::mem::take(&mut claimed.tasks) {
            let (Some(exclusive), Some(lease)) = (task.admission.exclusive.clone(), task.lease)
            else {
                tasks.push(task);
                continue;
            };
            match self
                .hold(EXCLUSIVE, exclusive.key(), lease, lease_for)
                .await
            {
                Ok(true) => tasks.push(task),
                Ok(false) if exclusive.skips() => claimed.skipped.push(task),
                held => {
                    if let Err(error) = held {
                        tracing::warn!(task_id = %lease.id, %error, "exclusive key hold failed; the claimed Task is released and claimed again later");
                    }
                    let _ = self.release_lease(lease).await;
                }
            }
        }
        claimed.tasks = tasks;
    }

    /// 键空闲、已到期或已由这条记录持有时写入占用并返回 true。
    pub(in crate::task::storage::sql) async fn hold(
        &self,
        kind: i64,
        key: &str,
        lease: TaskLease,
        lease_for: Duration,
    ) -> Result<bool, TaskStoreError> {
        let millis = lease_ms(lease_for)?;
        let id = lease.id.to_string();
        let generation =
            i64::try_from(lease.generation).map_err(|_| TaskStoreError::InvalidRecord)?;
        let _acquire = self.table_state.exclusive.acquire.lock().await;
        let transaction = self.begin_transaction().await?;
        let mut active = Query::select()
            .expr(Expr::val(1_i64))
            .from(self.records_table())
            .cond_where(self.live_lease(lease)?)
            .to_owned();
        if transaction.get_database_backend() != DbBackend::Sqlite {
            active.lock(LockType::Update);
        }
        if transaction
            .query_one(&active)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .is_none()
        {
            return Ok(false);
        }
        let row = self.control_row(kind, key);
        let free = Cond::any()
            .add(Expr::col("until_unix_ms").lte(self.now()))
            .add(Expr::col("payload").eq(id.clone()));
        let take = Query::update()
            .table(self.control_table())
            .value("payload", id.clone())
            .value("state", generation)
            .value("until_unix_ms", self.now().add(millis))
            .cond_where(row.clone())
            .cond_where(free)
            .to_owned();
        let taken = transaction
            .execute(&take)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected()
            == 1;
        if !taken
            && !self
                .insert_hold(&transaction, (kind, key), &id, generation, millis, row)
                .await?
        {
            return Ok(false);
        }
        transaction
            .commit()
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        self.table_state
            .exclusive
            .remember(lease, (kind, key.to_owned()), generation, lease_for);
        Ok(true)
    }

    /// 行还不存在时插入；并发插入只有一条生效，读回这一行才知道占用归谁。
    async fn insert_hold(
        &self,
        transaction: &DatabaseTransaction,
        (kind, key): (i64, &str),
        id: &str,
        generation: i64,
        millis: i64,
        row: Cond,
    ) -> Result<bool, TaskStoreError> {
        let values: [Expr; 6] = [
            self.namespace.clone().into(),
            kind.into(),
            key.to_owned().into(),
            generation.into(),
            self.now().add(millis),
            id.to_owned().into(),
        ];
        let insert = self.build_control_insert_ignore(values)?;
        transaction
            .execute(&insert)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let query = Query::select()
            .columns(["payload", "state"])
            .from(self.control_table())
            .cond_where(row)
            .to_owned();
        let Some(found) = transaction
            .query_one(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
        else {
            return Ok(false);
        };
        let corrupt = |_| TaskStoreError::CorruptRecord;
        let holder: String = found.try_get("", "payload").map_err(corrupt)?;
        let held: i64 = found.try_get("", "state").map_err(corrupt)?;
        Ok(holder == id && held == generation)
    }

    /// 续租成功后同步延长互斥与并发名额占用期限；若任务租约已失效或占用已被同键新记录接管，则清理本地占用并返回 `false`。
    pub(in crate::task::storage::sql) async fn renew_exclusive(
        &self,
        lease: TaskLease,
        renewed: bool,
        lease_for: Duration,
    ) -> Result<bool, TaskStoreError> {
        if !renewed {
            self.release_exclusive(lease).await;
            return Ok(false);
        }
        let Some((rows, generation)) = self.table_state.exclusive.renewed(lease, lease_for) else {
            return Ok(true);
        };
        let millis = lease_ms(lease_for)?;
        for (kind, key) in rows {
            let held = self.held_row(kind, &key, lease, generation);
            let renew = Query::update()
                .table(self.control_table())
                .value("until_unix_ms", self.now().add(millis))
                .cond_where(held.clone())
                .to_owned();
            let updated = self
                .execute_write(&renew)
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?
                .rows_affected();
            if updated != 1 && !self.still_held(held).await? {
                self.release_exclusive(lease).await;
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// MySQL 的 rows_affected 只计值真正改变的行，同一毫秒内的两次续期读回才知道占用是否还在。
    async fn still_held(&self, held: Cond) -> Result<bool, TaskStoreError> {
        let query = Query::select()
            .expr(Expr::val(1_i64))
            .from(self.control_table())
            .cond_where(held)
            .to_owned();
        self.database
            .query_one(&query)
            .await
            .map(|row| row.is_some())
            .map_err(|error| self.acquire_or_unavailable(error))
    }

    /// 结束或交还后删除自己这一代的占用行；删除失败时占用到期后同样让出，不影响调用方的结论。
    pub(in crate::task::storage::sql) async fn release_exclusive(&self, lease: TaskLease) {
        let Some((rows, generation)) = self.table_state.exclusive.forget(lease) else {
            return;
        };
        for (kind, key) in rows {
            let delete = Query::delete()
                .from_table(self.control_table())
                .cond_where(self.held_row(kind, &key, lease, generation))
                .to_owned();
            if let Err(error) = self.execute_write(&delete).await {
                let _ = self.acquire_or_unavailable(error);
            }
        }
    }

    fn held_row(&self, kind: i64, key: &str, lease: TaskLease, generation: i64) -> Cond {
        let replaced = Query::select()
            .expr(Expr::val(1_i64))
            .from(self.records_table())
            .cond_where(self.by_id(lease.id))
            .and_where(Expr::col("incarnation").ne(const_hex::encode(lease.incarnation)))
            .to_owned();
        self.control_row(kind, key)
            .add(Expr::exists(replaced).not())
            .add(Expr::col("payload").eq(lease.id.to_string()))
            .add(Expr::col("state").eq(generation))
    }
}
