use super::{
    GraphChildrenQuery, GraphProgress, SqlTaskStore, StoredGraphChild, TaskLease, TaskStoreError,
    transaction,
};
use crate::task::ChildKey;
use sea_orm::ConnectionTrait;
use sea_orm::sea_query::{Expr, ExprTrait, Order, Query};

impl SqlTaskStore {
    pub(super) async fn read_graph_progress(
        &self,
        root: TaskLease,
    ) -> Result<Option<GraphProgress>, TaskStoreError> {
        let Some(transaction) = self.graph_snapshot(root).await? else {
            return Ok(None);
        };
        let result = async {
            let Some(graph) = self
                .read_graph_record(&*transaction, root.id, root.incarnation, false)
                .await?
            else {
                return Ok(None);
            };
            let stats = self
                .graph_child_stats(
                    &*transaction,
                    root.id,
                    root.incarnation,
                    graph.emitted,
                    false,
                )
                .await?;
            Ok(Some(GraphProgress {
                graph,
                terminal_children: stats.terminal,
            }))
        }
        .await;
        transaction::complete(transaction, root, result).await
    }

    pub(super) async fn read_graph_children(
        &self,
        query: GraphChildrenQuery,
    ) -> Result<Option<Vec<StoredGraphChild>>, TaskStoreError> {
        query.validate()?;
        let Some(transaction) = self.graph_snapshot(query.root).await? else {
            return Ok(None);
        };
        let result = async {
            let graph = self
                .read_graph_record(&*transaction, query.root.id, query.root.incarnation, false)
                .await?
                .ok_or(TaskStoreError::CorruptRecord)?;
            let mut statement = Query::select()
                .columns([
                    "ordinal",
                    "child_key",
                    "format_version",
                    "task_id",
                    "task_incarnation",
                ])
                .from(self.graph_children_table())
                .cond_where(self.graph_by_root(query.root.id, query.root.incarnation))
                .order_by("ordinal", Order::Asc)
                .to_owned();
            if let Some(after) = query.after {
                statement.and_where(Expr::col("ordinal").gt(i64::from(after)));
            }
            let rows = transaction
                .query_all_raw(self.limited(&statement, query.limit as u64))
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?;
            let start = query.after.map_or(0, |ordinal| u64::from(ordinal) + 1);
            let expected = std::cmp::min(
                u64::from(graph.emitted).saturating_sub(start),
                query.limit as u64,
            );
            if rows.len() as u64 != expected {
                return Err(TaskStoreError::CorruptRecord);
            }
            let ids = rows
                .iter()
                .map(|row| row.try_get::<String>("", "task_id"))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| TaskStoreError::CorruptRecord)?;
            let mut tasks = self.child_records(&*transaction, &ids).await?;
            let mut children = Vec::with_capacity(rows.len());
            for row in rows {
                let corrupt = |_| TaskStoreError::CorruptRecord;
                if row.try_get::<i64>("", "format_version").map_err(corrupt)?
                    != super::super::FORMAT
                {
                    return Err(TaskStoreError::CorruptRecord);
                }
                let ordinal = u32::try_from(row.try_get::<i64>("", "ordinal").map_err(corrupt)?)
                    .map_err(|_| TaskStoreError::CorruptRecord)?;
                if u64::from(ordinal) != start + children.len() as u64 {
                    return Err(TaskStoreError::CorruptRecord);
                }
                let key = String::from_utf8(row.try_get("", "child_key").map_err(corrupt)?)
                    .map_err(|_| TaskStoreError::CorruptRecord)?;
                let key = ChildKey::new(key).map_err(|_| TaskStoreError::CorruptRecord)?;
                let task_key = (
                    row.try_get::<String>("", "task_id").map_err(corrupt)?,
                    row.try_get::<String>("", "task_incarnation")
                        .map_err(corrupt)?,
                );
                let task = tasks
                    .remove(&task_key)
                    .ok_or(TaskStoreError::CorruptRecord)?;
                let task = super::super::record::decode(task, self.audit)?;
                if task.admission.task_type != graph.definition.child_type
                    || task
                        .result
                        .as_ref()
                        .is_some_and(|result| result.len() > graph.definition.child_result_bytes)
                {
                    return Err(TaskStoreError::CorruptRecord);
                }
                children.push(StoredGraphChild { ordinal, key, task });
            }
            Ok(Some(children))
        }
        .await;
        transaction::complete(transaction, query.root, result).await
    }

    /// 只读计数，不锁 root：结果是两条语句之间的近似快照，进度展示不需要与结算同一时刻。
    pub(super) async fn read_batch_progress(
        &self,
        root: crate::task::TaskId,
    ) -> Result<Option<crate::task::storage::BatchProgress>, TaskStoreError> {
        use crate::task::storage::sql::FORMAT;
        let records = self.records_table();
        let children = self.graph_children_table();
        let records_name = self.table_state.tables.records.as_str();
        let children_name = self.table_state.tables.graph_children.as_str();
        let corrupt = |_| TaskStoreError::CorruptRecord;
        let query = Query::select()
            .column("incarnation")
            .from(records.clone())
            .cond_where(self.by_id(root))
            .and_where(Expr::col("format_version").eq(FORMAT))
            .to_owned();
        let found = self
            .database
            .query_one(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let Some(found) = found else {
            return Ok(None);
        };
        let incarnation: String = found.try_get("", "incarnation").map_err(corrupt)?;
        let incarnation: [u8; 16] =
            const_hex::decode_to_array(&incarnation).map_err(|_| TaskStoreError::CorruptRecord)?;
        let Some(graph) = self
            .read_graph_record(&self.database, root, incarnation, false)
            .await?
        else {
            return Ok(None);
        };
        let task = |column: &str| format!("{records_name}.{column}");
        let child = |column: &str| format!("{children_name}.{column}");
        let integer = self.driver.dialect().integer;
        let states = Query::select()
            .column((records.clone(), "state"))
            .expr_as(
                Expr::cust(format!("CAST(COUNT(*) AS {integer})")),
                "children",
            )
            .from(children.clone())
            .left_join(
                records.clone(),
                Expr::cust(format!(
                    "{} = {} AND {} = {} AND {} = {}",
                    task("namespace"),
                    child("namespace"),
                    task("id"),
                    child("task_id"),
                    task("incarnation"),
                    child("task_incarnation"),
                )),
            )
            .and_where(Expr::col((children.clone(), "namespace")).eq(self.namespace.clone()))
            .and_where(Expr::col((children.clone(), "root_id")).eq(root.to_string()))
            .and_where(Expr::col((children, "root_incarnation")).eq(const_hex::encode(incarnation)))
            .group_by_col((records, "state"))
            .to_owned();
        let rows = self
            .database
            .query_all(&states)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?;
        let mut progress = crate::task::storage::BatchProgress {
            total: graph.emitted,
            sealed: graph.sealed,
            ..Default::default()
        };
        for row in rows {
            let state: Option<i64> = row.try_get("", "state").map_err(corrupt)?;
            let count = row.try_get::<i64>("", "children").map_err(corrupt)?;
            let count = u32::try_from(count).map_err(|_| TaskStoreError::CorruptRecord)?;
            match state {
                Some(6) => progress.succeeded += count,
                Some(8) => progress.cancelled += count,
                Some(7 | 9 | 10 | 11) => progress.failed += count,
                _ => {}
            }
        }
        Ok(Some(progress))
    }
}
