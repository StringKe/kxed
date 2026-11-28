//! 声明级跨进程限额：全局并发名额使用 `SLOT` 占用行并与互斥键共用续期和释放；时间窗限速使用 `RATE` 行记录当前窗口计数 `state` 与截止时刻 `until_unix_ms`。

use super::exclusive::SLOT;
use super::{COLUMNS, CONTROL, KEY};
use crate::task::storage::sql::SqlTaskStore;
use crate::task::storage::{
    ClaimLimit, ClaimedTasks, StoredTask, TaskClaim, TaskRate, TaskStoreError,
};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, LikeExpr, OnConflict, Query};
use sea_orm::ConnectionTrait;
use std::collections::HashSet;
use std::time::Duration;

pub(in crate::task::storage::sql) const RATE: i64 = 7;

impl SqlTaskStore {
    /// 带限额的声明按预估余量分批领取并在领出后逐条核销名额与限速计数；并发抢占超限时立即释放租约，记录留在队列且不消耗 `attempt`。
    pub(in crate::task::storage::sql) async fn claim_limited(
        &self,
        request: TaskClaim,
    ) -> Result<ClaimedTasks, TaskStoreError> {
        if request.limits.is_empty() {
            return self.claim_records(request).await;
        }
        request.validate()?;
        let limited = |kind: u64| request.limits.iter().any(|limit| limit.covers(kind));
        let free: Vec<_> = request
            .declarations
            .iter()
            .filter(|declaration| !limited(declaration.kind))
            .cloned()
            .collect();
        let mut claimed = ClaimedTasks::default();
        if !free.is_empty() {
            let part = TaskClaim {
                declarations: free,
                limits: Vec::new(),
                ..request.clone()
            };
            claimed.absorb(self.claim_records(part).await)?;
        }
        let limited_declarations: Vec<_> = request
            .declarations
            .iter()
            .filter(|declaration| limited(declaration.kind))
            .cloned()
            .collect();
        if limited_declarations.is_empty() {
            return Ok(claimed);
        }
        match self
            .has_claimable(limited_declarations, request.lease_for)
            .await
        {
            Ok(true) => {}
            Ok(false) => return Ok(claimed),
            Err(error) => {
                claimed.absorb(Err(error))?;
                return Ok(claimed);
            }
        }
        for limit in &request.limits {
            let remaining = request
                .limit
                .saturating_sub(claimed.tasks.len() + claimed.skipped.len());
            let declarations: Vec<_> = request
                .declarations
                .iter()
                .filter(|declaration| limit.covers(declaration.kind))
                .cloned()
                .collect();
            if remaining == 0 || declarations.is_empty() {
                continue;
            }
            let take = match self.limit_room(limit).await {
                Ok(room) => room.min(remaining),
                Err(error) => {
                    claimed.absorb(Err(error))?;
                    continue;
                }
            };
            if take == 0 {
                continue;
            }
            let part = TaskClaim {
                declarations,
                limit: take,
                limits: Vec::new(),
                ..request.clone()
            };
            let part = match self.claim_records(part).await {
                Ok(mut part) => {
                    part.tasks = self
                        .settle_limit(limit, part.tasks, request.lease_for)
                        .await;
                    Ok(part)
                }
                Err(error) => Err(error),
            };
            claimed.absorb(part)?;
        }
        claimed.tasks.sort_by_key(|record| {
            let admission = &record.admission;
            (
                std::cmp::Reverse(admission.priority),
                admission.due_unix_ms,
                admission.id,
            )
        });
        Ok(claimed)
    }

    /// 领取前的余量：空闲名额数与本窗口剩余次数的较小者。
    async fn limit_room(&self, limit: &ClaimLimit) -> Result<usize, TaskStoreError> {
        let mut room = usize::MAX;
        if let Some(slots) = limit.global_concurrency {
            let held = self.held_slots(limit).await?.len();
            let slots = usize::try_from(slots).unwrap_or(usize::MAX);
            room = room.min(slots.saturating_sub(held));
        }
        if let Some(rate) = limit.rate {
            let left = u64::from(rate.limit()).saturating_sub(self.rate_used(limit).await?);
            room = room.min(usize::try_from(left).unwrap_or(usize::MAX));
        }
        Ok(room)
    }

    async fn held_slots(&self, limit: &ClaimLimit) -> Result<HashSet<String>, TaskStoreError> {
        let query = Query::select()
            .column("name")
            .from(CONTROL)
            .and_where(Expr::col("namespace").eq(self.namespace.clone()))
            .and_where(Expr::col("kind").eq(SLOT))
            .and_where(Expr::col("name").like(LikeExpr::new(format!("{}#%", limit.name()))))
            .and_where(Expr::col("until_unix_ms").gt(self.now()))
            .to_owned();
        let rows = self
            .database
            .query_all(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        rows.iter()
            .map(|row| {
                row.try_get::<String>("", "name")
                    .map_err(|_| TaskStoreError::CorruptRecord)
            })
            .collect()
    }

    async fn rate_used(&self, limit: &ClaimLimit) -> Result<u64, TaskStoreError> {
        let query = Query::select()
            .column("state")
            .from(CONTROL)
            .cond_where(self.control_row(RATE, &limit.name()))
            .and_where(Expr::col("until_unix_ms").gt(self.now()))
            .to_owned();
        let row = self
            .database
            .query_one(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let Some(row) = row else {
            return Ok(0);
        };
        let used: i64 = row
            .try_get("", "state")
            .map_err(|_| TaskStoreError::CorruptRecord)?;
        Ok(u64::try_from(used).unwrap_or(0))
    }

    /// 逐条取名额与限速计数；取不到或结论未知的交还租约与已取的占用，记录照常留在队列里。
    async fn settle_limit(
        &self,
        limit: &ClaimLimit,
        tasks: Vec<StoredTask>,
        lease_for: Duration,
    ) -> Vec<StoredTask> {
        let mut granted = Vec::with_capacity(tasks.len());
        for task in tasks {
            let Some(lease) = task.lease else {
                granted.push(task);
                continue;
            };
            match self.grant(limit, lease, lease_for).await {
                Ok(true) => granted.push(task),
                outcome => {
                    if let Err(error) = outcome {
                        tracing::warn!(task_id = %lease.id, %error, "Task rate or global concurrency check failed; the claimed Task is released and claimed again later");
                    }
                    let _ = self.release_lease(lease).await;
                    self.release_exclusive(lease).await;
                }
            }
        }
        granted
    }

    async fn grant(
        &self,
        limit: &ClaimLimit,
        lease: crate::task::storage::TaskLease,
        lease_for: Duration,
    ) -> Result<bool, TaskStoreError> {
        if let Some(slots) = limit.global_concurrency {
            let held = self.held_slots(limit).await?;
            let prefix = limit.name();
            let mut taken = false;
            for index in 0..slots {
                let name = format!("{prefix}#{index}");
                if !held.contains(&name) && self.hold(SLOT, &name, lease, lease_for).await? {
                    taken = true;
                    break;
                }
            }
            if !taken {
                return Ok(false);
            }
        }
        match limit.rate {
            Some(rate) => self.take_rate(limit, rate).await,
            None => Ok(true),
        }
    }

    /// 单条 `UPDATE` 原子判定限速窗口重置或递增（MySQL 按书写顺序求值，将 `state` 置于 `until_unix_ms` 之前使两处 `CASE` 均读取更新前的窗口截止时刻）。
    async fn take_rate(&self, limit: &ClaimLimit, rate: TaskRate) -> Result<bool, TaskStoreError> {
        let window = rate.window_ms().ok_or(TaskStoreError::InvalidRecord)?;
        let name = limit.name();
        let ended = || Expr::col("until_unix_ms").lte(self.now());
        let count: Expr = Expr::case(ended(), 1_i64)
            .finally(Expr::col("state").add(1_i64))
            .into();
        let until: Expr = Expr::case(ended(), self.now().add(window))
            .finally(Expr::col("until_unix_ms"))
            .into();
        let take = Query::update()
            .table(CONTROL)
            .value("state", count)
            .value("until_unix_ms", until)
            .cond_where(self.control_row(RATE, &name))
            .cond_where(
                Cond::any()
                    .add(ended())
                    .add(Expr::col("state").lt(i64::from(rate.limit()))),
            )
            .to_owned();
        if self.rate_write(&take).await? {
            return Ok(true);
        }
        let values: [Expr; 6] = [
            self.namespace.clone().into(),
            RATE.into(),
            name.into(),
            0_i64.into(),
            0_i64.into(),
            String::new().into(),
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
        self.rate_write(&take).await
    }

    async fn rate_write(
        &self,
        take: &sea_orm::sea_query::UpdateStatement,
    ) -> Result<bool, TaskStoreError> {
        let updated = self
            .execute_write(take)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected();
        Ok(updated == 1)
    }
}
