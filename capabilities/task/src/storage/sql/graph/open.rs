use super::super::audit::CREATED;
use super::{
    record, transaction, GraphDefinition, SqlTaskStore, StoredGraph, TaskLease, TaskStoreError,
    GRAPHS,
};
use crate::TaskMode;
use sea_orm::sea_query::{Expr, ExprTrait, OnConflict, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction};

impl SqlTaskStore {
    pub(super) async fn open_graph_record(
        &self,
        root: TaskLease,
        definition: GraphDefinition,
    ) -> Result<Option<StoredGraph>, TaskStoreError> {
        definition.validate()?;
        let Some(transaction) = self.graph_transaction(root).await? else {
            return Ok(None);
        };
        let result = self
            .open_graph_transaction(&transaction, root, definition)
            .await;
        transaction::complete(transaction, root, result).await
    }

    async fn open_graph_transaction(
        &self,
        transaction: &DatabaseTransaction,
        root: TaskLease,
        definition: GraphDefinition,
    ) -> Result<Option<StoredGraph>, TaskStoreError> {
        let creator = [
            self.audit.now(),
            self.root_column(root, "created_by_id"),
            self.root_column(root, "created_by_type"),
            self.audit.now(),
            self.root_column(root, "created_by_id"),
            self.root_column(root, "created_by_type"),
        ];
        let definition_values: [Expr; record::COLUMNS.len()] = [
            self.namespace.clone().into(),
            root.id.to_string().into(),
            const_hex::encode(root.incarnation).into(),
            super::super::FORMAT.into(),
            if definition.mode == TaskMode::Map {
                1_i64
            } else {
                2_i64
            }
            .into(),
            i64::from(definition.child_type.kind).into(),
            definition.child_type.identity.clone().into(),
            i64::from(definition.child_type.version).into(),
            (definition.child_result_bytes as i64).into(),
            i64::from(definition.max_children).into(),
            (definition.max_bytes as i64).into(),
            i64::from(definition.max_in_flight).into(),
            i64::from(definition.reorder_window).into(),
            definition.cancelled_child_result.to_vec().into(),
            0_i64.into(),
            0_i64.into(),
            0_i64.into(),
            0_i64.into(),
            Option::<Vec<u8>>::None.into(),
        ];
        let insert = Query::insert()
            .into_table(GRAPHS)
            .columns(record::COLUMNS.into_iter().chain(CREATED))
            .values_panic(definition_values.into_iter().chain(creator))
            .on_conflict(OnConflict::new().do_nothing_on(["root_id"]).to_owned())
            .to_owned();
        transaction
            .execute(&insert)
            .await
            .map_err(crate::storage::backend::unavailable)?;
        let graph = self
            .read_graph_record(transaction, root.id, root.incarnation)
            .await?
            .ok_or(TaskStoreError::CorruptRecord)?;
        if graph.definition.mode != definition.mode
            || graph.definition.child_type != definition.child_type
            || graph.definition.child_result_bytes != definition.child_result_bytes
            || graph.definition.cancelled_child_result != definition.cancelled_child_result
        {
            return Err(TaskStoreError::IdempotencyConflict);
        }
        let phase = match graph.phase {
            super::GraphPhase::Mapping => 3,
            super::GraphPhase::Waiting => 4,
            super::GraphPhase::Reducing => 5,
        };
        self.graph_task_phase(transaction, root, phase).await?;
        Ok(Some(graph))
    }

    /// 图记录的创建者就是 root 的提交者，在同一条 INSERT 中从 root 行复制。
    fn root_column(&self, root: TaskLease, column: &'static str) -> Expr {
        Query::select()
            .column(column)
            .from(super::super::TABLE)
            .cond_where(self.by_id(root.id))
            .and_where(Expr::col("incarnation").eq(const_hex::encode(root.incarnation)))
            .to_owned()
            .into()
    }
}
