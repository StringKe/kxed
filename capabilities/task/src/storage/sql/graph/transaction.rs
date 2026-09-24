use super::{record, SqlTaskStore, StoredGraph, TaskLease, TaskStoreError, GRAPHS};
use crate::TaskId;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend};

impl SqlTaskStore {
    pub(super) fn graph_by_root(&self, id: TaskId, incarnation: [u8; 16]) -> Cond {
        self.scope()
            .add(Expr::col("root_id").eq(id.to_string()))
            .add(Expr::col("root_incarnation").eq(const_hex::encode(incarnation)))
    }

    pub(super) async fn graph_transaction(
        &self,
        root: TaskLease,
    ) -> Result<Option<DatabaseTransaction>, TaskStoreError> {
        let transaction = self.begin_transaction().await?;
        let condition = self.live_lease(root)?;
        if !self.lock_graph_root(&transaction, condition).await? {
            transaction
                .rollback()
                .await
                .map_err(|_| TaskStoreError::Unavailable)?;
            return Ok(None);
        }
        Ok(Some(transaction))
    }

    pub(super) async fn lock_graph_root(
        &self,
        transaction: &DatabaseTransaction,
        condition: Cond,
    ) -> Result<bool, TaskStoreError> {
        if transaction.get_database_backend() == DbBackend::Sqlite {
            // SQLite 先取得写锁，避免两个读事务同时升级。
            let lock = Query::update()
                .table(super::super::TABLE)
                .value("lease_until", Expr::col("lease_until"))
                .cond_where(condition.clone())
                .to_owned();
            transaction
                .execute(&lock)
                .await
                .map_err(|_| TaskStoreError::Unavailable)?;
        } else {
            // 行锁不需要制造一份新行版本；图快照也不能为了互斥产生无效 UPDATE。
            let lock = Query::select()
                .column("id")
                .from(super::super::TABLE)
                .cond_where(condition.clone())
                .lock_exclusive()
                .to_owned();
            transaction
                .query_one(&lock)
                .await
                .map_err(|_| TaskStoreError::Unavailable)?;
        }
        // 等待锁期间租约可能过期，必须在取得锁后重新检查数据库时钟与 fence。
        let query = Query::select()
            .column("id")
            .from(super::super::TABLE)
            .cond_where(condition)
            .to_owned();
        Ok(transaction
            .query_one(&query)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .is_some())
    }

    pub(in crate::storage::sql) async fn read_graph_record<C: ConnectionTrait>(
        &self,
        connection: &C,
        id: TaskId,
        incarnation: [u8; 16],
    ) -> Result<Option<StoredGraph>, TaskStoreError> {
        let query = Query::select()
            .columns(record::COLUMNS)
            .from(GRAPHS)
            .cond_where(self.graph_by_root(id, incarnation))
            .to_owned();
        connection
            .query_one(&query)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .map(record::decode)
            .transpose()
    }
}

pub(super) async fn complete<T>(
    transaction: DatabaseTransaction,
    root: TaskLease,
    result: Result<T, TaskStoreError>,
) -> Result<T, TaskStoreError> {
    match result {
        Ok(value) => {
            transaction
                .commit()
                .await
                .map_err(|_| TaskStoreError::CommitUnknown(root.id))?;
            Ok(value)
        }
        Err(error) => {
            let _ = transaction.rollback().await;
            Err(error)
        }
    }
}
