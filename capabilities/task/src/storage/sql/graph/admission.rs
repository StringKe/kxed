use super::{
    transaction, GraphAppendOutcome, GraphChildAdmission, GraphPhase, SqlTaskStore, TaskStoreError,
    CHILDREN, GRAPHS,
};
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction};

impl SqlTaskStore {
    pub(super) async fn append_graph_child_record(
        &self,
        child: GraphChildAdmission,
    ) -> Result<GraphAppendOutcome, TaskStoreError> {
        child.validate()?;
        let Some(transaction) = self.graph_transaction(child.root).await? else {
            return Ok(GraphAppendOutcome::Fenced);
        };
        let result = self
            .append_graph_child_transaction(&transaction, &child)
            .await;
        transaction::complete(transaction, child.root, result).await
    }

    async fn append_graph_child_transaction(
        &self,
        transaction: &DatabaseTransaction,
        child: &GraphChildAdmission,
    ) -> Result<GraphAppendOutcome, TaskStoreError> {
        let graph = self
            .read_graph_record(transaction, child.root.id, child.root.incarnation)
            .await?
            .ok_or(TaskStoreError::CorruptRecord)?;
        if child.task.task_type != graph.definition.child_type {
            return Err(TaskStoreError::InvalidRecord);
        }
        let digest = const_hex::encode(blake3::derive_key(
            "kxed.task.graph.child-input.v1",
            &child.task.input,
        ));
        let query = Query::select()
            .columns([
                "format_version",
                "ordinal",
                "child_key",
                "task_id",
                "input_digest",
            ])
            .from(CHILDREN)
            .cond_where(self.graph_by_root(child.root.id, child.root.incarnation))
            .cond_where(
                Cond::any()
                    .add(Expr::col("ordinal").eq(i64::from(child.ordinal)))
                    .add(Expr::col("child_key").eq(child.key.as_str().as_bytes().to_vec())),
            )
            .to_owned();
        if let Some(row) = transaction
            .query_one(&query)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
        {
            let corrupt = |_| TaskStoreError::CorruptRecord;
            if row.try_get::<i64>("", "format_version").map_err(corrupt)? != super::super::FORMAT {
                return Err(TaskStoreError::CorruptRecord);
            }
            if row.try_get::<i64>("", "ordinal").map_err(corrupt)? != i64::from(child.ordinal)
                || row.try_get::<Vec<u8>>("", "child_key").map_err(corrupt)?
                    != child.key.as_str().as_bytes()
                || row.try_get::<String>("", "task_id").map_err(corrupt)?
                    != child.task.id.to_string()
                || row.try_get::<String>("", "input_digest").map_err(corrupt)? != digest
            {
                return Err(TaskStoreError::IdempotencyConflict);
            }
            return Ok(GraphAppendOutcome::Existing);
        }
        if graph.sealed || graph.phase != GraphPhase::Mapping {
            return Ok(GraphAppendOutcome::Sealed);
        }
        if child.ordinal != graph.emitted {
            return Err(TaskStoreError::IdempotencyConflict);
        }
        let bytes = child.task.input.len() as u64
            + graph.definition.child_result_bytes as u64
            + child.key.as_str().len() as u64;
        let reserved = graph
            .reserved_bytes
            .checked_add(bytes)
            .ok_or(TaskStoreError::InvalidRecord)?;
        if graph.emitted >= graph.definition.max_children || reserved > graph.definition.max_bytes {
            return Ok(GraphAppendOutcome::Capacity);
        }
        let incarnation = *uuid::Uuid::new_v4().as_bytes();
        transaction
            .execute(&self.insert_task(&child.task, incarnation))
            .await
            .map_err(|_| TaskStoreError::Unavailable)?;
        let insert = Query::insert()
            .into_table(CHILDREN)
            .columns([
                "namespace",
                "root_id",
                "root_incarnation",
                "format_version",
                "ordinal",
                "child_key",
                "task_id",
                "task_incarnation",
                "input_digest",
            ])
            .values_panic([
                self.namespace.clone().into(),
                child.root.id.to_string().into(),
                const_hex::encode(child.root.incarnation).into(),
                super::super::FORMAT.into(),
                i64::from(child.ordinal).into(),
                child.key.as_str().as_bytes().to_vec().into(),
                child.task.id.to_string().into(),
                const_hex::encode(incarnation).into(),
                digest.into(),
            ])
            .to_owned();
        transaction
            .execute(&insert)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?;
        let advance = Query::update()
            .table(GRAPHS)
            .value("emitted", i64::from(graph.emitted + 1))
            .value("reserved_bytes", reserved as i64)
            .cond_where(self.graph_by_root(child.root.id, child.root.incarnation))
            .to_owned();
        transaction
            .execute(&advance)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?;
        Ok(GraphAppendOutcome::Inserted)
    }
}
