//! 互斥键与全局并发名额的占用：控制表里 `(namespace, kind, key)` 一行，`payload` 是持有者 TaskId，`state` 是它的租约 generation，
//! `until_unix_millis` 随租约续期。占用只靠这一行上的单条 UPDATE 判定，不依赖事务隔离级别。

use super::{COLUMNS, CONTROL, KEY};
use crate::storage::sql::{SqlTaskStore, TABLE};
use crate::storage::{lease_millis, ClaimedTasks, TaskLease, TaskStoreError};
use crate::TaskId;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, OnConflict, Query};
use sea_orm::ConnectionTrait;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 互斥占用行的 kind；公开的 `ControlKind` 都小于它，读控制行时据此排除。
pub(in crate::storage::sql) const EXCLUSIVE: i64 = 4;
/// 全局并发名额的占用行，与互斥占用同一套续期与交还。
pub(in crate::storage::sql) const SLOT: i64 = 6;

/// 一条记录在本进程持有的全部占用行：`(kind, key)`。
type Rows = Vec<(i64, String)>;

struct Hold {
    rows: Rows,
    generation: i64,
    /// 本地记录的失效时刻，只用来回收没有经 finish 或 release 结束的条目。
    stale: Instant,
}

/// 本进程持有的占用。租约 token 不带互斥键与名额，续租与交还靠它找到要更新的占用行；
/// 它只是索引，进程崩溃后占用按 `until_unix_millis` 到期让出。
#[derive(Clone, Default)]
pub(in crate::storage::sql) struct Held(Arc<Mutex<HashMap<TaskId, Hold>>>);

impl Held {
    fn holds(&self) -> std::sync::MutexGuard<'_, HashMap<TaskId, Hold>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn remember(&self, lease: TaskLease, row: (i64, String), generation: i64, lease_for: Duration) {
        let stale = Instant::now() + lease_for * 2;
        let mut holds = self.holds();
        match holds.get_mut(&lease.id).filter(|hold| owns(hold, lease)) {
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
                        generation,
                        stale,
                    },
                );
            }
        }
    }

    fn renewed(&self, lease: TaskLease, lease_for: Duration) -> Option<(Rows, i64)> {
        let mut holds = self.holds();
        let hold = holds.get_mut(&lease.id).filter(|hold| owns(hold, lease))?;
        hold.stale = Instant::now() + lease_for * 2;
        Some((hold.rows.clone(), hold.generation))
    }

    fn forget(&self, lease: TaskLease) -> Option<(Rows, i64)> {
        let mut holds = self.holds();
        if !holds.get(&lease.id).is_some_and(|hold| owns(hold, lease)) {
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

fn owns(hold: &Hold, lease: TaskLease) -> bool {
    u64::try_from(hold.generation).is_ok_and(|generation| generation == lease.generation)
}

impl SqlTaskStore {
    /// 领取条件再排除互斥键被别的记录占用的候选，它们留在原位等占用让出；`Skip` 的记录照常领出，由调用方结算。
    pub(in crate::storage::sql) fn unexcluded(&self, declarations: Cond) -> Cond {
        let held = Query::select()
            .expr(Expr::val(1_i64))
            .from(CONTROL)
            .and_where(Expr::col((CONTROL, "namespace")).eq(self.namespace.clone()))
            .and_where(Expr::col((CONTROL, "kind")).eq(EXCLUSIVE))
            .and_where(Expr::col((CONTROL, "name")).equals((TABLE, "exclusive_key")))
            .and_where(Expr::col((CONTROL, "payload")).not_equals((TABLE, "id")))
            .and_where(Expr::col((CONTROL, "until_unix_millis")).gt(self.now()))
            .to_owned();
        let free = Cond::any()
            .add(Expr::col((TABLE, "exclusive_mode")).eq(1_i64))
            .add(Expr::exists(held).not());
        Cond::all().add(declarations).add(free)
    }

    /// 领取已提交租约，再逐条取互斥占用：取到的照常执行，`Skip` 没取到的交给调用方结算，
    /// 其余（被同键记录抢先，或占用结论未知）交还租约，占用让出后照常重领。
    pub(in crate::storage::sql) async fn settle_exclusive(
        &self,
        claimed: &mut ClaimedTasks,
        lease_for: Duration,
    ) {
        let keyed = |task: &crate::storage::StoredTask| task.admission.exclusive.is_some();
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
    pub(in crate::storage::sql) async fn hold(
        &self,
        kind: i64,
        key: &str,
        lease: TaskLease,
        lease_for: Duration,
    ) -> Result<bool, TaskStoreError> {
        let millis = lease_millis(lease_for)?;
        let id = lease.id.to_string();
        let generation =
            i64::try_from(lease.generation).map_err(|_| TaskStoreError::InvalidRecord)?;
        let row = self.control_row(kind, key);
        let free = Cond::any()
            .add(Expr::col("until_unix_millis").lte(self.now()))
            .add(Expr::col("payload").eq(id.clone()));
        let take = Query::update()
            .table(CONTROL)
            .value("payload", id.clone())
            .value("state", generation)
            .value("until_unix_millis", self.now().add(millis))
            .cond_where(row.clone())
            .cond_where(free)
            .to_owned();
        let taken = self
            .execute_write(&take)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected()
            == 1;
        if !taken
            && !self
                .insert_hold((kind, key), &id, generation, millis, row)
                .await?
        {
            return Ok(false);
        }
        self.exclusive
            .remember(lease, (kind, key.to_owned()), generation, lease_for);
        Ok(true)
    }

    /// 行还不存在时插入；并发插入只有一条生效，读回这一行才知道占用归谁。
    async fn insert_hold(
        &self,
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
        let insert = Query::insert()
            .into_table(CONTROL)
            .columns(COLUMNS)
            .values(values)
            .map_err(|_| TaskStoreError::InvalidRecord)?
            .on_conflict(OnConflict::new().do_nothing_on(KEY).to_owned())
            .to_owned();
        self.execute_write(&insert)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let query = Query::select()
            .columns(["payload", "state"])
            .from(CONTROL)
            .cond_where(row)
            .to_owned();
        let Some(found) = self
            .database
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

    /// 续租成功后把占用续到同一期限，返回占用是否仍归这条记录；记录的租约已失效时让出占用，不再替它续。
    /// 上一次续占用失败而占用先于租约到期、被同键记录取走时返回 false，调用方按租约失效撤销执行，同键不会有两条在跑。
    pub(in crate::storage::sql) async fn renew_exclusive(
        &self,
        lease: TaskLease,
        renewed: bool,
        lease_for: Duration,
    ) -> Result<bool, TaskStoreError> {
        if !renewed {
            self.release_exclusive(lease).await;
            return Ok(false);
        }
        let Some((rows, generation)) = self.exclusive.renewed(lease, lease_for) else {
            return Ok(true);
        };
        let millis = lease_millis(lease_for)?;
        for (kind, key) in rows {
            let held = self.held_row(kind, &key, lease, generation);
            let renew = Query::update()
                .table(CONTROL)
                .value("until_unix_millis", self.now().add(millis))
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
            .from(CONTROL)
            .cond_where(held)
            .to_owned();
        self.database
            .query_one(&query)
            .await
            .map(|row| row.is_some())
            .map_err(|error| self.acquire_or_unavailable(error))
    }

    /// 结束或交还后删除自己这一代的占用行；删除失败时占用到期后同样让出，不影响调用方的结论。
    pub(in crate::storage::sql) async fn release_exclusive(&self, lease: TaskLease) {
        let Some((rows, generation)) = self.exclusive.forget(lease) else {
            return;
        };
        for (kind, key) in rows {
            let delete = Query::delete()
                .from_table(CONTROL)
                .cond_where(self.held_row(kind, &key, lease, generation))
                .to_owned();
            if let Err(error) = self.execute_write(&delete).await {
                let _ = self.acquire_or_unavailable(error);
            }
        }
    }

    fn held_row(&self, kind: i64, key: &str, lease: TaskLease, generation: i64) -> Cond {
        self.control_row(kind, key)
            .add(Expr::col("payload").eq(lease.id.to_string()))
            .add(Expr::col("state").eq(generation))
    }
}
