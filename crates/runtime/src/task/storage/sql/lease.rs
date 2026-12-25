use super::audit::UpdatedBy;
use super::{FORMAT, SqlTaskStore, TaskLease, TaskStoreError, record};
use crate::task::storage::{MAX_STORED_TASK_BYTES, TaskCheckpoint, TaskLeaseSnapshot, lease_ms};
use kxed_core::audit::Actor;
use sea_orm::ConnectionTrait;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query};
use std::time::Duration;

impl SqlTaskStore {
    pub(super) async fn observe_execution_lease(
        &self,
        lease: TaskLease,
    ) -> Result<Option<TaskLeaseSnapshot>, TaskStoreError> {
        let query = Query::select()
            .columns(["input", "due_unix_ms", "state", "kind", "name", "version"])
            .expr_as(Expr::col("lease_until").sub(self.now()), "remaining")
            .from(self.records_table())
            .cond_where(self.live_lease(lease)?)
            .to_owned();
        let Some(row) = self
            .database
            .query_one(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
        else {
            return Ok(None);
        };
        let corrupt = |_| TaskStoreError::CorruptRecord;
        let remaining = row.try_get::<i64>("", "remaining").map_err(corrupt)?;
        let input: Vec<u8> = row.try_get("", "input").map_err(corrupt)?;
        if remaining <= 0 {
            return Ok(None);
        }
        if remaining > 86_400_000 || input.len() > MAX_STORED_TASK_BYTES {
            return Err(TaskStoreError::CorruptRecord);
        }
        Ok(Some(TaskLeaseSnapshot {
            remaining: Duration::from_millis(remaining as u64),
            task_type: crate::task::storage::StoredTaskType {
                kind: super::condition::key_from_column(
                    row.try_get::<i64>("", "kind").map_err(corrupt)?,
                ),
                name: row.try_get("", "name").map_err(corrupt)?,
                version: u32::try_from(row.try_get::<i64>("", "version").map_err(corrupt)?)
                    .map_err(|_| TaskStoreError::CorruptRecord)?,
            },
            checkpoint: TaskCheckpoint {
                input: input.into(),
                due_unix_ms: row.try_get("", "due_unix_ms").map_err(corrupt)?,
                status: record::status(row.try_get("", "state").map_err(corrupt)?)?,
                attempt: 0,
                sequence: 0,
            },
        }))
    }

    pub(super) fn claimable(&self) -> Cond {
        Cond::all()
            .add(Expr::col("state").is_in(0_i64..6))
            .add(Expr::col("due_unix_ms").lte(self.due_horizon()))
            .add(Expr::col("lease_until").lte(self.now()))
    }

    fn live_leases(&self) -> Cond {
        self.scope()
            .add(Expr::col("format_version").eq(FORMAT))
            .add(Expr::col("state").is_in(0_i64..6))
            .add(Expr::col("lease_until").gt(self.now()))
    }

    pub(super) fn live_lease(&self, lease: TaskLease) -> Result<Cond, TaskStoreError> {
        let generation =
            i64::try_from(lease.generation).map_err(|_| TaskStoreError::InvalidRecord)?;
        Ok(self
            .live_leases()
            .add(Expr::col("id").eq(lease.id.to_string()))
            .add(Expr::col("incarnation").eq(const_hex::encode(lease.incarnation)))
            .add(Expr::col("owner").eq(const_hex::encode(lease.owner)))
            .add(Expr::col("generation").eq(generation)))
    }

    pub(super) async fn renew_lease(
        &self,
        lease: TaskLease,
        duration: Duration,
    ) -> Result<bool, TaskStoreError> {
        let duration = lease_ms(duration)?;
        let condition = self.live_lease(lease)?;
        let statement = Query::update()
            .table(self.records_table())
            .value("lease_until", self.now().add(duration))
            .cond_where(condition.clone())
            .to_owned();
        if self
            .execute_write(&statement)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .rows_affected()
            == 1
        {
            return Ok(true);
        }
        let query = Query::select()
            .column("id")
            .from(self.records_table())
            .cond_where(condition)
            .to_owned();
        Ok(self
            .database
            .query_one(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .is_some())
    }

    pub(super) async fn release_lease(&self, lease: TaskLease) -> Result<bool, TaskStoreError> {
        self.release_on(&[lease], None).await
    }

    pub(super) async fn release_on(
        &self,
        leases: &[TaskLease],
        transaction: Option<&sea_orm::DatabaseTransaction>,
    ) -> Result<bool, TaskStoreError> {
        let matches = if let [lease] = leases {
            self.live_lease(*lease)?
        } else {
            let mut fences = Vec::with_capacity(leases.len());
            for lease in leases {
                fences.push((
                    lease.id.to_string(),
                    const_hex::encode(lease.incarnation),
                    const_hex::encode(lease.owner),
                    i64::try_from(lease.generation).map_err(|_| TaskStoreError::InvalidRecord)?,
                ));
            }
            self.live_leases()
                .add(Expr::col("id").is_in(leases.iter().map(|lease| lease.id.to_string())))
                .add(
                    Expr::tuple([
                        Expr::col("id"),
                        Expr::col("incarnation"),
                        Expr::col("owner"),
                        Expr::col("generation"),
                    ])
                    .in_tuples(fences),
                )
        };
        let scheduler = self.audit.stamp(&Actor::scheduler())?;
        let statement = Query::update()
            .table(self.records_table())
            .value("owner", Option::<String>::None)
            .value("lease_until", 0_i64)
            .value(
                "state",
                Expr::case(Expr::col("state").eq(0_i64), 0_i64).finally(1_i64),
            )
            .values(self.audit.updated(UpdatedBy::Actor(&scheduler)))
            .cond_where(matches)
            .to_owned();
        Ok(match transaction {
            Some(tx) => tx.execute(&statement).await,
            None => self.execute_write(&statement).await,
        }
        .map_err(|error| self.acquire_or_unavailable(error))?
        .rows_affected()
            == leases.len() as u64)
    }
}
