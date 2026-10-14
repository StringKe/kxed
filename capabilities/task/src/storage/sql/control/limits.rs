//! 声明级限额：全局并发的每个名额是一行 `SLOT` 占用，与互斥占用同一套续期与交还；
//! 限速是每个声明一行 `RATE` 计数，`state` 是本窗口已开始的条数，`until_unix_millis` 是窗口结束时刻。

use super::exclusive::SLOT;
use super::{COLUMNS, CONTROL, KEY};
use crate::storage::sql::SqlTaskStore;
use crate::storage::{ClaimLimit, ClaimedTasks, StoredTask, TaskClaim, TaskRate, TaskStoreError};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, LikeExpr, OnConflict, Query};
use sea_orm::ConnectionTrait;
use std::collections::HashSet;
use std::time::Duration;

pub(in crate::storage::sql) const RATE: i64 = 7;

impl SqlTaskStore {
    /// 带限额的声明按各自余量单独领取，余量为 0 的这一轮不领；其余声明照常一起领取。
    /// 余量只是领取前的读数，领到后逐条取名额与限速计数，并发领取者抢先时交还租约，记录留在队列里不计 attempt。
    pub(in crate::storage::sql) async fn claim_limited(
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
                admission.due_unix_millis,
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
            .and_where(Expr::col("until_unix_millis").gt(self.now()))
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
            .and_where(Expr::col("until_unix_millis").gt(self.now()))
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
        lease: crate::storage::TaskLease,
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

    /// 窗口已结束时从 1 重新计数并开新窗口，否则在未满时加一；一条 UPDATE 完成判定，不依赖事务隔离级别。
    /// MySQL 按书写顺序赋值，`state` 写在前面，两个 CASE 读到的都是旧的 `until_unix_millis`。
    async fn take_rate(&self, limit: &ClaimLimit, rate: TaskRate) -> Result<bool, TaskStoreError> {
        let window = rate.window_millis().ok_or(TaskStoreError::InvalidRecord)?;
        let name = limit.name();
        let ended = || Expr::col("until_unix_millis").lte(self.now());
        let count: Expr = Expr::case(ended(), 1_i64)
            .finally(Expr::col("state").add(1_i64))
            .into();
        let until: Expr = Expr::case(ended(), self.now().add(window))
            .finally(Expr::col("until_unix_millis"))
            .into();
        let take = Query::update()
            .table(CONTROL)
            .value("state", count)
            .value("until_unix_millis", until)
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
