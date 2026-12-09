use super::super::audit::UpdatedBy;
use super::super::{record, SqlTaskStore, StoredTask, TaskLease, TaskStoreError, FORMAT};
use super::ClaimCandidate;
use crate::task::{TaskId, TaskStatus};
use kxed_core::audit::Actor;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use std::collections::HashMap;

impl SqlTaskStore {
    pub(super) async fn lease_candidates(
        &self,
        transaction: &DatabaseTransaction,
        candidates: Vec<ClaimCandidate>,
        owner: [u8; 16],
        duration: i64,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let leases = candidates
            .iter()
            .map(|candidate| {
                let id = candidate.record.admission.id;
                let lease = TaskLease {
                    id,
                    incarnation: candidate.incarnation,
                    owner,
                    generation: (candidate.generation + 1) as u64,
                };
                (id, lease)
            })
            .collect::<HashMap<_, _>>();
        let fences = candidates.iter().map(|candidate| {
            (
                candidate.record.admission.id.to_string(),
                const_hex::encode(candidate.incarnation),
                candidate.generation,
            )
        });
        let scheduler = self.audit.stamp(&Actor::scheduler())?;
        // 单条 UPDATE 凭 (id, incarnation, generation) 围栏批量写入租约；省略状态与时间谓词以避免 SQLite 优化器改走状态索引扫描全量积压。
        let statement = Query::update()
            .table(self.records_table())
            .value("owner", const_hex::encode(owner))
            .value("generation", Expr::col("generation").add(1_i64))
            .value("lease_until", self.now().add(duration))
            .value(
                "state",
                Expr::case(Expr::col("state").lt(2_i64), 2_i64).finally(Expr::col("state")),
            )
            .values(self.audit.updated(UpdatedBy::Actor(&scheduler)))
            .cond_where(self.scope())
            .and_where(Expr::col("id").is_in(leases.keys().map(ToString::to_string)))
            .and_where(
                Expr::tuple([
                    Expr::col("id"),
                    Expr::col("incarnation"),
                    Expr::col("generation"),
                ])
                .in_tuples(fences),
            )
            .and_where(Expr::col("format_version").eq(FORMAT))
            .to_owned();
        let updated = transaction
            .execute(&statement)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected();
        // 候选在行锁或 SQLite 写锁下读取并持有至提交，UPDATE 仅修改租约列，因此直接由已读记录组装返回（避免按 owner 重读误纳并发提交的租约）。
        if updated == candidates.len() as u64 {
            return Ok(candidates
                .into_iter()
                .map(|candidate| StoredTask {
                    status: match candidate.record.status {
                        TaskStatus::Scheduled | TaskStatus::Queued => TaskStatus::Running,
                        phase => phase,
                    },
                    lease: leases.get(&candidate.record.admission.id).copied(),
                    ..candidate.record
                })
                .collect());
        }
        self.read_claimed_batch(transaction, &leases).await
    }

    async fn read_claimed_batch<C: ConnectionTrait>(
        &self,
        connection: &C,
        leases: &HashMap<TaskId, TaskLease>,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        let mut claimed = Vec::with_capacity(leases.len());
        if !leases.is_empty() {
            let query = self
                .select()
                .and_where(Expr::col("id").is_in(leases.keys().map(ToString::to_string)))
                .to_owned();
            for row in connection
                .query_all(&query)
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?
            {
                let record = record::decode(row, self.audit)?;
                if record.lease.as_ref() == leases.get(&record.admission.id) {
                    claimed.push(record);
                }
            }
        }
        Ok(claimed)
    }
}
