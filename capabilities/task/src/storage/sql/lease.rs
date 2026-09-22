use super::{
    record, SqlTaskStore, StoredTask, TaskClaim, TaskLease, TaskStoreError, FORMAT, TABLE,
};
use crate::storage::lease_millis;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Order, Query};
use sea_orm::ConnectionTrait;
use std::time::Duration;

impl SqlTaskStore {
    fn claimable(&self) -> Cond {
        Cond::all()
            .add(Expr::col("state").is_in(0_i64..6))
            .add(Expr::col("due_unix_millis").lte(self.now()))
            .add(Expr::col("lease_until").lte(self.now()))
    }

    pub(super) fn live_lease(&self, lease: TaskLease) -> Result<Cond, TaskStoreError> {
        let generation =
            i64::try_from(lease.generation).map_err(|_| TaskStoreError::InvalidRecord)?;
        Ok(self
            .by_id(lease.id)
            .add(Expr::col("incarnation").eq(const_hex::encode(lease.incarnation)))
            .add(Expr::col("format_version").eq(FORMAT))
            .add(Expr::col("owner").eq(const_hex::encode(lease.owner)))
            .add(Expr::col("generation").eq(generation))
            .add(Expr::col("state").is_in(0_i64..6))
            .add(Expr::col("lease_until").gt(self.now())))
    }

    pub(super) async fn claim_records(
        &self,
        request: TaskClaim,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        request.validate()?;
        let duration = lease_millis(request.lease_for)?;
        let declarations =
            request
                .declarations
                .into_iter()
                .fold(Cond::any(), |condition, declaration| {
                    condition.add(
                        Cond::all()
                            .add(Expr::col("kind").eq(i64::from(declaration.kind)))
                            .add(Expr::col("identity").eq(declaration.identity))
                            .add(Expr::col("version").eq(i64::from(declaration.version))),
                    )
                });
        let query = self
            .with_graph_parent(self.select())
            .cond_where(self.claimable())
            .cond_where(declarations)
            .order_by("due_unix_millis", Order::Asc)
            .order_by("id", Order::Asc)
            .limit(request.limit as u64)
            .to_owned();
        let rows = self
            .database
            .query_all(&query)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?;
        let mut claimed = Vec::with_capacity(rows.len());
        for row in rows {
            let placement = super::graph::claim::placement(&row)?;
            let incarnation = record::incarnation(&row)?;
            let generation = row
                .try_get::<i64>("", "generation")
                .map_err(|_| TaskStoreError::CorruptRecord)?;
            let next = generation
                .checked_add(1)
                .ok_or(TaskStoreError::CorruptRecord)?;
            let record = record::decode(row)?;
            let id = record.admission.id;
            let statement = Query::update()
                .table(TABLE)
                .value("owner", const_hex::encode(request.owner))
                .value("generation", next)
                .value("lease_until", self.now().add(duration))
                .value("state", 2_i64)
                .cond_where(self.by_id(id))
                .cond_where(self.claimable())
                .and_where(Expr::col("format_version").eq(FORMAT))
                .and_where(Expr::col("incarnation").eq(const_hex::encode(incarnation)))
                .and_where(Expr::col("generation").eq(generation))
                .to_owned();
            let acquired = match placement {
                Some(placement) => self.claim_graph_child(id, placement, statement).await?,
                None => {
                    self.database
                        .execute(&statement)
                        .await
                        .map_err(|_| TaskStoreError::Unavailable)?
                        .rows_affected()
                        == 1
                }
            };
            if acquired {
                let lease = TaskLease {
                    id,
                    incarnation,
                    owner: request.owner,
                    generation: next as u64,
                };
                if let Some(record) = self
                    .read(id)
                    .await?
                    .filter(|record| record.lease == Some(lease))
                {
                    claimed.push(record);
                }
            }
        }
        Ok(claimed)
    }

    pub(super) async fn renew_lease(
        &self,
        lease: TaskLease,
        duration: Duration,
    ) -> Result<bool, TaskStoreError> {
        let duration = lease_millis(duration)?;
        let condition = self.live_lease(lease)?;
        let statement = Query::update()
            .table(TABLE)
            .value("lease_until", self.now().add(duration))
            .cond_where(condition.clone())
            .to_owned();
        if self
            .database
            .execute(&statement)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .rows_affected()
            == 1
        {
            return Ok(true);
        }
        let query = Query::select()
            .column("id")
            .from(TABLE)
            .cond_where(condition)
            .to_owned();
        Ok(self
            .database
            .query_one(&query)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .is_some())
    }

    pub(super) async fn release_lease(&self, lease: TaskLease) -> Result<bool, TaskStoreError> {
        let statement = Query::update()
            .table(TABLE)
            .value("owner", Option::<String>::None)
            .value("lease_until", 0_i64)
            .value("state", 1_i64)
            .cond_where(self.live_lease(lease)?)
            .to_owned();
        Ok(self
            .database
            .execute(&statement)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .rows_affected()
            == 1)
    }
}
