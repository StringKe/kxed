use super::claim::ChildPlacement;
use super::summaries::ChildTask;
use super::{SqlTaskStore, TaskStoreError};
use crate::task::TaskId;
use sea_orm::sea_query::{Alias, Cond, Expr, ExprTrait, LockType, Query};
use sea_orm::{ConnectionTrait, QueryResult};
use std::collections::HashMap;

/// 单条语句携带的任务键上限，使绑定参数保持在三种数据库的限制内。
const KEYS_PER_STATEMENT: usize = 500;

pub(in crate::task::storage::sql) type GraphKey = (TaskId, [u8; 16]);
/// 任务记录的 id 与 incarnation 十六进制串。
pub(in crate::task::storage::sql) type TaskKey = (String, String);

pub(super) struct ChildLink {
    pub root: GraphKey,
    pub task: TaskKey,
    pub ordinal: i64,
    pub format: i64,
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

impl SqlTaskStore {
    pub(super) fn graph_keys(&self, table: Alias, roots: &[GraphKey]) -> Cond {
        Cond::all()
            .add(Expr::col((table.clone(), "namespace")).eq(self.namespace.clone()))
            .add(
                Expr::col((table.clone(), "root_id"))
                    .is_in(roots.iter().map(|(id, _)| id.to_string())),
            )
            .add(
                Expr::tuple([
                    Expr::col((table.clone(), "root_id")),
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
        self.read_links(connection, condition, false).await
    }

    pub(super) async fn links_by_root<C: ConnectionTrait>(
        &self,
        connection: &C,
        roots: &[GraphKey],
        current: bool,
    ) -> Result<Vec<ChildLink>, TaskStoreError> {
        if roots.is_empty() {
            return Ok(Vec::new());
        }
        self.read_links(
            connection,
            self.graph_keys(self.graph_children_table(), roots),
            current,
        )
        .await
    }

    pub(super) async fn links_in_ranges<C: ConnectionTrait>(
        &self,
        connection: &C,
        ranges: &[(GraphKey, u32, u32)],
        current: bool,
    ) -> Result<Vec<ChildLink>, TaskStoreError> {
        if ranges.is_empty() {
            return Ok(Vec::new());
        }
        self.read_links(connection, self.child_ranges(ranges), current)
            .await
    }

    /// 每项是一张图的 `[from, until)` ordinal 范围，条件沿 child 主键展开。
    pub(super) fn child_ranges(&self, ranges: &[(GraphKey, u32, u32)]) -> Cond {
        let children = self.graph_children_table();
        let roots = ranges.iter().map(|(root, _, _)| *root).collect::<Vec<_>>();
        let spans = ranges
            .iter()
            .fold(Cond::any(), |spans, ((id, incarnation), from, until)| {
                spans.add(
                    Cond::all()
                        .add(Expr::col((children.clone(), "root_id")).eq(id.to_string()))
                        .add(
                            Expr::col((children.clone(), "root_incarnation"))
                                .eq(const_hex::encode(incarnation)),
                        )
                        .add(Expr::col((children.clone(), "ordinal")).gte(i64::from(*from)))
                        .add(Expr::col((children.clone(), "ordinal")).lt(i64::from(*until))),
                )
            });
        self.graph_keys(children, &roots).add(spans)
    }

    async fn read_links<C: ConnectionTrait>(
        &self,
        connection: &C,
        condition: Cond,
        current: bool,
    ) -> Result<Vec<ChildLink>, TaskStoreError> {
        let children = self.graph_children_table();
        let mut query = Query::select()
            .columns(
                [
                    "root_id",
                    "root_incarnation",
                    "ordinal",
                    "format_version",
                    "task_id",
                    "task_incarnation",
                ]
                .map(|column| (children.clone(), column)),
            )
            .from(children)
            .cond_where(condition)
            .to_owned();
        if current {
            query.lock(LockType::Update);
        }
        connection
            .query_all(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .iter()
            .map(link)
            .collect()
    }

    /// 只按主键前缀读取；incarnation 不同的记录不属于该 child，按缺失处理。
    pub(super) async fn child_tasks<C: ConnectionTrait>(
        &self,
        connection: &C,
        links: &[ChildLink],
        current: bool,
    ) -> Result<HashMap<TaskKey, ChildTask>, TaskStoreError> {
        let dialect = self.driver.dialect();
        let mut tasks = HashMap::with_capacity(links.len());
        for chunk in links.chunks(KEYS_PER_STATEMENT) {
            let mut query = Query::select()
                .columns(["id", "incarnation", "state", "format_version"])
                .expr_as(
                    Expr::cust(format!(
                        "CAST(CASE WHEN lease_until > {} THEN 1 ELSE 0 END AS {})",
                        dialect.clock, dialect.integer
                    )),
                    "leased",
                )
                .from(self.records_table())
                .cond_where(self.scope())
                .and_where(Expr::col("id").is_in(chunk.iter().map(|link| link.task.0.clone())))
                .to_owned();
            if current {
                query.lock(LockType::Update);
            }
            for row in connection
                .query_all(&query)
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?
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
                .and_where(Expr::col((self.records_table(), "id")).is_in(chunk.iter().cloned()))
                .to_owned();
            for row in connection
                .query_all(&query)
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?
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
