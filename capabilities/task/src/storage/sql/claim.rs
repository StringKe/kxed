use super::{
    record, SqlTaskStore, StoredTask, TaskClaim, TaskLease, TaskStoreError, FORMAT, TABLE,
};
use crate::storage::lease_millis;
use crate::TaskId;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Order, Query, UpdateStatement};
use sea_orm::ConnectionTrait;
use std::collections::{BTreeMap, HashMap};

impl SqlTaskStore {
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
        let eligible = self
            .select()
            .cond_where(self.claimable())
            .cond_where(declarations)
            .to_owned();
        let query = self
            .with_graph_parent(eligible)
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
        let mut roots = Vec::new();
        let mut children = BTreeMap::new();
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
            let lease = TaskLease {
                id,
                incarnation,
                owner: request.owner,
                generation: next as u64,
            };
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
            if let Some(placement) = placement {
                children
                    .entry((placement.root, placement.incarnation))
                    .or_insert_with(Vec::new)
                    .push((placement.ordinal, lease, statement));
            } else {
                roots.push((lease, statement));
            }
        }
        for ((root, incarnation), candidates) in children {
            claimed.extend(
                self.claim_graph_children(root, incarnation, candidates)
                    .await?,
            );
        }
        claimed.extend(self.claim_root_batch(roots).await?);
        claimed.sort_by_key(|record| (record.admission.due_unix_millis, record.admission.id));
        Ok(claimed)
    }

    async fn claim_root_batch(
        &self,
        mut candidates: Vec<(TaskLease, UpdateStatement)>,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        // 同批共享一次提交；固定锁顺序避免多个领取者反向等待同一批行。
        candidates.sort_by_key(|(lease, _)| lease.id);
        let transaction = self.begin_transaction().await?;
        let mut leases = HashMap::with_capacity(candidates.len());
        for (lease, statement) in candidates {
            if transaction
                .execute(&statement)
                .await
                .map_err(|_| TaskStoreError::Unavailable)?
                .rows_affected()
                == 1
            {
                leases.insert(lease.id, lease);
            }
        }
        let claimed = self.read_claimed_batch(&transaction, &leases).await?;
        transaction
            .commit()
            .await
            .map_err(|_| TaskStoreError::Unavailable)?;
        Ok(claimed)
    }

    pub(super) async fn read_claimed_batch<C: ConnectionTrait>(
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
                .map_err(|_| TaskStoreError::Unavailable)?
            {
                let record = record::decode(row)?;
                if record.lease.as_ref() == leases.get(&record.admission.id) {
                    claimed.push(record);
                }
            }
        }
        Ok(claimed)
    }
}
