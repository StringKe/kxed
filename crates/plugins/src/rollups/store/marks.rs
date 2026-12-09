use super::sql::{build_delete, build_insert, build_select};
use super::RollupStore;
use crate::rollups::clock::{datetime_to_micros, micros_to_datetime};
use crate::rollups::error::RollupError;
use sea_orm::prelude::DateTimeUtc;
use sea_orm::sea_query::{Alias, Expr, ExprTrait, Order, Query};
use sea_orm::{ConnectionTrait, Value};

/// `rollup_marks` 表中记录的一条待重算切片标记。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkRow {
    pub id: i64,
    pub rollup: String,
    pub slice_json: String,
    pub created_at: DateTimeUtc,
}

impl RollupStore {
    /// 与业务写入在同一连接或事务中原子写入待重算切片标记。
    pub async fn mark_within<C: ConnectionTrait>(
        &self,
        conn: &C,
        rollup: &str,
        slice_json: &str,
        created_at: DateTimeUtc,
    ) -> Result<(), RollupError> {
        let mut insert = Query::insert();
        insert
            .into_table(Alias::new(&self.tables.marks))
            .columns([
                Alias::new("id"),
                Alias::new("rollup"),
                Alias::new("slice_json"),
                Alias::new("created_at"),
            ])
            .values_panic([
                Value::from(kxed_utils::id::next_id_i64()).into(),
                Value::from(rollup.to_owned()).into(),
                Value::from(slice_json.to_owned()).into(),
                Value::from(datetime_to_micros(created_at)).into(),
            ]);
        let stmt = build_insert(conn.get_database_backend(), &insert);
        conn.execute_raw(stmt)
            .await
            .map_err(|error| RollupError::database("insert rollup mark", &error))?;
        Ok(())
    }

    /// 在快照事务中读取指定汇总表落入 `[since, until)` 的切片标记。
    pub async fn load_marks_within<C: ConnectionTrait>(
        &self,
        conn: &C,
        rollup: &str,
        since: Option<DateTimeUtc>,
        until: DateTimeUtc,
    ) -> Result<Vec<MarkRow>, RollupError> {
        let mut query = Query::select();
        query
            .columns([
                Alias::new("id"),
                Alias::new("rollup"),
                Alias::new("slice_json"),
                Alias::new("created_at"),
            ])
            .from(Alias::new(&self.tables.marks))
            .and_where(Expr::col(Alias::new("rollup")).eq(rollup))
            .and_where(Expr::col(Alias::new("created_at")).lt(datetime_to_micros(until)))
            .order_by(Alias::new("id"), Order::Asc);
        if let Some(lower) = since {
            query.and_where(Expr::col(Alias::new("created_at")).gte(datetime_to_micros(lower)));
        }
        let stmt = build_select(conn.get_database_backend(), &query);
        let rows = conn
            .query_all_raw(stmt)
            .await
            .map_err(|error| RollupError::database("load rollup marks", &error))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let map_err =
                |error: sea_orm::DbErr| RollupError::database("decode rollup mark", &error);
            let id: i64 = row.try_get("", "id").map_err(map_err)?;
            let rollup: String = row.try_get("", "rollup").map_err(map_err)?;
            let slice_json: String = row.try_get("", "slice_json").map_err(map_err)?;
            let created_at: i64 = row.try_get("", "created_at").map_err(map_err)?;
            out.push(MarkRow {
                id,
                rollup,
                slice_json,
                created_at: micros_to_datetime(created_at),
            });
        }
        Ok(out)
    }

    /// 清理早于 `before` 的历史切片标记，返回删除行数。
    pub async fn prune_marks_before(&self, before: DateTimeUtc) -> Result<u64, RollupError> {
        let mut delete = Query::delete();
        delete
            .from_table(Alias::new(&self.tables.marks))
            .and_where(Expr::col(Alias::new("created_at")).lt(datetime_to_micros(before)));
        let stmt = build_delete(self.backend(), &delete);
        let result = self
            .db()
            .execute_raw(stmt)
            .await
            .map_err(|error| RollupError::database("prune rollup marks", &error))?;
        Ok(result.rows_affected())
    }
}
