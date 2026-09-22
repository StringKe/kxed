use super::{record, SqlTaskStore, StoredGraph, TaskLease, TaskStoreError, GRAPHS};
use crate::TaskId;
use sea_orm::sea_query::{Cond, Expr, ExprTrait, Query};
use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait};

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
        let transaction = self
            .database
            .begin()
            .await
            .map_err(|_| TaskStoreError::Unavailable)?;
        let condition = self.live_lease(root)?;
        // 所有图变更先锁 root，SQLite 也先取得写锁，避免两个读事务同时升级。
        let lock = Query::update()
            .table(super::super::TABLE)
            .value("lease_until", Expr::col("lease_until"))
            .cond_where(condition.clone())
            .to_owned();
        transaction
            .execute(&lock)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?;
        let query = Query::select()
            .column("id")
            .from(super::super::TABLE)
            .cond_where(condition)
            .to_owned();
        if transaction
            .query_one(&query)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .is_none()
        {
            transaction
                .rollback()
                .await
                .map_err(|_| TaskStoreError::Unavailable)?;
            return Ok(None);
        }
        Ok(Some(transaction))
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
