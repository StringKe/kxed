use super::claim::graph_key;
use super::links::{ChildLink, GraphKey, TaskKey};
use super::{SqlTaskStore, TaskStoreError};
use crate::task::storage::sql::FORMAT;
use sea_orm::sea_query::{Cond, Expr, Query};
use sea_orm::{ConnectionTrait, QueryResult};
use std::cmp;
use std::collections::HashMap;

pub(super) struct ChildTask {
    pub state: i64,
    pub format: i64,
    pub leased: bool,
}

#[derive(Default)]
pub(super) struct ChildSummary {
    pub total: u64,
    pub terminal: u32,
    pub active: u32,
    pub first_pending: Option<u32>,
    pub first_ordinal: Option<i64>,
    pub last_ordinal: Option<i64>,
    pub invalid: bool,
}

impl ChildSummary {
    /// 已锁 root 或同一快照内的统计必须与图记录的 emitted 完全一致，任何缺失或越界的 child 都是损坏。
    pub fn verify(&self, emitted: u32) -> Result<(), TaskStoreError> {
        if self.invalid
            || self.total != u64::from(emitted)
            || self
                .last_ordinal
                .is_some_and(|ordinal| ordinal >= i64::from(emitted))
        {
            return Err(TaskStoreError::CorruptRecord);
        }
        Ok(())
    }
}

impl SqlTaskStore {
    /// 按 root 汇总 child 数量、在途数与第一个未结束的 ordinal。
    pub(super) async fn child_summaries<C: ConnectionTrait>(
        &self,
        connection: &C,
        roots: &[GraphKey],
        writing: bool,
    ) -> Result<HashMap<GraphKey, ChildSummary>, TaskStoreError> {
        if roots.is_empty() {
            return Ok(HashMap::new());
        }
        let current = writing && connection.get_database_backend() == sea_orm::DbBackend::MySql;
        if current || !self.driver.aggregates_child_stats() {
            let links = self.links_by_root(connection, roots, current).await?;
            let tasks = self.child_tasks(connection, &links, current).await?;
            return Ok(summarize(&links, &tasks));
        }
        self.aggregate_children(
            connection,
            self.graph_keys(self.graph_children_table(), roots),
        )
        .await
    }

    /// 一条语句按 root 汇总满足 `children` 条件的 child；只用于 `aggregates_child_stats` 的后端。
    pub(super) async fn aggregate_children<C: ConnectionTrait>(
        &self,
        connection: &C,
        children: Cond,
    ) -> Result<HashMap<GraphKey, ChildSummary>, TaskStoreError> {
        let dialect = self.driver.dialect();
        let children_table = self.graph_children_table();
        let records = self.records_table();
        let children_name = self.table_state.tables.graph_children.as_str();
        let records_name = self.table_state.tables.records.as_str();
        let child = |column: &str| format!("{children_name}.{column}");
        let task = |column: &str| format!("{records_name}.{column}");
        let valid = format!("{} = {FORMAT}", task("format_version"));
        let pending = format!("{valid} AND {} BETWEEN 0 AND 5", task("state"));
        let ordinal = child("ordinal");
        let ordinal_range = format!("{ordinal} BETWEEN 0 AND {}", u32::MAX);
        let invalid = format!(
            "{} IS NULL OR NOT ({valid}) OR {} <> {FORMAT} OR NOT ({ordinal_range}) OR {} NOT BETWEEN 0 AND 10",
            task("id"),
            child("format_version"),
            task("state"),
        );
        let integer =
            |expression: String| Expr::cust(format!("CAST({expression} AS {})", dialect.integer));
        let query = Query::select()
            .column((children_table.clone(), "root_id"))
            .column((children_table.clone(), "root_incarnation"))
            .expr_as(integer("COUNT(*)".to_owned()), "total")
            .expr_as(integer(format!("MIN({ordinal})")), "first_ordinal")
            .expr_as(integer(format!("MAX({ordinal})")), "last_ordinal")
            .expr_as(
                integer(format!("SUM(CASE WHEN {invalid} THEN 1 ELSE 0 END)")),
                "invalid",
            )
            .expr_as(
                integer(format!(
                    "SUM(CASE WHEN {valid} AND {} BETWEEN 6 AND 10 THEN 1 ELSE 0 END)",
                    task("state")
                )),
                "terminal",
            )
            .expr_as(
                integer(format!(
                    "SUM(CASE WHEN {pending} AND {} > {} THEN 1 ELSE 0 END)",
                    task("lease_until"),
                    dialect.clock
                )),
                "active",
            )
            .expr_as(
                integer(format!(
                    "MIN(CASE WHEN {pending} AND {ordinal_range} THEN {ordinal} END)"
                )),
                "first_pending",
            )
            .from(children_table.clone())
            .left_join(
                records,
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
            .cond_where(children)
            .group_by_col((children_table.clone(), "root_id"))
            .group_by_col((children_table, "root_incarnation"))
            .to_owned();
        connection
            .query_all(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .iter()
            .map(|row| Ok((graph_key(row)?, aggregated(row)?)))
            .collect()
    }
}

fn aggregated(row: &QueryResult) -> Result<ChildSummary, TaskStoreError> {
    let corrupt = |_| TaskStoreError::CorruptRecord;
    let count = |name| -> Result<u32, TaskStoreError> {
        u32::try_from(row.try_get::<i64>("", name).map_err(corrupt)?)
            .map_err(|_| TaskStoreError::CorruptRecord)
    };
    let first_pending = row
        .try_get::<Option<i64>>("", "first_pending")
        .map_err(corrupt)?
        .map(u32::try_from)
        .transpose()
        .map_err(|_| TaskStoreError::CorruptRecord)?;
    Ok(ChildSummary {
        total: u64::from(count("total")?),
        terminal: count("terminal")?,
        active: count("active")?,
        first_pending,
        first_ordinal: row.try_get("", "first_ordinal").map_err(corrupt)?,
        last_ordinal: row.try_get("", "last_ordinal").map_err(corrupt)?,
        invalid: count("invalid")? > 0,
    })
}

/// 将分两条单表语句读出的子任务链接与任务状态在进程内配对汇总，规避 PostgreSQL 在新命名空间统计信息缺失时退化为全命名空间扫描。
fn summarize(
    links: &[ChildLink],
    tasks: &HashMap<TaskKey, ChildTask>,
) -> HashMap<GraphKey, ChildSummary> {
    let mut summaries = HashMap::<GraphKey, ChildSummary>::new();
    for link in links {
        let summary = summaries.entry(link.root).or_default();
        summary.total += 1;
        summary.first_ordinal = Some(
            summary
                .first_ordinal
                .map_or(link.ordinal, |first| cmp::min(first, link.ordinal)),
        );
        summary.last_ordinal = cmp::max(summary.last_ordinal, Some(link.ordinal));
        let task = tasks.get(&link.task).filter(|task| task.format == FORMAT);
        let (Some(task), Ok(ordinal)) = (task, u32::try_from(link.ordinal)) else {
            summary.invalid = true;
            continue;
        };
        summary.invalid |= link.format != FORMAT;
        match task.state {
            0..=5 => {
                summary.first_pending = Some(
                    summary
                        .first_pending
                        .map_or(ordinal, |first| cmp::min(first, ordinal)),
                );
                summary.active += u32::from(task.leased);
            }
            6..=10 => summary.terminal += 1,
            _ => summary.invalid = true,
        }
    }
    summaries
}
