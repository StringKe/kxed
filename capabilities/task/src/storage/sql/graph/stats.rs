use super::{SqlTaskStore, TaskStoreError, CHILDREN};
use crate::TaskId;
use sea_orm::sea_query::Expr;
use sea_orm::{ConnectionTrait, DbBackend};

pub(super) struct ChildStats {
    pub terminal: u32,
    pub active: u32,
    pub first_pending: u32,
}

impl SqlTaskStore {
    pub(super) async fn graph_child_stats<C: ConnectionTrait>(
        &self,
        connection: &C,
        id: TaskId,
        incarnation: [u8; 16],
        emitted: u32,
    ) -> Result<ChildStats, TaskStoreError> {
        let table = super::super::TABLE;
        let integer = if connection.get_database_backend() == DbBackend::MySql {
            "SIGNED"
        } else {
            "BIGINT"
        };
        let sum = |predicate: String| {
            Expr::cust(format!(
                "CAST(COALESCE(SUM(CASE WHEN {predicate} THEN 1 ELSE 0 END), 0) AS {integer})"
            ))
        };
        let query = self.graph_children_select(id, incarnation)
            .expr_as(Expr::cust(format!("CAST(COUNT(*) AS {integer})")), "total")
            .expr_as(sum(format!("{table}.state BETWEEN 6 AND 10")), "terminal")
            .expr_as(sum(format!("{table}.state BETWEEN 0 AND 5 AND {table}.lease_until > {}", self.clock)), "active")
            .expr_as(sum(format!("{table}.id IS NULL OR {table}.format_version <> 1 OR {table}.state NOT BETWEEN 0 AND 10 OR {CHILDREN}.format_version <> 1 OR {CHILDREN}.ordinal < 0 OR {CHILDREN}.ordinal >= {emitted}")), "invalid")
            .expr_as(Expr::cust(format!("MIN(CASE WHEN {table}.state BETWEEN 0 AND 5 THEN {CHILDREN}.ordinal END)")), "first_pending")
            .to_owned();
        let row = connection
            .query_one(&query)
            .await
            .map_err(|_| TaskStoreError::Unavailable)?
            .ok_or(TaskStoreError::CorruptRecord)?;
        let number = |name| -> Result<u32, TaskStoreError> {
            u32::try_from(
                row.try_get::<i64>("", name)
                    .map_err(|_| TaskStoreError::CorruptRecord)?,
            )
            .map_err(|_| TaskStoreError::CorruptRecord)
        };
        if number("total")? != emitted || number("invalid")? != 0 {
            return Err(TaskStoreError::CorruptRecord);
        }
        let first_pending = row
            .try_get::<Option<i64>>("", "first_pending")
            .map_err(|_| TaskStoreError::CorruptRecord)?
            .map(u32::try_from)
            .transpose()
            .map_err(|_| TaskStoreError::CorruptRecord)?
            .unwrap_or(emitted);
        Ok(ChildStats {
            terminal: number("terminal")?,
            active: number("active")?,
            first_pending,
        })
    }
}
