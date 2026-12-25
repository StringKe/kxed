use super::super::audit::UpdatedBy;
use super::{
    GraphAppendOutcome, GraphChildBatch, GraphPhase, SqlTaskStore, TaskStoreError, transaction,
};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction};

const LINK_COLUMNS: [&str; 9] = [
    "namespace",
    "root_id",
    "root_incarnation",
    "format_version",
    "ordinal",
    "child_key",
    "task_id",
    "task_incarnation",
    "input_digest",
];

impl SqlTaskStore {
    pub(super) async fn append_graph_children_record(
        &self,
        batch: GraphChildBatch,
    ) -> Result<GraphAppendOutcome, TaskStoreError> {
        batch.validate()?;
        let store = self.clone();
        self.detach(|cutoff| async move {
            let Some(transaction) = store.graph_transaction_until(batch.root, cutoff).await? else {
                return Ok(GraphAppendOutcome::Fenced);
            };
            let result = store
                .append_graph_children_transaction(&transaction, &batch)
                .await;
            transaction::complete(transaction, batch.root, result).await
        })
        .await
    }

    async fn append_graph_children_transaction(
        &self,
        transaction: &DatabaseTransaction,
        batch: &GraphChildBatch,
    ) -> Result<GraphAppendOutcome, TaskStoreError> {
        let graph = self
            .read_graph_record(transaction, batch.root.id, batch.root.incarnation, true)
            .await?
            .ok_or(TaskStoreError::CorruptRecord)?;
        if batch
            .children
            .iter()
            .any(|child| child.task.task_type != graph.definition.child_type)
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        let digests: Vec<String> = batch
            .children
            .iter()
            .map(|child| {
                const_hex::encode(blake3::derive_key(
                    "kxed.task.graph.child-input.v1",
                    &child.task.input,
                ))
            })
            .collect();
        let existing = self
            .existing_graph_children(transaction, batch, &digests)
            .await?;
        let Some(fresh) = existing.iter().position(|found| !found) else {
            return Ok(GraphAppendOutcome::Existing);
        };
        if graph.sealed || graph.phase != GraphPhase::Mapping {
            return Ok(GraphAppendOutcome::Sealed);
        }
        // 新子任务必须是本批的连续后缀，并且从图当前的 emitted 开始。
        if existing[fresh..].iter().any(|found| *found)
            || batch.children[fresh].ordinal != graph.emitted
        {
            return Err(TaskStoreError::IdempotencyConflict);
        }
        let fresh = &batch.children[fresh..];
        let mut reserved = graph.reserved_bytes;
        for child in fresh {
            let bytes = child.task.input.len() as u64
                + graph.definition.child_result_bytes as u64
                + child.key.as_str().len() as u64;
            reserved = reserved
                .checked_add(bytes)
                .ok_or(TaskStoreError::InvalidRecord)?;
        }
        let emitted = graph.emitted.saturating_add(fresh.len() as u32);
        if emitted > graph.definition.max_children || reserved > graph.definition.max_bytes {
            return Ok(GraphAppendOutcome::Capacity);
        }
        let incarnations: Vec<[u8; 16]> = fresh
            .iter()
            .map(|_| *uuid::Uuid::new_v4().as_bytes())
            .collect();
        let stamps = fresh
            .iter()
            .map(|child| self.audit.stamp(&child.task.actor))
            .collect::<Result<Vec<_>, _>>()?;
        let tasks = self.insert_tasks(
            fresh
                .iter()
                .zip(&incarnations)
                .zip(&stamps)
                .map(|((child, incarnation), by)| (&child.task, *incarnation, by)),
        )?;
        transaction
            .execute(&tasks)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let digests = &digests[digests.len() - fresh.len()..];
        let rows = fresh
            .iter()
            .zip(&incarnations)
            .zip(digests)
            .zip(&stamps)
            .map(|(((child, incarnation), digest), by)| {
                let link: Vec<Expr> = vec![
                    self.namespace.clone().into(),
                    batch.root.id.to_string().into(),
                    const_hex::encode(batch.root.incarnation).into(),
                    super::super::FORMAT.into(),
                    i64::from(child.ordinal).into(),
                    child.key.as_str().as_bytes().to_vec().into(),
                    child.task.id.to_string().into(),
                    const_hex::encode(incarnation).into(),
                    digest.clone().into(),
                ];
                (link, self.audit.by(by))
            });
        let links = self
            .audit
            .insert(self.graph_children_table(), &LINK_COLUMNS, rows)?;
        transaction
            .execute(&links)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let advance = Query::update()
            .table(self.graphs_table())
            .value("emitted", i64::from(emitted))
            .value("reserved_bytes", reserved as i64)
            .values(self.audit.updated(UpdatedBy::Creator))
            .cond_where(self.graph_by_root(batch.root.id, batch.root.incarnation))
            .to_owned();
        transaction
            .execute(&advance)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        Ok(GraphAppendOutcome::Inserted)
    }

    /// 与本批任一 ordinal 或 key 相交的已存记录必须与同 ordinal 的子任务完全相同。
    async fn existing_graph_children(
        &self,
        transaction: &DatabaseTransaction,
        batch: &GraphChildBatch,
        digests: &[String],
    ) -> Result<Vec<bool>, TaskStoreError> {
        let first = batch.children[0].ordinal;
        let last = batch.children[batch.children.len() - 1].ordinal;
        let keys = batch
            .children
            .iter()
            .map(|child| child.key.as_str().as_bytes().to_vec());
        let mut query = Query::select()
            .columns([
                "format_version",
                "ordinal",
                "child_key",
                "task_id",
                "input_digest",
            ])
            .from(self.graph_children_table())
            .cond_where(self.graph_by_root(batch.root.id, batch.root.incarnation))
            .cond_where(
                Cond::any()
                    .add(Expr::col("ordinal").between(i64::from(first), i64::from(last)))
                    .add(Expr::col("child_key").is_in(keys)),
            )
            .to_owned();
        if transaction.get_database_backend() == sea_orm::DbBackend::MySql {
            query.lock_exclusive();
        }
        let rows = transaction
            .query_all(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let mut existing = vec![false; batch.children.len()];
        let corrupt = |_| TaskStoreError::CorruptRecord;
        for row in rows {
            if row.try_get::<i64>("", "format_version").map_err(corrupt)? != super::super::FORMAT {
                return Err(TaskStoreError::CorruptRecord);
            }
            let index = row
                .try_get::<i64>("", "ordinal")
                .map_err(corrupt)?
                .checked_sub(i64::from(first))
                .and_then(|offset| usize::try_from(offset).ok())
                .filter(|index| *index < batch.children.len())
                .ok_or(TaskStoreError::IdempotencyConflict)?;
            let child = &batch.children[index];
            if row.try_get::<Vec<u8>>("", "child_key").map_err(corrupt)?
                != child.key.as_str().as_bytes()
                || row.try_get::<String>("", "task_id").map_err(corrupt)?
                    != child.task.id.to_string()
                || row.try_get::<String>("", "input_digest").map_err(corrupt)? != digests[index]
            {
                return Err(TaskStoreError::IdempotencyConflict);
            }
            existing[index] = true;
        }
        Ok(existing)
    }
}
