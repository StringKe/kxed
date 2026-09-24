use super::claim::ChildPlacement;
use super::{SqlTaskStore, TaskStoreError, CHILDREN};
use crate::TaskId;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, QueryResult};
use std::cmp;
use std::collections::HashMap;

/// 单条语句携带的任务键上限，使绑定参数保持在三种数据库的限制内。
const KEYS_PER_STATEMENT: usize = 500;

pub(in crate::storage::sql) type GraphKey = (TaskId, [u8; 16]);
/// 任务记录的 id 与 incarnation 十六进制串。
pub(in crate::storage::sql) type TaskKey = (String, String);

pub(super) struct ChildLink {
    pub root: GraphKey,
    pub task: TaskKey,
    ordinal: i64,
    format: i64,
}

pub(super) struct ChildTask {
    state: i64,
    format: i64,
    leased: bool,
}

#[derive(Default)]
pub(super) struct ChildSummary {
    pub total: u64,
    pub terminal: u32,
    pub active: u32,
    pub first_pending: Option<u32>,
    last_ordinal: Option<i64>,
    invalid: bool,
}

impl ChildLink {
    pub fn placement(&self) -> Result<ChildPlacement, TaskStoreError> {
        if self.format != super::super::FORMAT {
            return Err(TaskStoreError::CorruptRecord);
        }
        Ok(ChildPlacement {
            root: self.root.0,
            incarnation: self.root.1,
            ordinal: u32::try_from(self.ordinal).map_err(|_| TaskStoreError::CorruptRecord)?,
        })
    }
}

impl ChildSummary {
    /// 已锁 root 的统计必须与图记录的 emitted 完全一致，任何缺失或越界的 child 都是损坏。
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

/// child 链接与任务状态分两条单表语句读取后在进程内配对。关联子查询依赖 namespace 统计，
/// 新 namespace 或近空时的 ANALYZE 会让 PostgreSQL 为每个 child 走只带 namespace 条件的索引，逐行扫描整个 namespace。
pub(super) fn summarize(
    links: &[ChildLink],
    tasks: &HashMap<TaskKey, ChildTask>,
) -> HashMap<GraphKey, ChildSummary> {
    let mut summaries = HashMap::<GraphKey, ChildSummary>::new();
    for link in links {
        let summary = summaries.entry(link.root).or_default();
        summary.total += 1;
        summary.last_ordinal = cmp::max(summary.last_ordinal, Some(link.ordinal));
        let task = tasks
            .get(&link.task)
            .filter(|task| task.format == super::super::FORMAT);
        let (Some(task), Ok(ordinal)) = (task, u32::try_from(link.ordinal)) else {
            summary.invalid = true;
            continue;
        };
        summary.invalid |= link.format != super::super::FORMAT;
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

impl SqlTaskStore {
    pub(super) fn graph_keys(&self, table: &'static str, roots: &[GraphKey]) -> Cond {
        Cond::all()
            .add(Expr::col((table, "namespace")).eq(self.namespace.clone()))
            .add(Expr::col((table, "root_id")).is_in(roots.iter().map(|(id, _)| id.to_string())))
            .add(
                Expr::tuple([
                    Expr::col((table, "root_id")),
                    Expr::col((table, "root_incarnation")),
                ])
                .in_tuples(
                    roots
                        .iter()
                        .map(|(id, incarnation)| (id.to_string(), const_hex::encode(incarnation))),
                ),
            )
    }

    pub(super) async fn links_by_task<C: ConnectionTrait>(
        &self,
        connection: &C,
        tasks: &[TaskKey],
    ) -> Result<Vec<ChildLink>, TaskStoreError> {
        let condition = Cond::all()
            .add(Expr::col("namespace").eq(self.namespace.clone()))
            .add(Expr::col("task_id").is_in(tasks.iter().map(|(id, _)| id.clone())))
            .add(
                Expr::tuple([Expr::col("task_id"), Expr::col("task_incarnation")])
                    .in_tuples(tasks.iter().cloned()),
            );
        self.read_links(connection, condition).await
    }

    pub(super) async fn links_by_root<C: ConnectionTrait>(
        &self,
        connection: &C,
        roots: &[GraphKey],
    ) -> Result<Vec<ChildLink>, TaskStoreError> {
        if roots.is_empty() {
            return Ok(Vec::new());
        }
        self.read_links(connection, self.graph_keys(CHILDREN, roots))
            .await
    }

    async fn read_links<C: ConnectionTrait>(
        &self,
        connection: &C,
        condition: Cond,
    ) -> Result<Vec<ChildLink>, TaskStoreError> {
        let query = Query::select()
            .columns(
                [
                    "root_id",
                    "root_incarnation",
                    "ordinal",
                    "format_version",
                    "task_id",
                    "task_incarnation",
                ]
                .map(|column| (CHILDREN, column)),
            )
            .from(CHILDREN)
            .cond_where(condition)
            .to_owned();
        connection
            .query_all(&query)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .iter()
            .map(link)
            .collect()
    }

    /// 只按主键前缀读取；incarnation 不同的记录不属于该 child，按缺失处理。
    pub(super) async fn child_tasks<C: ConnectionTrait>(
        &self,
        connection: &C,
        links: &[ChildLink],
    ) -> Result<HashMap<TaskKey, ChildTask>, TaskStoreError> {
        let dialect = self.driver.dialect();
        let mut tasks = HashMap::with_capacity(links.len());
        for chunk in links.chunks(KEYS_PER_STATEMENT) {
            let query = Query::select()
                .columns(["id", "incarnation", "state", "format_version"])
                .expr_as(
                    Expr::cust(format!(
                        "CAST(CASE WHEN lease_until > {} THEN 1 ELSE 0 END AS {})",
                        dialect.clock, dialect.integer
                    )),
                    "leased",
                )
                .from(super::super::TABLE)
                .cond_where(self.scope())
                .and_where(Expr::col("id").is_in(chunk.iter().map(|link| link.task.0.clone())))
                .to_owned();
            for row in connection
                .query_all(&query)
                .await
                .map_err(|_| TaskStoreError::Unavailable)?
            {
                let corrupt = |_| TaskStoreError::CorruptRecord;
                let key = (
                    row.try_get::<String>("", "id").map_err(corrupt)?,
                    row.try_get::<String>("", "incarnation").map_err(corrupt)?,
                );
                let task = ChildTask {
                    state: row.try_get("", "state").map_err(corrupt)?,
                    format: row.try_get("", "format_version").map_err(corrupt)?,
                    leased: row.try_get::<i64>("", "leased").map_err(corrupt)? == 1,
                };
                tasks.insert(key, task);
            }
        }
        Ok(tasks)
    }

    /// 整行读取，按记录自身的 id 与 incarnation 建索引，调用方用 child 链接上的键配对。
    pub(super) async fn child_records<C: ConnectionTrait>(
        &self,
        connection: &C,
        ids: &[String],
    ) -> Result<HashMap<TaskKey, QueryResult>, TaskStoreError> {
        let mut records = HashMap::with_capacity(ids.len());
        for chunk in ids.chunks(KEYS_PER_STATEMENT) {
            let query = self
                .select()
                .and_where(Expr::col((super::super::TABLE, "id")).is_in(chunk.iter().cloned()))
                .to_owned();
            for row in connection
                .query_all(&query)
                .await
                .map_err(|_| TaskStoreError::Unavailable)?
            {
                let corrupt = |_| TaskStoreError::CorruptRecord;
                let key = (
                    row.try_get::<String>("", "id").map_err(corrupt)?,
                    row.try_get::<String>("", "incarnation").map_err(corrupt)?,
                );
                records.insert(key, row);
            }
        }
        Ok(records)
    }
}

fn link(row: &QueryResult) -> Result<ChildLink, TaskStoreError> {
    let corrupt = |_| TaskStoreError::CorruptRecord;
    let text = |name| row.try_get::<String>("", name).map_err(corrupt);
    Ok(ChildLink {
        root: (
            text("root_id")?
                .parse()
                .map_err(|_| TaskStoreError::CorruptRecord)?,
            const_hex::decode_to_array(text("root_incarnation")?)
                .map_err(|_| TaskStoreError::CorruptRecord)?,
        ),
        ordinal: row.try_get("", "ordinal").map_err(corrupt)?,
        format: row.try_get("", "format_version").map_err(corrupt)?,
        task: (text("task_id")?, text("task_incarnation")?),
    })
}
