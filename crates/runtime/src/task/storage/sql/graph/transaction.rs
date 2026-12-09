use super::links::GraphKey;
use super::{record, SqlTaskStore, StoredGraph, TaskLease, TaskStoreError};
use crate::task::storage::sql::transaction::{Cutoff, SqlTransaction};
use crate::task::TaskId;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query, UpdateStatement};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use std::collections::{HashMap, HashSet};

impl SqlTaskStore {
    pub(super) fn graph_by_root(&self, id: TaskId, incarnation: [u8; 16]) -> Cond {
        self.scope()
            .add(Expr::col("root_id").eq(id.to_string()))
            .add(Expr::col("root_incarnation").eq(const_hex::encode(incarnation)))
    }

    /// 在结算语句的条件里排除这条记录的图记录：命中就是非图任务的结算，一条语句完成，不必先读图记录。
    pub(in crate::task::storage::sql) fn finish_unless_graph(
        &self,
        statement: &UpdateStatement,
        id: TaskId,
        incarnation: [u8; 16],
    ) -> UpdateStatement {
        let graph = Query::select()
            .expr(Expr::val(1_i64))
            .from(self.graphs_table())
            .cond_where(self.graph_by_root(id, incarnation))
            .to_owned();
        statement
            .clone()
            .and_where(Expr::exists(graph).not())
            .to_owned()
    }

    pub(super) async fn graph_transaction(
        &self,
        root: TaskLease,
    ) -> Result<Option<SqlTransaction>, TaskStoreError> {
        self.graph_transaction_until(root, Cutoff::default()).await
    }

    pub(super) async fn graph_transaction_until(
        &self,
        root: TaskLease,
        cutoff: Cutoff,
    ) -> Result<Option<SqlTransaction>, TaskStoreError> {
        let transaction = self.begin_locked_read_until(cutoff).await?;
        let condition = self.live_lease(root)?;
        if !self.lock_graph_root(&transaction, condition).await? {
            transaction
                .rollback()
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?;
            return Ok(None);
        }
        Ok(Some(transaction))
    }

    /// 进度与结果页只读，在同一快照里校验 fence 后读取；持有 root 锁会与 emit、检查点和续租互相排队。
    pub(super) async fn graph_snapshot(
        &self,
        root: TaskLease,
    ) -> Result<Option<SqlTransaction>, TaskStoreError> {
        let transaction = self.begin_read().await?;
        if !self
            .root_is_live(&transaction, self.live_lease(root)?)
            .await?
        {
            transaction
                .rollback()
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?;
            return Ok(None);
        }
        Ok(Some(transaction))
    }

    pub(super) async fn lock_graph_root(
        &self,
        transaction: &DatabaseTransaction,
        condition: Cond,
    ) -> Result<bool, TaskStoreError> {
        if !self.driver.row_locks() {
            // SQLite 先取得写锁，避免两个读事务同时升级。
            let lock = Query::update()
                .table(self.records_table())
                .value("lease_until", Expr::col("lease_until"))
                .cond_where(condition.clone())
                .to_owned();
            transaction
                .execute(&lock)
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?;
        } else {
            // 行锁不需要制造一份新行版本；图快照也不能为了互斥产生无效 UPDATE。
            let lock = Query::select()
                .column("id")
                .from(self.records_table())
                .cond_where(condition.clone())
                .lock_exclusive()
                .to_owned();
            transaction
                .query_one(&lock)
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?;
        }
        // 等待锁期间租约可能过期，必须在取得锁后重新检查数据库时钟与 fence。
        self.root_is_live(transaction, condition).await
    }

    async fn root_is_live(
        &self,
        transaction: &DatabaseTransaction,
        condition: Cond,
    ) -> Result<bool, TaskStoreError> {
        let query = Query::select()
            .column("id")
            .from(self.records_table())
            .cond_where(condition)
            .to_owned();
        Ok(transaction
            .query_one(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .is_some())
    }

    /// 领取配额互斥锁加在图记录行而非 root 任务行上，避免阻塞 root 检查点与续租；其他事务持锁的图行在本轮整图跳过，无法解码的行记为 `None` 供隔离。
    pub(super) async fn lock_claim_graphs(
        &self,
        transaction: &DatabaseTransaction,
        roots: &[GraphKey],
    ) -> Result<HashMap<GraphKey, Option<StoredGraph>>, TaskStoreError> {
        if !self.driver.row_locks() {
            // SQLite 先取得写锁，root 状态与图统计都在串行化的写事务中读取。
            let lock = Query::update()
                .table(self.records_table())
                .value("lease_until", Expr::col("lease_until"))
                .cond_where(self.claim_roots(roots))
                .to_owned();
            transaction
                .execute(&lock)
                .await
                .map_err(|error| self.acquire_or_unavailable(error))?;
        }
        let graphs = self.graphs_table();
        let base = Query::select()
            .columns(record::COLUMNS.map(|column| (graphs.clone(), column)))
            .from(graphs.clone())
            .to_owned();
        let rows = roots
            .iter()
            .map(|root| self.graph_keys(graphs.clone(), std::slice::from_ref(root)))
            .collect();
        let mut locked = HashMap::with_capacity(roots.len());
        for row in self
            .driver
            .lock_skipping(transaction, base, self.graph_keys(graphs, roots), rows)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
        {
            let key = super::claim::graph_key(&row)?;
            let graph = match record::decode(row) {
                Ok(graph) => Some(graph),
                Err(TaskStoreError::CorruptRecord) => None,
                Err(error) => return Err(error),
            };
            locked.insert(key, graph);
        }
        Ok(locked)
    }

    /// 无锁读仍在推进中的 root；读已提交下不等待正在写 root 行的检查点或续租。
    pub(super) async fn live_claim_roots(
        &self,
        transaction: &DatabaseTransaction,
        roots: &[GraphKey],
    ) -> Result<HashSet<GraphKey>, TaskStoreError> {
        let query = Query::select()
            .columns(["id", "incarnation"])
            .from(self.records_table())
            .cond_where(self.claim_roots(roots))
            .to_owned();
        transaction
            .query_all(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .into_iter()
            .map(|row| {
                let id: TaskId = row
                    .try_get::<String>("", "id")
                    .map_err(|_| TaskStoreError::CorruptRecord)?
                    .parse()
                    .map_err(|_| TaskStoreError::CorruptRecord)?;
                Ok((id, super::super::record::incarnation(&row)?))
            })
            .collect()
    }

    /// 无锁读已存在的图记录，区分被其他事务持有的图与缺失的图。
    pub(super) async fn present_graphs(
        &self,
        transaction: &DatabaseTransaction,
        roots: &[GraphKey],
    ) -> Result<HashSet<GraphKey>, TaskStoreError> {
        let graphs = self.graphs_table();
        let query = Query::select()
            .columns(["root_id", "root_incarnation"])
            .from(graphs.clone())
            .cond_where(self.graph_keys(graphs, roots))
            .to_owned();
        transaction
            .query_all(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .iter()
            .map(super::claim::graph_key)
            .collect()
    }

    fn claim_roots(&self, roots: &[(TaskId, [u8; 16])]) -> Cond {
        self.scope()
            .add(Expr::col("id").is_in(roots.iter().map(|(id, _)| id.to_string())))
            .add(
                Expr::tuple([Expr::col("id"), Expr::col("incarnation")]).in_tuples(
                    roots
                        .iter()
                        .map(|(id, incarnation)| (id.to_string(), const_hex::encode(incarnation))),
                ),
            )
            .add(Expr::col("format_version").eq(super::super::FORMAT))
            .add(Expr::col("state").is_in(0_i64..6))
    }

    pub(in crate::task::storage::sql) async fn read_graph_record<C: ConnectionTrait>(
        &self,
        connection: &C,
        id: TaskId,
        incarnation: [u8; 16],
    ) -> Result<Option<StoredGraph>, TaskStoreError> {
        let query = Query::select()
            .columns(record::COLUMNS)
            .from(self.graphs_table())
            .cond_where(self.graph_by_root(id, incarnation))
            .to_owned();
        connection
            .query_one(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
            .map(record::decode)
            .transpose()
    }
}

pub(super) async fn complete<T>(
    transaction: SqlTransaction,
    root: TaskLease,
    result: Result<T, TaskStoreError>,
) -> Result<T, TaskStoreError> {
    match result {
        Ok(value) => {
            transaction.commit().await.map_err(|error| {
                crate::task::storage::backend::commit_unknown(error);
                TaskStoreError::CommitUnknown(root.id)
            })?;
            Ok(value)
        }
        Err(error) => {
            let _ = transaction.rollback().await;
            Err(error)
        }
    }
}
